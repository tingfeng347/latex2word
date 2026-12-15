"""Restore native headings and captions from unambiguous reference PDF lines.

All edits are local. Changing Heading1 would also change the abstract title,
and Caption can be in use inside layout grids or the paper's front matter.
"""
from collections import Counter, defaultdict
from dataclasses import dataclass
from math import isfinite
import re
from statistics import median
import unicodedata

from lxml import etree

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
WP = '{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}'
_HEADING = re.compile(r'(?:Unnumbered)?Heading[1-4]')
_LABEL = re.compile(r'^(figure|fig\.?|table|tab\.?|图|表)\s*'
                    r'(?:[a-z]?\d+|[ivxlcdm]+)(?:[.\-]\d+)*[.:：\s]+', re.I)
_NUMBER = re.compile(r'^(?:(?:appendix|chapter|section|part)\s+)?'
                     r'(?:\d+|[ivxlcdm]+|[a-z])(?:\.\d+)*[.):\s]+', re.I)


def _key(text):
    return ''.join(c for c in unicodedata.normalize('NFKC', text).casefold() if c.isalnum())


def _text(p):
    return ''.join(t.text or '' for t in p.iter(W + 't'))


def _value(node, path, attr='val'):
    child = node.find(path)
    return child.get(W + attr) if child is not None else None


def _style(p):
    return _value(p, f'{W}pPr/{W}pStyle') or ''


def _label(text):
    match = _LABEL.match(text)
    if match:
        kind = 'figure' if match[1].lower().startswith(('fig', '图')) else 'table'
        return kind, _key(text[match.end():])
    return '', _key(text)


def _caption(p):
    text = _text(p)
    kind, key = _label(text.strip())
    if not kind or len(key) < 32:
        return kind, key
    # Float ordering can also change a *cached* cross-reference inside a
    # caption. Mask only decimal REF results, one digit for one digit.
    # Strip the label only once. A result such as 6.2 is not an integer
    # float number and must still match the PDF exactly.
    prefix = len(_key(text)) - len(key)
    pos = 0
    result = None
    instruction = ''
    for node in p.iter():
        if node.tag == W + 'fldChar':
            event = node.get(W + 'fldCharType')
            if event == 'end' and result is not None:
                start, value = result
                stop = pos - prefix
                if start >= 4 and value.isdecimal() and len(value) <= 3 and key[start:stop] == value:
                    key = key[:start] + '?' * len(value) + key[stop:]
            is_ref = event == 'separate' and instruction.lstrip().upper().startswith('REF ')
            result = (pos - prefix, '') if is_ref else None
            instruction = ''
        elif node.tag == W + 'instrText':
            instruction += node.text or ''
        elif node.tag == W + 't':
            value = node.text or ''
            if result is not None:
                result = (result[0], result[1] + value)
            pos += len(_key(value))
    return kind, key


def _columns(section):
    """Section geometry is usable only if the reference has the same page width."""
    try:
        width = int(_value(section, W + 'pgSz', 'w')) / 20
        left = int(_value(section, W + 'pgMar', 'left')) / 20
        right = width - int(_value(section, W + 'pgMar', 'right')) / 20
        count = int(_value(section, W + 'cols', 'num') or 1)
        gap = int(_value(section, W + 'cols', 'space') or 720) / 20
        if (not 1 <= count <= 8 or _value(section, W + 'cols', 'equalWidth') in ('0', 'false')
                or _value(section, W + 'pgMar', 'gutter') not in (None, '0')):
            return None
        step = (right - left + gap) / count
        return width, [(left + i * step, left + (i + 1) * step - gap) for i in range(count)]
    except (ValueError, TypeError):
        return None


def _targets(body):
    # Only traverse known flow containers. In particular, never descend into a
    # table, text box, abstract, TOC, class title page, or inline content control.
    columns = None
    sections = {}
    start = 0
    blocks = list(body)
    for i in reversed(range(len(blocks))):
        block = blocks[i]
        section = block if block.tag == W + 'sectPr' else block.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            columns = _columns(section)
        sections[i] = columns
        if (_style(block) in ('Title', 'Author', 'Subtitle', 'Abstract', 'ArticleAbstractHeading')
                or (_value(block, f'{W}sdtPr/{W}tag') or '').startswith('tex2word:abstract-section')):
            start = max(start, i + 1)
    for i, block in enumerate(blocks[start:], start):
        tag = ''
        if block.tag == W + 'sdt':
            tag = _value(block, f'{W}sdtPr/{W}tag') or ''
            if not tag.startswith(('tex2word:figure', 'tex2word:table:', 'tex2word:heading:',
                                   'tex2word:page-break', 'tex2word:bibliography')):
                continue
            paragraphs = block.findall(f'{W}sdtContent/{W}p')
        else:
            paragraphs = [block] if block.tag == W + 'p' else []
        for p in paragraphs:
            style = _style(p)
            if style == 'Caption':
                kind, key = _caption(p)
                if not kind:
                    previous = p.getprevious()
                    in_figure = tag.startswith('tex2word:figure')
                    after_table = previous is not None and previous.tag == W + 'tbl'
                    if len(key) < 16 or not (in_figure or after_table):
                        continue
                    kind = 'caption'
            elif _HEADING.fullmatch(style):
                kind, key = 'heading', _key(_text(p))
            else:
                continue
            if not any(n.tag in (W + 'del', W + 'ins', W + 'drawing', W + 'txbxContent',
                                 W + 'framePr', W + 'pPrChange', W + 'sectPr') for n in p.iter()):
                yield p, kind, key, sections[i]


@dataclass(eq=False)
class _Line:
    y: float
    x: float
    end: float
    text: str
    key: str
    letters: list

    @property
    def center(self):
        return (self.x + self.end) / 2


def _line(chars):
    # Many TeX fonts encode spaces solely by moving the text cursor. Keep a
    # glyph map into the normalized text, including ligatures such as fi.
    parts, letters = [], []
    for i, g in enumerate(chars):
        if i and g['x0'] - chars[i - 1]['x1'] > 0.14 * g['size']:
            parts.append(' ')
        parts.append(g['text'])
        letters.extend([g] * len(_key(g['text'])))
    text = ''.join(parts)
    baseline = median(-g['matrix'][5] for g in chars)
    return _Line(baseline, chars[0]['x0'], chars[-1]['x1'], text, _key(text), letters)


def _lines(page):
    rows = defaultdict(list)
    for g in page.chars:
        if (g.get('upright', True) and g.get('matrix') and g.get('fontname')
                and g['text'].strip() and 4 <= g['size'] <= 72
                and g['x0'] < g['x1'] and all(isfinite(g[n]) for n in ('x0', 'x1'))
                and isfinite(g['matrix'][5])):
            rows[round(-g['matrix'][5], 1)].append(g)
    # Merge only short fragments (subscripts, TeX logos) into a nearby
    # longer row. Independent columns can have slightly staggered baselines.
    for y in sorted(rows, key=lambda b: len(rows[b])):
        if len(rows[y]) > 5:
            continue
        nearby = [b for b in rows if abs(b - y) <= 2.5 and len(rows[b]) > 2 * len(rows[y])]
        if nearby:
            rows[min(nearby, key=lambda b: abs(y - b))].extend(rows.pop(y))
    result = []
    for chars in rows.values():
        line = []
        for g in sorted(chars, key=lambda c: c['x0']):
            if line and g['x0'] - line[-1]['x1'] > 1.35 * max(g['size'], line[-1]['size']):
                result.append(_line(line))
                line = []
            line.append(g)
        result.append(_line(line))
    return sorted(result, key=lambda r: (r.y, r.x))


def _prose(p, following):
    neighbor = p.getnext() if following else p.getprevious()
    if (neighbor is not None and neighbor.tag == W + 'p' and _style(neighbor) in ('', 'Normal')
            and not any(neighbor.find(f'{W}pPr/{W}{n}') is not None for n in
                        ('numPr', 'sectPr', 'pageBreakBefore', 'framePr'))):
        return neighbor
    return None


def _face(g):
    # PostScript names include abbreviated weight/slant codes for TeX fonts.
    face = g['fontname'].split('+')[-1].lower()
    bold = re.search(r'bold|black|heavy|^(?:cm|lm|ec)b[xit]*\d|t(?:b|bi)$', face)
    italic = re.search(r'italic|oblique|slant|^(?:cm|lm|ec)(?:ti|itt|sl|bxti|bxsl)\d|t(?:i|bi)$', face)
    return round(2 * g['size']), bool(bold), bool(italic)


@dataclass
class _Match:
    page: int
    source: object
    lines: list
    first: int
    last: int
    rows: list
    letters: list
    gap: float | None


def _match(p, key, lines, first, offset, number, page):
    line = lines[first]
    text = line.key[offset:]
    glyphs = line.letters[offset:]
    last = first
    rows = [line]
    # Require the entire normalized phrase, including all its wrapped lines.
    # A line from the opposite column cannot be a continuation.
    while text and len(text) < len(key) and glyphs:
        if not _agrees(key, text):
            return None
        size = glyphs[0]['size']
        for j in range(last + 1, len(lines)):
            candidate = lines[j]
            dy = candidate.y - line.y
            if dy > 1.65 * size:
                return None
            if (dy >= 0.88 * size and candidate.key and
                    min(abs(candidate.x - line.x), abs(candidate.center - line.center)) <= 2):
                line, last = candidate, j
                rows.append(line)
                text += line.key
                glyphs += line.letters
                break
        else:
            return None
    if len(text) < len(key) or not _agrees(key, text[:len(key)]) or len(glyphs) != len(text):
        return None
    gap = None
    if len(text) > len(key):
        # A run-in heading has to be followed on this very baseline by the
        # beginning of the actual adjacent native prose, not arbitrary text.
        prose = _prose(p, True)
        tail = text[len(key):]
        if (first != last or _style(p) == 'Caption' or prose is None or len(tail) < 6
                or not _key(_text(prose)).startswith(tail[:16]) or not _can_join(p, prose)):
            return None
        boundary = glyphs[len(key)]
        gap = boundary['x0'] - glyphs[len(key) - 1]['x1']
        if not 0.12 * boundary['size'] <= gap <= 1.6 * boundary['size']:
            return None
    return _Match(number, page, lines, first, last, rows, glyphs[:len(key)], gap)


def _agrees(key, prefix):
    return key.startswith(prefix) or ('?' in key and all(
        a == b or (a == '?' and b.isdecimal()) for a, b in zip(key, prefix)))


def _can_join(p, prose):
    props = p.find(W + 'pPr')
    spacing = props.find(W + 'spacing')
    if spacing is not None and any(name.startswith(W + 'after') and value != '0'
                                   for name, value in spacing.attrib.items()):
        return False
    if any(_value(props, f'{W}rPr/{W}{k}') in ('0', 'false', 'off') for k in ('vanish', 'specVanish')):
        return False
    return not any(e.tag in (W + 'br', W + 'cr', W + 'drawing', W + 'object', W + 'pict',
                             W + 'del', W + 'ins', W + 'tab') for node in (p, prose) for e in node.iter())


def _matches(pages, targets):
    # Index only paragraph starts, so matching remains linear in the number
    # of PDF lines for documents containing many headings and captions.
    index = defaultdict(list)
    found = defaultdict(list)
    for p, kind, key, _ in targets:
        index[kind, key[:4]].append((p, key))
    if not index:
        return found
    for number, page in enumerate(pages, 1):
        lines = _lines(page)
        for i, line in enumerate(lines):
            choices = [('heading', line.key), ('caption', line.key)]
            prefix = _NUMBER.match(line.text)
            if prefix:
                choices.append(('heading', _key(line.text[prefix.end():])))
            kind, key = _label(line.text)
            if kind:
                choices.append((kind, key))
            for kind, start in choices:
                for p, key in index.get((kind, start[:4]), ()):
                    if kind == 'heading' and start != line.key and _style(p).startswith('Unnumbered'):
                        continue
                    hit = _match(p, key, lines, i, len(line.key) - len(start), number, page)
                    if hit is not None:
                        found[p].append(hit)
    return found


def _style_chain(styles, style):
    seen = set()
    while style and style not in seen:
        seen.add(style)
        node = next((s for s in styles.iterchildren(W + 'style') if s.get(W + 'styleId') == style), None)
        if node is None:
            break
        yield node
        style = _value(node, W + 'basedOn')


def _pitch(styles, style):
    """Inherited paragraph pitch in points, if the writer resolved it."""
    for node in _style_chain(styles, style):
        spacing = node.find(f'{W}pPr/{W}spacing')
        if spacing is not None and spacing.get(W + 'line'):
            return _points(spacing)
    return _points(styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr/{W}spacing'))


def _overrides(styles, style, face):
    # Avoid introducing inline emphasis into the round-trip reader when the
    # native paragraph style is already right. Style-level b/i are toggles.
    defaults = styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr')
    inherited = {}
    chain = [node.find(W + 'rPr') for node in _style_chain(styles, style)]
    for rp in [defaults, *reversed(chain)]:
        if rp is None:
            continue
        for name in ('b', 'i'):
            prop = rp.find(W + name)
            if prop is not None and prop.get(W + 'val') not in ('0', 'false', 'off'):
                inherited[name] = 1 - inherited.get(name, 0)
        for name in ('sz', 'szCs'):
            value = _value(rp, W + name)
            if value and value.isdecimal() and len(value) <= 4:
                inherited[name] = int(value)
    half, bold, italic = face
    desired = dict(b=int(bold), i=int(italic), sz=half, szCs=half)
    return {k: v for k, v in desired.items() if v != inherited.get(k, 0)}


def _points(spacing):
    if spacing is not None and spacing.get(W + 'lineRule') in ('atLeast', 'exact'):
        n = spacing.get(W + 'line', '')
        if n.isdecimal() and len(n) <= 4:
            return int(n) / 20
    return None


def _alignment(hit, section):
    rows = hit.rows
    if section is None or abs(section[0] - hit.source.width) > 2:
        return None, None
    for left, right in section[1]:
        if any(r.x < left - 2 or r.end > right + 2 for r in rows):
            continue
        if all(abs(r.x - left) <= 1.5 for r in rows):
            justify = len(rows) > 1 and all(abs(r.end - right) <= 2 for r in rows[:-1])
            return 'both' if justify else 'left', 0
        if hit.gap is not None and 0 < rows[0].x - left <= 2 * hit.letters[0]['size']:
            return 'left', round(20 * (rows[0].x - left))
        if all(abs(r.center - (left + right) / 2) <= 1.5 for r in rows):
            return 'center', 0
        if all(abs(r.end - right) <= 1.5 for r in rows) and right - rows[0].x < 0.82 * (right - left):
            return 'right', 0
    return None, None


def _space(p, hit, following, pitch):
    # A baseline distance also contains one line of text. Use only an
    # adjacent prose edge identified independently in the same column. Large
    # gaps can contain floats or stretched page glue; don't bake them in.
    prose = _prose(p, following)
    if prose is None or not pitch:
        return None
    text = _key(_text(prose))
    edge = hit.rows[-1] if following else hit.rows[0]
    indices = range(hit.last + 1, len(hit.lines)) if following else range(hit.first - 1, -1, -1)
    for i in indices:
        neighbor = hit.lines[i]
        delta = abs(neighbor.y - edge.y)
        if delta > 2 * pitch:
            break
        if not neighbor.key or not (neighbor.x < edge.end + pitch and neighbor.end > edge.x - pitch):
            continue
        length = min(16, len(neighbor.key), len(text))
        if length < 8 or delta < 0.9 * pitch:
            break
        if (text.startswith(neighbor.key[:length]) if following else text.endswith(neighbor.key[-length:])):
            return max(0, round(20 * (delta - pitch)))
        break
    return None


def _consecutive(accepted, styles):
    """Allocate a single baseline gap across two adjacent display headings."""
    gaps = defaultdict(dict)
    for p, (hit, *_) in accepted.items():
        other = p.getnext()
        if other not in accepted or not (_HEADING.fullmatch(_style(p)) and _HEADING.fullmatch(_style(other))):
            continue
        following = accepted[other][0]
        if hit.page != following.page or hit.gap is not None or following.gap is not None:
            continue
        first, second = hit.rows[-1], following.rows[0]
        if min(abs(first.x - second.x), abs(first.center - second.center)) > 2:
            continue
        if any(min(r.end, first.end) > max(r.x, first.x) for r in hit.lines[hit.last + 1:following.first]):
            continue
        if any(a.startswith(W + side) for node, side in ((p, 'after'), (other, 'before'))
               for s in node.findall(f'{W}pPr/{W}spacing') for a in s.attrib):
            continue
        pitch = _pitch(styles, _style(other))
        delta = second.y - first.y
        if pitch and pitch <= delta <= 2 * pitch:
            gaps[p]['after'] = round(20 * (delta - pitch))
            gaps[other]['before'] = 0
    return gaps


def _caption_before(p, hit, pitch):
    """Verify the lower edge of the *same* preceding float, in both files."""
    previous = p.getprevious()
    if previous is None or not pitch:
        return None
    page, row = hit.source, hit.rows[0]
    y = page.height + row.y
    if previous.tag == W + 'tbl':
        # A nearby horizontal line alone could also be an unrelated top
        # rule. Require two recognizable values from the last table row.
        cells = previous.findall(f'{W}tr[last()]/{W}tc')
        keys = {_key(_text(c)) for c in cells} - {''}
        rules = [r for r in getattr(page, 'lines', []) + getattr(page, 'rects', []) if 0 <= r['height'] <= 1.5
                 and r['x0'] <= row.center <= r['x1'] and r['width'] >= (row.end - row.x) * 0.7
                 and pitch <= y - r['bottom'] <= 2 * pitch]
        if len(rules) != 1:
            return None
        edge = rules[0]
        nearby = ''.join(line.key for line in hit.lines if edge['x0'] <= line.center <= edge['x1']
                         and 0 <= edge['bottom'] - page.height - line.y <= pitch)
        if sum(len(k) >= 4 and k in nearby for k in keys) < 2:
            return None
    elif previous.tag == W + 'p':
        extents = previous.findall(f'.//{WP}inline/{WP}extent')
        if len(extents) != 1 or _text(previous).strip():
            return None
        width, height = (extents[0].get(key, '') for key in ('cx', 'cy'))
        if not width.isdecimal() or not height.isdecimal():
            return None
        images = [im for im in getattr(page, 'images', []) if im['x0'] <= row.center <= im['x1']
                  and pitch <= y - im['bottom'] <= 2 * pitch
                  and abs(im['width'] - int(width) / 12700) <= 1
                  and abs(im['height'] - int(height) / 12700) <= 1]
        if len(images) != 1:
            return None
        edge = images[0]
    else:
        return None
    return round(20 * (y - edge['bottom'] - pitch))


# Insert properties in schema order without moving pre-existing XML children.
_ORDER = {
    'pPr': 'spacing ind contextualSpacing mirrorIndents suppressOverlap jc textDirection textAlignment '
           'textboxTightWrap outlineLvl divId cnfStyle rPr sectPr pPrChange',
    'rPr': 'b bCs i iCs caps smallCaps strike dstrike outline shadow emboss imprint noProof snapToGrid '
           'vanish webHidden color spacing w kern position sz szCs highlight u effect bdr shd fitText '
           'vertAlign rtl cs em lang eastAsianLayout specVanish oMath rPrChange',
}
_ORDER = {W + k: {W + tag: i for i, tag in enumerate(v.split())} for k, v in _ORDER.items()}


def _ensure(node, tag):
    child = node.find(W + tag)
    if child is None:
        child = etree.Element(W + tag)
        order = _ORDER.get(node.tag)
        pos = next((i for i, c in enumerate(node) if order.get(c.tag, -1) > order[child.tag]),
                   len(node)) if order else 0
        node.insert(pos, child)
    return child


def _plain_runs(p):
    # Do not format fields (including their cached results) or override
    # explicit character styles, local emphasis, math or inline objects.
    depth = 0
    for r in p.findall(W + 'r'):
        field = _value(r, W + 'fldChar', 'fldCharType')
        if field:
            depth += (field == 'begin') - (field == 'end')
            continue
        props = r.find(W + 'rPr')
        if not depth and (props is None or not len(props)) and _text(r).strip():
            yield r


def _separator(p, props, gap, size):
    """Use the native writer's style separator. Leave the next paragraph alone."""
    if gap is None or props.find(f'{W}rPr/{W}specVanish') is not None:
        return
    mark = _ensure(props, 'rPr')
    _ensure(mark, 'vanish')
    _ensure(mark, 'specVanish')
    if _text(p)[-1:].isspace() or _text(_prose(p, True))[:1].isspace():
        return
    # Keep the layout-only gap *outside* any bookmark or field, just before
    # the hidden paragraph mark. The tagged space is ignored on round trip.
    control = etree.SubElement(p, W + 'sdt')
    tag = etree.SubElement(etree.SubElement(control, W + 'sdtPr'), W + 'tag')
    tag.set(W + 'val', 'tex2word:run-in-gap')
    run = etree.SubElement(etree.SubElement(control, W + 'sdtContent'), W + 'r')
    text = etree.SubElement(run, W + 't')
    text.set('{http://www.w3.org/XML/1998/namespace}space', 'preserve')
    text.text = '\u2003' if gap > 0.8 * size else '\u2002' if gap > 0.4 * size else ' '


def _format(p, hit, face, section, styles, gaps):
    half, bold, italic = face
    props = p.find(W + 'pPr')
    spacing = props.find(W + 'spacing')
    body_pitch = _pitch(styles, 'Normal')
    pitch = _points(spacing) or _pitch(styles, _style(p))
    pitch_source = 'inherited'
    if hit.gap is not None:
        pitch = body_pitch
        pitch_source = 'run_in_prose'
    elif len(hit.rows) > 1:
        pitches = [b.y - a.y for a, b in zip(hit.rows, hit.rows[1:])]
        if max(pitches) - min(pitches) <= 0.5:
            pitch = median(pitches)
            pitch_source = 'pdf_baselines'
    line = round(20 * pitch) if pitch and half / 2 <= pitch <= 0.85 * half else None
    before = _space(p, hit, False, line / 20) if line else None
    if _style(p) == 'Caption' and before is None and line:
        before = _caption_before(p, hit, line / 20)
    after = 0 if hit.gap is not None else _space(p, hit, True, body_pitch)
    attrs = dict(gaps)
    for name, value in [('before', before), ('after', after)]:
        if value is not None and (spacing is None or not any(
                W + name + suffix in spacing.attrib for suffix in ('', 'Lines', 'Autospacing'))):
            attrs[name] = value
    if (line and pitch_source != 'inherited' and
            (spacing is None or not any(W + k in spacing.attrib for k in ('line', 'lineRule')))):
        attrs.update(line=line, lineRule='atLeast')
    if attrs:
        spacing = _ensure(props, 'spacing')
        for key, value in attrs.items():
            spacing.set(W + key, str(value))
    alignment, indent = _alignment(hit, section)
    if alignment and props.find(W + 'jc') is None and props.find(W + 'ind') is None:
        _ensure(props, 'jc').set(W + 'val', alignment)
        _ensure(props, 'ind').set(W + 'firstLine', str(indent))
    _separator(p, props, hit.gap, half / 2)
    overrides = _overrides(styles, _style(p), face)
    if overrides:
        for node in [props, *_plain_runs(p)]:
            rp = _ensure(node, 'rPr')
            for name, value in overrides.items():
                if rp.find(W + name) is None:
                    _ensure(rp, name).set(W + 'val', str(value))
    return dict(page=hit.page, half_points=half, bold=bold, italic=italic, rows=len(hit.rows),
                run_in=hit.gap is not None, spacing=attrs, pitch_source=pitch_source,
                alignment=alignment, indent=indent, overrides=overrides)


def apply(document, styles, pages):
    """Mutate verified native paragraphs only. Pages and package belong to the caller."""
    body = document.find(W + 'body')
    targets = list(_targets(body)) if body is not None else []
    counts = Counter((kind, key) for p, kind, key, _ in targets)
    eligible = [item for item in targets if len(item[2]) >= 4 and counts[item[1:3]] == 1]
    result = dict(status='skipped', candidates=len(targets), matched=0, changed=0, details=[])
    try:
        matches = _matches(pages, eligible)
    except Exception as error:  # pdfplumber resolves page resources lazily, before any XML edits
        return dict(result, reason='pdf_unavailable', error=type(error).__name__)
    claims = Counter(row for hits in matches.values() for hit in hits for row in hit.rows)
    accepted = {}
    for i, (p, kind, key, section) in enumerate(targets, 1):
        detail = dict(index=i, style=_style(p), kind=kind)
        result['details'].append(detail)
        if counts[kind, key] > 1:
            detail['reason'] = 'duplicate_source'
        elif not matches[p]:
            detail['reason'] = 'no_exact_match'
        elif len(matches[p]) != 1 or any(claims[row] > 1 for row in matches[p][0].rows):
            detail['reason'] = 'ambiguous_pdf'
        else:
            hit = matches[p][0]
            face, votes = Counter(map(_face, hit.letters)).most_common(1)[0]
            if votes < 0.85 * len(hit.letters) or not 12 <= face[0] <= 72:
                detail['reason'] = 'inconsistent_typography'
                continue
            accepted[p] = hit, face, section, detail
    gaps = _consecutive(accepted, styles)
    result['matched'] = len(accepted)
    for p, (hit, face, section, detail) in accepted.items():
        original = etree.tostring(p)
        detail.update(_format(p, hit, face, section, styles, gaps[p]))
        detail['changed'] = original != etree.tostring(p)
        result['changed'] += detail['changed']
    if result['changed']:
        result['status'] = 'applied'
    return result
