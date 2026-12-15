"""Calibrate reflowable Normal paragraphs from the reference PDF, in place."""
from collections import Counter, defaultdict
from dataclasses import dataclass
from math import isfinite
import re
from statistics import mean, median
import sys
import unicodedata

from lxml import etree
from pdfminer.fontmetrics import FONT_METRICS
from PIL import ImageFont

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
ANCHOR = 22


def _key(text):
    return ''.join(c for c in unicodedata.normalize('NFKC', text).casefold() if c.isalnum())


def _value(node, path, attr='val'):
    child = node.find(path)
    return child.get(W + attr) if child is not None else None


def _style(p):
    return _value(p, f'{W}pPr/{W}pStyle') or ''


def _text(node):
    return ''.join(t.text or '' for t in node.iter(W + 't'))


@dataclass
class _Paragraph:
    node: etree._Element
    text: str
    runs: list
    column: float | None


def _column(section):
    """The terminating sectPr describes the paragraphs *before* it."""
    try:
        width = int(_value(section, W + 'pgSz', 'w'))
        margins = section.find(W + 'pgMar')
        if margins is None or not all(W + side in margins.attrib for side in ('left', 'right')):
            return None
        width -= sum(int(margins.get(W + name, '0')) for name in ('left', 'right', 'gutter'))
        count = int(_value(section, W + 'cols', 'num') or '1')
        if _value(section, W + 'cols', 'equalWidth') in ('0', 'false', 'off') or not 1 <= count <= 8:
            return None
        gap = int(_value(section, W + 'cols', 'space') or '720')
        return (width - gap * (count - 1)) / (20 * count)
    except (TypeError, ValueError, OverflowError):
        return None


# Do not change field results or inline code, emphasis, character styles, etc.
def _plain_runs(p):
    depth = 0
    for run in p.findall(W + 'r'):
        field = _value(run, W + 'fldChar', 'fldCharType')
        if field:
            depth += (field == 'begin') - (field == 'end')
            continue
        properties = run.find(W + 'rPr')
        if (not depth and (properties is None or not len(properties)) and _text(run).strip()
                and all(e.tag in (W + 't', W + 'rPr') for e in run)):
            yield run


def _field_boundaries(body):
    """Protect field results spanning multiple runs, paragraphs or containers."""
    protected = set()
    depth = 0
    for i, node in enumerate(body):
        if depth:
            protected.add(i)
        for marker in node.iter(W + 'fldChar'):
            kind = marker.get(W + 'fldCharType')
            if marker.getparent().tag != W + 'r' or marker.getparent().getparent() is not node:
                protected.add(i)
            if kind == 'begin':
                depth += 1
            elif not depth or kind not in ('separate', 'end'):
                return set(range(len(body)))
            elif kind == 'end':
                depth -= 1
        if depth:
            protected.add(i)
    return protected


def _paragraphs(body, *, inline=None):
    headings = [i for i, p in enumerate(body) if p.tag == W + 'p'
                and _style(p).startswith(('Heading', 'UnnumberedHeading'))]
    start = headings[0] + 1 if headings else 0
    if not headings and any(_style(p) in ('Title', 'Subtitle', 'Author', 'Abstract') for p in body):
        return {}  # No reliable boundary between front matter and prose.
    paragraphs = {}
    column = None
    protected = _field_boundaries(body)
    for i, p in reversed(list(enumerate(body))[start:]):
        section = p if p.tag == W + 'sectPr' else p.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            column = _column(section)
            continue
        if i in protected or p.tag != W + 'p' or _style(p) != 'Normal':
            continue
        pp = p.find(W + 'pPr')
        if (_value(pp, W + 'jc') not in (None, 'both', 'left', 'start')
                or any(pp.find(W + tag) is not None for tag in
                       ('numPr', 'tabs', 'framePr', 'outlineLvl', 'textDirection', 'pPrChange',
                        'keepNext', 'pageBreakBefore', 'rPr', 'bidi'))):
            continue
        indent = pp.find(W + 'ind')
        if indent is not None and set(indent.attrib) - {W + 'firstLine'}:
            continue
        equations = list(p.iter(M + 'oMath'))
        if equations and (inline is None or pp.find(W + 'spacing') is not None
                          or _value(pp, W + 'jc') != 'both' or pp.find(W + 'ind') is not None
                          or any(eq.getparent() is not p or eq.find('.//' + M + 't') is None
                                 for eq in equations)):
            continue
        if next(p.iter(M + 'oMathPara', W + 'drawing', W + 'object', W + 'pict',
                       W + 'tbl', W + 'br', W + 'cr', W + 'tab', W + 'del', W + 'ins',
                       W + 'txbxContent', W + 'moveFrom', W + 'moveTo'), None) is not None:
            continue
        if any(_value(e, f'{W}sdtPr/{W}tag') != 'tex2word:run-in-gap' for e in p.iter(W + 'sdt')):
            continue
        raw = _text(p)
        if ('```' in raw or raw.lstrip().startswith(('\\begin{', '\\end{', '\\documentclass'))
                or any((e.get(W + 'instr') or '').lstrip().upper().startswith('SEQ ')
                       for e in p.iter(W + 'fldSimple'))
                or any((t.text or '').lstrip().upper().startswith('SEQ ') for t in p.iter(W + 'instrText'))):
            continue
        text = _key(raw)
        runs = list(_plain_runs(p))
        if len(text) >= 2 * ANCHOR and sum(len(_key(_text(r))) for r in runs) >= 0.5 * len(text):
            destination = inline if equations else paragraphs
            destination[i] = _Paragraph(p, text, runs, column)
    return paragraphs


def _anchors(paragraphs):
    # Keep the offset too: repeated phrases (even within one paragraph) cannot
    # establish line order, and one long paragraph must not vote many times.
    index = {}
    for i, p in paragraphs.items():
        for pos in range(len(p.text) - ANCHOR + 1):
            phrase = p.text[pos:pos + ANCHOR]
            index[phrase] = None if phrase in index else (i, pos)
    return index


@dataclass
class _Line:
    page: int
    y: float
    x: float
    size: float
    face: str
    begin: int
    end: int
    chars: list


def _rows(page):
    # matrix[5] is the baseline. Bounding-box tops differ across fonts even
    # within a single line. Split aligned columns before matching any text.
    rows = defaultdict(list)
    for g in page.chars:
        if (g.get('upright', True) and g['text'].strip() and 5 <= g['size'] <= 24
                and g['x1'] > g['x0'] and all(isfinite(n) for n in (g['x0'], g['x1'], g['matrix'][5]))):
            rows[round(-g['matrix'][5], 2)].append(g)
    for y, chars in rows.items():
        line = []
        for g in sorted(chars, key=lambda c: c['x0']):
            if line and g['x0'] - line[-1]['x1'] > 1.2 * max(g['size'], line[-1]['size']):
                yield y, line
                line = []
            line.append(g)
        if line:
            yield y, line


def _match(pages, paragraphs):
    index = _anchors(paragraphs)
    matches = defaultdict(list)
    for number, page in enumerate(pages):
        for y, chars in _rows(page):
            text = _key(''.join(g['text'] for g in chars))
            votes = Counter((hit[0], hit[1] - j) for j in range(len(text) - ANCHOR + 1)
                            if (hit := index.get(text[j:j + ANCHOR])))
            if len({i for i, _ in votes}) != 1:
                continue
            (i, begin), strength = votes.most_common(1)[0]
            if strength < 0.25 * (len(text) - ANCHOR + 1):
                continue  # A short quotation in a different paragraph.
            letters = [g for g in chars if g['text'].isalnum()]
            if not letters:
                continue
            face, count = Counter(g['fontname'].split('+')[-1] for g in letters).most_common(1)[0]
            if count < len(letters) / 2:
                continue
            size = median(g['size'] for g in letters)
            matches[i].append(_Line(number, y, chars[0]['x0'], size, face, begin, begin + len(text), chars))
    return matches


def _same_column(a, b):
    return a.page == b.page and abs(a.x - b.x) <= 2.5 * a.size


def _consensus(values, tolerance, minimum=3):
    if len(values) >= minimum:
        center = median(values)
        if sum(abs(v - center) <= tolerance for v in values) >= 0.8 * len(values):
            return center
    return None


def _observations(matches, paragraphs):
    """Reject non-unique or inconsistent PDF evidence for each paragraph."""
    samples = {}
    for i, lines in matches.items():
        lines.sort(key=lambda line: line.begin)
        if any(b.begin < a.end - 4 or b.page < a.page or (_same_column(a, b) and b.y <= a.y)
               for a, b in zip(lines, lines[1:])):
            continue
        covered = sum(min(line.end, len(paragraphs[i].text)) - max(0, line.begin) for line in lines)
        if covered < 0.45 * len(paragraphs[i].text):
            continue
        size = median(line.size for line in lines)
        face = Counter(line.face for line in lines).most_common(1)[0][0]
        if any(abs(line.size - size) > 0.3 for line in lines):
            continue
        pairs = [b.y - a.y for a, b in zip(lines, lines[1:]) if _same_column(a, b) and b.begin - a.end <= 5
                 and size <= b.y - a.y <= 1.75 * size]
        pitch = _consensus(pairs, 0.35, minimum=1)
        if pitch is not None:
            samples[i] = (face, round(size * 2), pitch, len(pairs))
    return samples


def _measure(matches, paragraphs, report):
    """Vote by paragraph, not by glyph or line."""
    samples = _observations(matches, paragraphs)
    report.update(matched_paragraphs=len(matches), paired_paragraphs=len(samples))
    if len(samples) < max(3, 0.3 * len(paragraphs)):
        return {}
    (face, half), count = Counter((f, h) for f, h, _, _ in samples.values()).most_common(1)[0]
    pitch = _consensus([n for _, _, n, _ in samples.values()], 0.35)
    if (count < 0.8 * len(samples) or not 14 <= half <= 32 or pitch is None
            or re.search('mono|courier|consolas|inconsolata|cmtt|typewriter|bold|cmbx', face, re.I)
            or not 1.05 * half / 2 <= pitch <= 1.7 * half / 2):
        return {}
    accepted = {i: matches[i] for i, (f, h, n, _) in samples.items()
                if (f, h) == (face, half) and abs(n - pitch) <= 0.35}
    if len(accepted) < 3:
        return {}
    report.update(reference_font=face, half_points=half, line_twips=round(20 * pitch),
                  line_pairs=sum(samples[i][-1] for i in accepted), pitch_pt=round(pitch, 3),
                  matched_lines=sum(map(len, accepted.values())))
    return accepted


def _rhythm(accepted, paragraphs, report):
    """Use starts and ends only when the matched line reaches the text boundary."""
    pitch = report['line_twips'] / 20
    indents, gaps = {}, {}
    for i, lines in accepted.items():
        first, last = lines[0], lines[-1]
        if (first.begin == 0 and _same_column(first, lines[1])
                and abs(lines[1].y - first.y - pitch) <= 0.35):
            left = [line.x for line in lines[1:] if _same_column(first, line)]
            delta = first.x - median(left)
            if -0.75 <= delta <= 2.5 * first.size:
                indents[i] = 0 if delta < 0.75 else delta
        if i + 1 in accepted and abs(last.end - len(paragraphs[i].text)) <= 2:
            following = accepted[i + 1][0]
            gap = following.y - last.y - pitch
            if (following.begin == 0 and _same_column(last, following)
                    and -0.3 <= gap <= pitch):
                gaps[i] = max(0, gap)
    report.update(first_lines=len(indents), adjacent_paragraphs=len(gaps))
    gap = _consensus(list(gaps.values()), 0.35)
    if gap is not None:
        report['after_twips'] = round(20 * gap)
    # Zero and positive first-line indents can legitimately coexist, e.g. the
    # first paragraph after a heading. Require separate support for each.
    positive = _consensus([n for n in indents.values() if n], 0.85)
    if positive is not None:
        report['first_line_twips'] = round(20 * positive)
    verified = {i: 0 for i, n in indents.items() if not n}
    if len(verified) < 3:
        verified.clear()
    if positive is not None:
        verified.update({i: round(20 * positive) for i, n in indents.items() if abs(n - positive) <= 0.85})
    return verified, {i for i in gaps if gap is not None and abs(gaps[i] - gap) <= 0.35}


def _metrics(family, report):
    """Regular Latin advances only. Never load a path supplied by a document."""
    key = {'Arial': 'Arial', 'Helvetica': 'Helvetica', 'Times New Roman': 'TimesNewRoman',
           'Times': 'Times-Roman'}.get(family)
    if key:
        report['metrics_font'] = key
        return {ch: width / 1000 for ch, width in FONT_METRICS[key][1].items()}
    if family not in ('Calibri', 'Helvetica Neue'):
        return {}
    names = [(family, 'HelveticaNeue.ttc')] if family == 'Helvetica Neue' else [
        ('Calibri', 'Calibri.ttf'), ('Calibri', 'calibri.ttf')]
    if family == 'Calibri' and sys.platform == 'darwin':
        # The macOS WPS export can substitute Helvetica Neue for absent Calibri.
        # Expose this assumption: another renderer may choose a different face.
        names.append(('Helvetica Neue', 'HelveticaNeue.ttc'))
    for name, filename in names:
        try:
            font = ImageFont.truetype(filename, 1000)
            if font.getname()[0] == name:
                report.update(metrics_font=name, assumed_substitution=name != family)
                return {chr(n): font.getlength(chr(n)) / 1000 for n in range(32, 127)}
        except (OSError, ValueError):
            continue
    return {}


def _line_width(line, column, metrics, size, face):
    """Separate glyph advances, kerning and justified word gaps on a full line."""
    chars = line.chars
    span = chars[-1]['x1'] - line.x
    if not 0.92 * column <= span <= 1.02 * column:
        return None
    source = 0
    space = metrics[' '] * size
    words = [space]
    gaps, count = [], 0
    for j, g in enumerate(chars):
        text = unicodedata.normalize('NFKC', g['text'])
        if (g['fontname'].split('+')[-1] != face or abs(g['size'] - size) > 0.3
                or any(ch not in metrics for ch in text)):
            return None
        source += g['x1'] - g['x0']
        count += len(text)
        if j:
            gap = g['x0'] - chars[j - 1]['x1']
            if not -0.12 * size <= gap <= 0.95 * size:
                return None
            if gap > 0.105 * size:
                gaps.append(gap)
                words.append(space)
        words[-1] += sum(metrics[ch] for ch in text) * size
    if len(gaps) < 4:
        return None
    # A greedy wrapper leaves space for part of the next word. A random
    # boundary is more likely to land inside a long word, so weight each
    # half-word by its advance. This matters most in narrow columns.
    reserve = sum(w * w for w in words) / (2 * sum(words))
    natural = sum(words) - space
    target = natural - len(gaps) * space
    return (source / target, (span - reserve) / natural, natural / (count + len(gaps)),
            mean(gaps), (span - source - sum(gaps)) / (count - 1))


def _width(groups):
    """Bound tracking and horizontal scaling separately. One vote per paragraph."""
    report = dict(width_paragraphs=len(groups), width_lines=sum(map(len, groups.values())))
    if len(groups) < 4 or report['width_lines'] < 8:
        return report
    votes = [list(map(median, zip(*group))) for group in groups.values()]
    glyph, effective, advance, space, kern = zip(*votes)
    ratio = _consensus(glyph, 0.055)
    flow = _consensus(effective, 0.06)
    if ratio is None or flow is None or not 0.90 <= ratio <= 1.1 or not 0.90 <= flow <= 1.10:
        return report
    report.update(glyph_ratio=round(ratio, 4), flow_ratio=round(flow, 4),
                  word_gap_pt=round(median(space), 3), kerning_pt=round(median(kern), 3))
    if abs(flow - 1) < 0.015:
        return report
    # Match glyphs as far as a small (<= 0.1 pt) tracking adjustment allows.
    # Avoid extreme expansion/compression when unrelated fonts happen to match.
    advance_twips = median(advance) * 20
    tracking = max(-2, min(2, round((flow - ratio) * advance_twips)))
    scale = max(94, min(106, round(100 * (flow - tracking / advance_twips))))
    report.update(width_percent=scale, tracking_twips=tracking)
    return report


def _break_text(line, size, face, *, first_word=False):
    """Recover literal words with the same gap test as _line_width."""
    text = []
    for j, g in enumerate(line.chars):
        if j and g['x0'] - line.chars[j - 1]['x1'] > 0.105 * size:
            if first_word:
                break
            text.append(' ')
        if g['fontname'].split('+')[-1] != face or abs(g['size'] - size) > 0.3:
            return None
        text.append(unicodedata.normalize('NFKC', g['text']))
    return ''.join(text)


def _break_samples(p, lines, metrics, report, profile):
    """Measure the current line and the same line plus the next actual word."""
    size, face = report['half_points'] / 2, report['reference_font']
    pp = p.node.find(W + 'pPr')
    if (lines[0].begin != 0 or not 0 <= len(p.text) - lines[-1].end < ANCHOR
            or _value(pp, W + 'ind', 'firstLine') not in (None, '0')
            or _value(pp, W + 'spacing', 'line') not in (None, str(report['line_twips']))
            or _value(pp, W + 'spacing', 'lineRule') not in (None, 'exact')
            or any(a.end != b.begin for a, b in zip(lines, lines[1:]))):
        return

    # Map the alphanumeric match offsets back to literal DOCX text. Mask fields
    # and styled islands, retaining their offsets. native_faces also replays
    # this calculation with the body's spacing, width and size already written.
    runs = {r for r in p.runs if all(c.tag in (W + 'spacing', W + 'w', W + 'sz')
                                     for c in r.findall(f'{W}rPr/*'))}
    raw = _text(p.node)
    plain = ''.join((t.text or '') if t.getparent() in runs else '\0' * len(t.text or '')
                    for t in p.node.iter(W + 't'))
    words = {}
    pos = 0
    for word in re.finditer(r'\S+', raw):
        words[pos] = word.span()
        pos += len(_key(word[0]))
    if pos != len(p.text):
        return
    for line, following in zip(lines, lines[1:]):
        if (line.begin not in words or line.end not in words or not _same_column(line, following)
                or abs(line.x - following.x) > 0.15 * size
                or abs(following.y - line.y - report['pitch_pt']) > 0.35
                or abs(line.chars[-1]['x1'] - line.x - p.column) > 0.25 * size):
            continue
        start, _ = words[line.begin]
        cut, end = words[line.end]
        text, word = plain[start:cut - 1], plain[cut:end]
        if (plain[cut - 1] != ' ' or not text or not word or '-' in word
                or not plain[start:end].isascii() or not set(plain[start:end]) <= metrics.keys()
                or text != _break_text(line, size, face)
                or word != _break_text(following, size, face, first_word=True)):
            continue
        sample = _line_width(line, p.column, metrics, size, face)
        if sample and abs(sample[0] - profile['glyph_ratio']) <= 0.055:
            factor = size * profile['width_percent'] / 100
            yield (sum(metrics[c] for c in text) * factor, len(text),
                   sum(metrics[c] for c in plain[start:end]) * factor, end - start)


def _relax_tracking(i, p, lines, metrics, report, profile):
    """Undo only excess compression. One tracking value must fit all breaks."""
    old = profile.get('tracking_twips', 0)
    if old >= 0 or profile['width_percent'] > 100 or len(lines) < 4:
        return profile
    samples = list(_break_samples(p, lines, metrics, report, profile))
    if len(samples) < max(3, (len(lines) - 1) / 2):
        return profile
    # A greedy line must fit, but adding its following word must overflow.
    # Do not extrapolate one bad break across the column or shrink any glyphs.
    extra = max(p.column - (plus + n * old / 20) for _, _, plus, n in samples)
    if extra <= 0:
        return profile
    for tracking in range(old + 1, 1):
        margin = min(min(p.column - (width + count * tracking / 20),
                         plus + n * tracking / 20 - p.column) for width, count, plus, n in samples)
        if margin >= 0.05 * report['half_points'] / 2:
            report.setdefault('break_adjustments', []).append(dict(
                body_index=i, column_pt=p.column, breaks=len(samples), previous_twips=old,
                tracking_twips=tracking, extra_pt=round(extra, 3), clearance_pt=round(margin, 3)))
            return {**profile, 'tracking_twips': tracking}
    return profile


def _profiles(accepted, paragraphs, family, report, *, check_breaks=True):
    metrics = _metrics(family, report)
    if not metrics:
        return {}
    # Never use a narrow section's wrapping pressure to compress wide prose.
    samples = defaultdict(lambda: defaultdict(list))
    for i, lines in accepted.items():
        p = paragraphs[i]
        if (not p.column or not 120 <= p.column <= 700
                or _value(p.node, f'{W}pPr/{W}jc') != 'both'):
            continue
        for line in lines[:-1]:  # Final lines need not be justified.
            sample = _line_width(line, p.column, metrics, report['half_points'] / 2, report['reference_font'])
            if sample:
                samples[p.column][i].append(sample)
    profiles = {column: _width(groups) for column, groups in samples.items()}
    report['width_profiles'] = [dict(column_pt=c, **data) for c, data in sorted(profiles.items())]
    result = {i: profiles[p.column] for i in accepted if (p := paragraphs[i]).column in profiles
              and _value(p.node, f'{W}pPr/{W}jc') == 'both'
              and sum(ch.isascii() for ch in p.text) >= 0.8 * len(p.text)}
    if check_breaks and not report.get('assumed_substitution'):
        for i, profile in result.items():
            result[i] = _relax_tracking(i, paragraphs[i], accepted[i], metrics, report, profile)
    return result


# w:pPr is an ordered sequence. Do not move existing properties.
def _property(pp, tag):
    node = pp.find(W + tag)
    if node is None:
        later = {'contextualSpacing', 'mirrorIndents', 'suppressOverlap', 'jc', 'textDirection',
                 'textAlignment', 'textboxTightWrap', 'outlineLvl', 'divId', 'cnfStyle', 'rPr',
                 'sectPr', 'pPrChange'}
        if tag == 'spacing':
            later.add('ind')
        node = etree.Element(W + tag)
        tags = {W + name for name in later}
        pp.insert(next((i for i, e in enumerate(pp) if e.tag in tags), len(pp)), node)
    return node


def _apply_paragraph(p, report, indent, after, before, update_size, width, *, rule='exact', auto=None):
    changed = False
    pp = p.node.find(W + 'pPr')
    spacing = _property(pp, 'spacing')
    if not any(W + k in spacing.attrib for k in ('line', 'lineRule')):
        spacing.set(W + 'line', str(auto or report['line_twips']))
        spacing.set(W + 'lineRule', 'auto' if auto else rule)
        report['line_updates'] += 1
        changed = True
    for side, value in (('after', after), ('before', before)):
        if value is not None and not any(key.startswith(W + side) for key in spacing.attrib):
            spacing.set(W + side, str(value))
            report['gap_updates'] += 1
            changed = True
    if indent is not None:
        _property(pp, 'ind').set(W + 'firstLine', str(indent))
        report['indent_updates'] += 1
        changed = True
    attrs = []
    if width.get('tracking_twips'):
        attrs.append(('spacing', width['tracking_twips']))
    if width.get('width_percent', 100) != 100:
        attrs.append(('w', width['width_percent']))
    if update_size:
        attrs.append(('sz', report['half_points']))
        report['size_updates'] += len(p.runs)
    if attrs:
        for run in p.runs:
            rp = run.find(W + 'rPr')
            if rp is None:
                rp = etree.Element(W + 'rPr')
                run.insert(0, rp)
            for tag, value in attrs:
                etree.SubElement(rp, W + tag, {W + 'val': str(value)})
            report['changed_runs'] += 1
        changed = True
    if changed:
        report['changed_paragraphs'] += 1


def _indent_updates(indents, paragraphs, report):
    """Only replace a repeated body indent. Preserve custom and explicit zeroes."""
    existing = {i: _value(paragraphs[i].node, f'{W}pPr/{W}ind', 'firstLine') for i in indents}
    positive = Counter(n for n in existing.values() if n and n != '0')
    changes = {i: n for i, n in indents.items() if existing[i] is None and n}
    if positive:
        old, count = positive.most_common(1)[0]
        if (count >= max(3, 0.8 * positive.total()) and old.isdecimal() and len(old) <= 5
                and 0 < int(old) <= report['half_points'] * 25):
            changes.update({i: n for i, n in indents.items()
                            if existing[i] == old and abs(int(old) - n) > 15})
    return changes


def _safe_height(p, half):
    # An explicitly larger or raised run may be clipped by exact leading.
    for node in p.node.iter(W + 'sz', W + 'position', W + 'fitText'):
        value = node.get(W + 'val', '')
        if node.tag != W + 'sz' or not value.isdecimal() or len(value) > 3 or int(value) > half:
            return False
    return True


def _run_in_pitch(prose, styles, report, *, auto=None):
    """WPS takes the line height of a joined paragraph from its first mark."""
    heading = prose.getprevious()
    if heading is None or heading.tag != W + 'p' or _style(heading) not in ('Heading3', 'Heading4'):
        return False
    props = heading.find(W + 'pPr')
    spacing = props.find(W + 'spacing')
    if (spacing is None or spacing.attrib != {W + 'after': '0'}
            or any(c.tag not in (W + 'pStyle', W + 'spacing', W + 'rPr') for c in props)
            or any(c.tag not in (W + 'pPr', W + 'r', W + 'bookmarkStart', W + 'bookmarkEnd') for c in heading)
            or any(c.tag not in (W + 'rPr', W + 't') for c in heading.findall(f'{W}r/*'))):
        return False
    for flag in ('vanish', 'specVanish'):
        mark = props.find(f'{W}rPr/{W}{flag}')
        if mark is None or mark.get(W + 'val', '1') not in ('1', 'on', 'true'):
            return False
    style = styles.find(f'{W}style[@{W}styleId="{_style(heading)}"]')
    if (style is None or _value(style, W + 'basedOn') != 'Normal'
            or _value(style, f'{W}rPr/{W}sz') != str(report['half_points'])
            or any(c.tag not in (W + 'i', W + 'b', W + 'smallCaps', W + 'caps', W + 'vertAlign')
                   for c in heading.findall(f'{W}r/{W}rPr/*'))):
        return False
    spacing.set(W + 'line', str(auto or report['line_twips']))
    spacing.set(W + 'lineRule', 'auto' if auto else 'exact')
    return True


def _inline_auto(fonts, report):
    """Match prose baselines using 240ths of the installed font's single spacing.

    A minimum below the typeface's natural line height cannot correct the
    drift. A small proportional change still lets tall math expand the line.
    """
    if (not fonts or fonts.get('default_family') != report['default_font']
            or fonts.get('size_pt') != report['half_points'] / 2
            or abs(fonts.get('reference_pitch_pt', 0) - report['pitch_pt']) > .35):
        return None
    faces = [item for item in fonts.get('candidates', ()) if item['family'] == report['default_font']]
    if len(faces) != 1:
        return None
    height = faces[0].get('line_pt')
    if not height or height != faces[0].get('max_line_pt'):
        return None
    ratio = report['pitch_pt'] / height
    # Leave large mismatches and essentially matching baselines alone.
    if .94 <= ratio < .99:
        return max(228, round(240 * ratio))
    return None


def _inline_prose(inline, matches, report, styles, fonts):
    """Use a plain-prose width profile without letting formulas vote for it.

    Only direct, unstyled word runs can be fitted. The math object keeps its
    own metrics and the line must be able to grow to contain its full height.
    """
    profiles = {item['column_pt']: item for item in report.get('width_profiles', ())
                if 'width_percent' in item and (item['width_percent'] != 100 or item['tracking_twips'])}
    if not profiles or report.get('assumed_substitution'):
        return
    auto = _inline_auto(fonts, report)
    for i, (face, half, pitch, _) in sorted(_observations(matches, inline).items()):
        p = inline[i]
        if (p.column not in profiles or face != report['reference_font'] or half != report['half_points']
                or abs(pitch - report['pitch_pt']) > .35 or not _safe_height(p, half)
                or sum(c.isascii() for c in p.text) < .8 * len(p.text)):
            continue
        # A narrow passage flowing beside a table can have the same type as
        # the main column. Require two actual lines reaching the full measure.
        full = [line for line in matches[i] if .92 * p.column <= line.chars[-1]['x1'] - line.x <= 1.02 * p.column]
        if len(full) < 2:
            continue
        _apply_paragraph(p, report, None, None, None, False, profiles[p.column], rule='atLeast', auto=auto)
        if auto:
            report['inline_auto_240ths'] = auto
            report.setdefault('inline_auto_indices', []).append(i)
            if _run_in_pitch(p.node, styles, report, auto=auto):
                report.setdefault('inline_run_in_indices', []).append(i - 1)
                report['line_updates'] += 1
                report['changed_paragraphs'] += 1
        report.setdefault('inline_math_indices', []).append(i)


def apply(document, styles, pages, *, fonts=None):
    """Calibrate matching top-level Normal prose. The caller owns XML and PDF."""
    report = dict(status='skipped', changed_paragraphs=0, changed_runs=0, size_updates=0,
                  indent_updates=0, gap_updates=0, line_updates=0, layout_verified=False)
    body = document.find(W + 'body')
    normal = styles.find(f'{W}style[@{W}styleId="Normal"]')
    if body is None or normal is None or any(normal.find(W + key) is not None
                                            for key in ('basedOn', 'pPr', 'rPr')):
        return {**report, 'reason': 'missing_body_or_custom_normal'}
    inline = {}
    paragraphs = _paragraphs(body, inline=inline)
    report['eligible_paragraphs'] = len(paragraphs)
    if len(paragraphs) < 3:
        return {**report, 'reason': 'insufficient_plain_prose'}
    try:
        # Math text is not part of a prose anchor. A duplicate introduced by
        # erasing a formula may veto its own match, never a plain paragraph.
        if inline:
            pages = tuple(pages)
            mixed = _match(pages, paragraphs | inline)
        matches = _match(pages, paragraphs)
    except Exception as error:  # pdfplumber resolves page resources lazily
        return {**report, 'reason': 'pdf_unavailable', 'error': type(error).__name__}
    accepted = _measure(matches, paragraphs, report)
    if not accepted:
        return {**report, 'reason': 'insufficient_uniform_pdf_evidence'}
    accepted = {i: lines for i, lines in accepted.items() if _safe_height(paragraphs[i], report['half_points'])}
    if len(accepted) < 3:
        return {**report, 'reason': 'insufficient_safe_paragraphs'}
    indents, boundaries = _rhythm(accepted, paragraphs, report)
    rp = f'{W}docDefaults/{W}rPrDefault/{W}rPr/'
    pp = f'{W}docDefaults/{W}pPrDefault/{W}pPr/'
    half = _value(styles, rp + W + 'sz')
    family = _value(styles, rp + W + 'rFonts', 'ascii')
    report['default_font'] = family
    profiles = {}
    if (not any(styles.find(rp + W + tag) is not None for tag in ('w', 'spacing', 'position', 'b', 'i'))
            and not any(_value(styles, rp + W + 'rFonts', attr) for attr in ('asciiTheme', 'hAnsiTheme'))
            and _value(styles, rp + W + 'rFonts', 'hAnsi') in (None, family)):
        check_breaks = (not any(e.tag not in (W + 'rFonts', W + 'sz', W + 'szCs') for e in styles.findall(rp + '*'))
                        and not any(styles.find(pp + W + tag) is not None for tag in ('ind', 'rPr'))
                        and not _value(styles, rp + W + 'rFonts', 'hint'))
        profiles = _profiles(accepted, paragraphs, family, report, check_breaks=check_breaks)
        if check_breaks and half == str(report['half_points']) and inline:
            _inline_prose(inline, {i: lines for i, lines in mixed.items() if i in inline}, report, styles, fonts)
    before = _value(styles, pp + W + 'spacing', 'before')
    after = _value(styles, pp + W + 'spacing', 'after')
    changes = _indent_updates(indents, paragraphs, report) if styles.find(pp + W + 'ind') is None else {}
    for i in accepted:
        p = paragraphs[i]
        new_after = report['after_twips'] if i in boundaries and str(report['after_twips']) != after else None
        new_before = 0 if i - 1 in boundaries and before not in (None, '0') else None
        # Match only the writer's existing separator and newly measured exact
        # leading. Leave explicit paragraph metrics and math paragraphs alone.
        pp_node = p.node.find(W + 'pPr')
        if (pp_node.find(W + 'spacing') is None and _run_in_pitch(p.node, styles, report)):
            report.setdefault('run_in_indices', []).append(i - 1)
            report['line_updates'] += 1
            report['changed_paragraphs'] += 1
        _apply_paragraph(p, report, changes.get(i), new_after, new_before, str(report['half_points']) != half,
                         profiles.get(i, {}))
    if report['changed_paragraphs']:
        report['status'] = 'applied'
    else:
        report['reason'] = 'already_formatted'
    return report
