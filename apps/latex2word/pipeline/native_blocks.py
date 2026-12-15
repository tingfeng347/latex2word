"""Measure reflowable lists, quotations and source examples in the reference PDF."""

import itertools
import re
import unicodedata
from collections import Counter, defaultdict
from dataclasses import dataclass
from statistics import median

from lxml import etree
from pdfminer.fontmetrics import FONT_METRICS
from pdfminer.pdfexceptions import PSException
from pdfplumber.utils.exceptions import PdfminerException

from .native_body import W, _column, _key, _property, _rows, _style, _text, _value

_CODE = {'SourceCode', 'PlainVerbatim', 'CodeBlock', 'Verbatim'}
_LIST = {'ListParagraph', 'ListBullet', 'ListNumber'}
_MARK = re.compile(r'^(?:[•◦▪‣–]|\(?\d{1,3}[.)])')
_TEX_PREFIX = re.compile(r'^(?:\\[a-zA-Z@]+(?:[+-]?\d+(?:\.\d+)?(?:em|ex|pt|mm|cm|in))?)+\s+')


def _compact(text):
    return ''.join(unicodedata.normalize('NFKC', text).split())


def _description(p):
    # The backend emits a bold term, a separate two-space run, then the definition.
    indent = p.find(f'{W}pPr/{W}ind')
    if (
        indent is None
        or set(indent.attrib) != {W + 'left'}
        or not re.fullmatch(r'[1-9]\d{0,4}', indent.get(W + 'left'))
    ):
        return False
    runs = p.findall(W + 'r')
    for i, r in enumerate(runs[:-1]):
        if _text(r) == '  ':
            return i > 0 and r.find(W + 'rPr') is None
        b = r.find(f'{W}rPr/{W}b')
        if b is None or b.get(W + 'val') in ('0', 'false', 'off'):
            return False
    return False


def _kind(p):
    if p.tag != W + 'p':
        return None
    pp = p.find(W + 'pPr')
    if pp is None or any(
        e.tag not in (W + 'pStyle', W + 'numPr', W + 'ind', W + 'jc', W + 'spacing') for e in pp
    ):
        return None
    if _value(pp, W + 'jc') not in (None, 'left', 'start', 'both') or any(
        _value(pp, W + 'spacing', a) is not None for a in ('line', 'lineRule')
    ):
        return None
    style = _style(p)
    num = _value(pp, f'{W}numPr/{W}numId')
    if pp.find(W + 'numPr') is not None:
        if style in _LIST | {'', 'Normal'} and num and num.isdecimal() and num.strip('0'):
            return 'list'
        return None
    if style in _CODE | {'Quote'}:
        return style
    if style in _LIST:
        return 'list'
    if style == 'Normal':
        if _description(p):
            return 'description'
        text = _text(p).strip()
        if pp.find(W + 'ind') is None and ('```' in text or text.startswith(('\\documentclass', '\\begin{'))):
            return 'source'
    return None


def _safe(p, style):
    if style is not None and (
        _value(style, W + 'basedOn') not in (None, 'Normal')
        or style.get(W + 'customStyle') in ('true', '1', 'on')
        or _value(style, f'{W}pPr/{W}spacing', 'lineRule') == 'exact'
        or (_style(p) not in _CODE and _value(style, f'{W}pPr/{W}spacing', 'line'))
        or any(
            style.find(f'{W}pPr/{W}{name}') is not None
            for name in ('outlineLvl', 'framePr', 'sectPr', 'pageBreakBefore', 'keepNext')
        )
    ):
        return False
    if any(n.tag not in (W + 'pPr', W + 'r', W + 'bookmarkStart', W + 'bookmarkEnd') for n in p):
        return False  # Includes embedded math, controls and tracked changes.
    for r in p.findall(W + 'r'):
        if any(n.tag not in (W + 'rPr', W + 't', W + 'br', W + 'cr') for n in r):
            return False  # Drawings, fields, notes, tabs, ...
        if any(b.get(W + 'type', 'textWrapping') != 'textWrapping' for b in r.findall(W + 'br')):
            return False
    unsafe = ('rStyle', 'position', 'fitText', 'vertAlign', 'vanish', 'specVanish', 'rPrChange', 'rtl', 'szCs')
    return next(p.iter(*(W + name for name in unsafe)), None) is None


@dataclass
class _Block:
    index: int
    kind: str
    nodes: list
    section: etree._Element | None
    lines: tuple = ()
    key: str = ''
    quote_start: str = ''

    @property
    def literal(self):
        return self.kind in _CODE or (self.kind == 'Quote' and len(self.lines) > 1)

    @property
    def anchor(self):
        return self.lines if self.literal else self.key


def _blocks(body, styles):
    normal = styles.get('Normal')
    if normal is not None and any(normal.find(W + name) is not None for name in ('basedOn', 'pPr', 'rPr')):
        return []  # Do not mask a customized base style with direct formatting.
    headings = [i for i, p in enumerate(body) if _style(p).startswith(('Heading', 'UnnumberedHeading'))]
    if not headings and any(_style(p) in ('Title', 'Subtitle', 'Author', 'Abstract') for p in body):
        return []
    start = headings[0] + 1 if headings else 0
    section = None
    groups = []
    for i, p in reversed(list(enumerate(body))[start:]):
        boundary = p if p.tag == W + 'sectPr' else p.find(f'{W}pPr/{W}sectPr')
        if boundary is not None:
            section = boundary
            continue
        kind = _kind(p)
        if not kind or not _safe(p, styles.get(_style(p))):
            continue
        if kind in _CODE and groups and groups[-1].kind == kind and groups[-1].index == i + 1:
            groups[-1].index = i
            groups[-1].nodes.append(p)
        else:
            groups.append(_Block(i, kind, [p], section))
    for group in groups:
        group.nodes.reverse()
        lines = [
            line
            for p in group.nodes
            for line in ''.join(
                (e.text or '') if e.tag == W + 't' else '\n' for e in p.iter(W + 't', W + 'br', W + 'cr')
            ).split('\n')
        ]
        group.lines = tuple(map(_compact, lines))
        group.key = _key(''.join(group.lines))
        if group.kind == 'Quote' and len(lines) >= 3:
            # Parse commands before normalizing spaces: never swallow ordinary words.
            group.quote_start = _compact(_TEX_PREFIX.sub('', lines[0].lstrip()))
    return groups[::-1]


@dataclass
class _Row:
    page: int
    y: float
    x: float
    size: float
    face: str
    raw: str
    chars: list
    key: str


def _reference(pages):
    for page, pdf in enumerate(pages, 1):
        rows = []
        for y, glyphs in _rows(pdf):
            size = median(g['size'] for g in glyphs)
            # Small marginal line numbers in source listings are not source text.
            while glyphs and glyphs[0]['text'].isdigit() and glyphs[0]['size'] < 0.75 * size:
                glyphs = glyphs[1:]
            if not glyphs or any(abs(g['size'] - size) > 0.35 for g in glyphs):
                continue
            face = Counter(g['fontname'].split('+')[-1] for g in glyphs).most_common(1)[0][0]
            raw = _compact(''.join(g['text'] for g in glyphs))
            if raw:
                rows.append(
                    _Row(
                        page, y, glyphs[0]['x0'], size, face, raw, glyphs, _key(re.sub(r'\(cid:\d+\)', '', raw))
                    )
                )
        yield sorted(rows, key=lambda r: (r.y, r.x))


def _frame(section, x):
    """Require an equal-width column with a known origin for horizontal measurements."""
    width = _column(section) if section is not None else None
    if width is None or not 100 <= width <= 1000:
        return None
    if _value(section, W + 'pgMar', 'gutter') not in (None, '0'):
        return None
    base = int(_value(section, W + 'pgMar', 'left')) / 20
    gap = int(_value(section, W + 'cols', 'space') or '720') / 20
    count = int(_value(section, W + 'cols', 'num') or '1')
    for i in range(count):
        left = base + i * (width + gap)
        if left - 1 <= x < left + width:
            return left, left + width
    return None


def _source_line(first, second, section):
    # A stretched space can split a printed code line. Never bridge a gutter.
    if (
        first.y == second.y
        and first.face == second.face
        and abs(first.size - second.size) <= 0.1
        and 0 < second.x - first.chars[-1]['x1'] < 2 * first.size
    ):
        frame = _frame(section, first.x)
        if frame and second.chars[-1]['x1'] <= frame[1] + 1:
            return _Row(
                first.page,
                first.y,
                first.x,
                first.size,
                first.face,
                first.raw + second.raw,
                first.chars + second.chars,
                first.key + second.key,
            )
    return first


def _same_source(block, lines):
    # Validate punctuation and case as well. Unmapped PDF glyphs can stand for
    # punctuation only, with a consistent mapping throughout the same block.
    source = ''.join(block.lines)
    tokens = re.findall(r'\(cid:\d+\)|.', ''.join(r.raw for r in lines))
    if len(tokens) != len(source):
        return False
    unknown = {}
    for token, char in zip(tokens, source, strict=True):
        if token != char and (len(token) == 1 or char.isalnum() or unknown.setdefault(token, char) != char):
            return False
    return True


def _trace(block, rows, start):
    """Match complete printed lines. Short code tokens require their whole block."""
    remaining = block.key
    first = rows[start]
    hit = []
    for j in range(start, len(rows)):
        row = rows[j]
        if hit:
            dy = row.y - hit[-1].y
            if dy > 1.7 * first.size:
                break
            if dy < 0.9 * first.size or abs(row.x - first.x) > (8 if block.literal else 4) * first.size:
                continue
        if abs(row.size - first.size) > 0.25:
            break
        if block.literal:
            line = block.lines[len(hit)]
            # A source quotation can retain leading TeX layout commands in Word.
            # Verify every following line exactly and never remove those commands.
            if line != row.raw and (hit or len(row.key) < 4 or block.quote_start != row.raw):
                break
        else:
            if block.kind == 'source' and j + 1 < len(rows):
                row = _source_line(row, rows[j + 1], block.section)
            key = row.key
            if block.kind == 'list' and not hit:
                key = _key(_MARK.sub('', row.raw))
            if not remaining.startswith(key) or (not key and (not hit or block.kind != 'source')):
                break
            remaining = remaining[len(key) :]
        hit.append(row)
        complete = len(hit) == len(block.lines) if block.literal else not remaining
        if complete:
            if block.kind == 'source' and not _same_source(block, hit):
                return None
            return hit
    return None


def _matches(blocks, pages):
    counts = Counter(b.anchor for b in blocks)
    candidates = [b for b in blocks if counts[b.anchor] == 1 and len(b.key) >= (8 if b.kind in _CODE else 12)]
    unique = {}
    for rows in _reference(pages):
        # Index the first letters, but require a unique complete trace for acceptance.
        starts = defaultdict(list)
        exact = defaultdict(list)
        for pos, row in enumerate(rows):
            exact[row.raw].append(pos)
            key = _key(_MARK.sub('', row.raw)) if _MARK.match(row.raw) else row.key
            for prefix in {row.key[:1], key[:1]}:
                starts[prefix].append(pos)
        for b in candidates:
            possible = exact[b.lines[0]] if b.literal else starts[b.key[:1]]
            if b.quote_start and b.quote_start != b.lines[0]:
                possible = possible + exact[b.quote_start]
            for pos in possible:
                hit = _trace(b, rows, pos)
                if hit:
                    unique[b.index] = hit if b.index not in unique else None
    # Two different source blocks may compete for one printed row, e.g. a
    # standalone command repeated inside a longer listing. Reject both owners.
    owners = Counter(id(row.chars[0]) for rows in unique.values() if rows for row in rows)
    return {i: rows for i, rows in unique.items() if rows and all(owners[id(r.chars[0])] == 1 for r in rows)}


def _uniform(values, tolerance):
    if values and max(values) - min(values) <= tolerance:
        return median(values)
    return None


def _list_id(block):
    p = block.nodes[0]
    num = f'{W}pPr/{W}numPr/'
    return (
        _style(p),
        _value(p, num + W + 'numId'),
        _value(p, num + W + 'ilvl'),
        _value(p, f'{W}pPr/{W}ind', 'left'),
    )


def _profiles(blocks, matches):
    """Only borrow pitch within a continuous list or matching code style and section."""
    valid = {}
    samples = defaultdict(list)
    gaps = defaultdict(list)
    previous = None
    for b in blocks:
        lines = matches.get(b.index)
        if not lines:
            continue
        first = lines[0]
        half = round(2 * first.size)
        pitches = [right.y - left.y for left, right in itertools.pairwise(lines)]
        pitch = _uniform(pitches, 0.35)
        if not 14 <= half <= 32 or (pitches and (pitch is None or not half * 0.52 <= pitch <= half * 0.82)):
            continue
        profile = (b.kind, first.face, half, b.section)
        if b.kind in ('list', 'description'):
            group = b.index
            if previous and previous.index + 1 == b.index and previous.kind == b.kind:
                prev = matches[previous.index]
                gap = first.y - prev[-1].y
                if (
                    first.page == prev[0].page
                    and abs(first.x - prev[0].x) <= first.size
                    and abs(first.size - prev[0].size) <= 0.25
                    and _list_id(previous) == _list_id(b)
                    and first.size * 1.04 <= gap <= first.size * 1.7
                ):
                    group = valid[previous.index][0]
                    if gap <= first.size * 1.4:
                        gaps[group].append(gap)
            profile = group
        samples[profile].extend(pitches)
        valid[b.index] = profile, pitch, half
        previous = b
    for b in blocks:
        if b.index not in valid:
            continue
        profile, pitch, half = valid[b.index]
        if pitch is None:
            evidence = samples[profile] or gaps[profile]
            if len(evidence) < 2 or b.kind not in _CODE | {'list', 'description'}:
                continue
            pitch = _uniform(evidence, 0.35)
            if pitch is None:
                continue
            source = 'adjacent_items' if not samples[profile] else 'matching_blocks'
        else:
            source = 'within_block'
            evidence = [r.y - l.y for l, r in itertools.pairwise(matches[b.index])]
        yield b, matches[b.index], half, round(pitch * 20), source, evidence


def _indent(block, lines):
    if block.kind not in ('list', 'Quote'):
        return {}
    first = lines[0]
    frame = _frame(block.section, first.x)
    if not frame or block.nodes[0].find(f'{W}pPr/{W}ind') is not None:
        return {}
    left = frame[0]
    if not -1 <= first.x - left <= 5 * first.size:
        return {}
    if block.kind == 'list' and _MARK.match(first.raw) and len(first.chars) >= 2:
        if _MARK.match(first.raw).end() != 1:
            return {}
        x = first.chars[1]['x0']
        if (
            0 < first.x - left
            and 0.6 * first.size <= x - first.x <= 2 * first.size
            and all(abs(r.x - x) < 1 for r in lines[1:])
        ):
            return {'left': round((x - left) * 20), 'hanging': round((x - first.x) * 20)}
    if block.kind == 'Quote' and len(lines) >= 3:
        x = _uniform([r.x for r in lines[1:]], 0.75)
        if x is not None and 0 <= x - left <= 5 * first.size and 0 <= first.x - x <= 2 * first.size:
            return {'left': round((x - left) * 20), 'firstLine': round((first.x - x) * 20)}
    return {}


def _format(block, rows, half, pitch, styles, defaults, default_spacing):
    style = styles.get(_style(block.nodes[0]))
    props = style.find(W + 'rPr') if style is not None else None

    def inherited(name, attr='val'):
        return (_value(props, W + name, attr) if props is not None else None) or (
            _value(defaults, W + name, attr) if defaults is not None else None
        )

    for p in block.nodes:
        for node in p.iter(W + 'sz'):
            size = node.get(W + 'val', '')
            if not size.isdecimal() or len(size) > 3 or int(size) > half:
                return None
    family = inherited('rFonts', 'ascii')
    size = inherited('sz')
    plain = [r for p in block.nodes for r in p.findall(W + 'r') if _text(r).strip()]
    runs = [r for r in plain if r.find(W + 'rPr') is None]
    if (
        size
        and size != str(half)
        and (
            len(runs) != len(plain)
            or (props is not None and props.find(W + 'sz') is not None and block.kind not in _CODE)
        )
    ):
        return None
    attrs = {}
    advance = None
    if block.kind in _CODE | {'source'}:
        widths = [g['x1'] - g['x0'] for row in rows for g in row.chars if g['text'].isalnum()]
        advance = _uniform(widths, 0.08) if len(widths) >= 8 else None
        if block.kind == 'source':
            # Normal can contain a long, naturally wrapped source quotation.
            # The PDF cell identifies it, but says nothing about the advance of
            # the proportional Word font. Preserve both the runs and full measure.
            if (
                advance is None
                or len(rows) < 3
                or len(runs) != len(plain)
                or size != str(half)
                or default_spacing is None
                or default_spacing.get(W + 'lineRule') != 'atLeast'
                or not re.fullmatch(r'\d{1,5}', default_spacing.get(W + 'line', ''))
                or pitch > int(default_spacing.get(W + 'line'))
            ):
                return None
        elif (
            family in ('Courier', 'Courier New')
            and advance
            and len(runs) == len(plain)
            and not inherited('w')
            and not inherited('spacing')
            and all(_text(r).isascii() for r in runs)
        ):
            # Courier New's Latin cell uses Courier metrics. Keep the existing
            # style and match measured glyph advance separately from point size.
            courier = FONT_METRICS['Courier'][1]['M'] / 1000
            width = round(100 * advance / (courier * half / 2))
            if 80 <= width <= 110 and width != 100:
                attrs['w'] = {'val': str(width)}
    if size != str(half):
        attrs['sz'] = {'val': str(half)}
    if block.kind in _CODE and attrs:
        # Only enlarge a named code style if the measured horizontal scaling
        # compensates for it. A wider cell can add lines even at the same pitch.
        scale = int(attrs.get('w', {}).get('val', '100'))
        if not re.fullmatch(r'\d{1,3}', size or '') or half * scale > int(size) * 100:
            attrs.clear()
    indent = _indent(block, rows)
    for p in block.nodes:
        pp = p.find(W + 'pPr')
        spacing = _property(pp, 'spacing')
        spacing.set(W + 'line', str(pitch))
        spacing.set(W + 'lineRule', 'exact')
        for key, val in indent.items():
            _property(pp, 'ind').set(W + key, str(val))
    if attrs:
        for run in runs:
            rp = etree.Element(W + 'rPr')
            run.insert(0, rp)
            for tag, properties in attrs.items():
                etree.SubElement(rp, W + tag, {W + k: v for k, v in properties.items()})
    return {
        'kind': block.kind,
        'paragraph': block.index,
        'paragraphs': len(block.nodes),
        'page': rows[0].page,
        'reference_lines': len(rows),
        'half_points': half,
        'line_twips': pitch,
        'indent': indent,
        'changed_runs': len(runs) if attrs else 0,
        'run_properties': attrs,
        'cell_advance_pt': round(advance, 4) if advance else None,
    }


def apply(document, styles, pages):
    """Update only measured top-level paragraphs. The caller owns the XML and PDF."""
    report = {
        'status': 'skipped',
        'changed_paragraphs': 0,
        'changed_runs': 0,
        'layout_verified': False,
        'blocks': [],
    }
    body = document.find(W + 'body')
    if body is None:
        return {**report, 'reason': 'missing_body'}
    style_map = {s.get(W + 'styleId'): s for s in styles.findall(W + 'style')}
    blocks = _blocks(body, style_map)
    report['eligible_blocks'] = len(blocks)
    if not blocks:
        return {**report, 'reason': 'no_eligible_blocks'}
    try:
        matches = _matches(blocks, pages)
    except (
        PdfminerException,
        PSException,
        AttributeError,
        LookupError,
        ArithmeticError,
        OSError,
        RuntimeError,
        TypeError,
        ValueError,
    ) as error:  # Lazy PDF reads precede all edits.
        return {**report, 'reason': 'pdf_unavailable', 'error': type(error).__name__}
    report['matched_blocks'] = len(matches)
    defaults = styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr')
    default_spacing = styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr/{W}spacing')
    for block, lines, half, pitch, source, evidence in _profiles(blocks, matches):
        result = _format(block, lines, half, pitch, style_map, defaults, default_spacing)
        if result:
            result.update(
                pitch_source=source,
                reference_face=lines[0].face,
                reference_size_pt=round(lines[0].size, 3),
                pitch_samples=len(evidence),
                pitch_range_pt=[round(min(evidence), 3), round(max(evidence), 3)],
                baseline_deltas_pt=[round(r.y - l.y, 3) for l, r in itertools.pairwise(lines)],
            )
            report['blocks'].append(result)
            report['changed_paragraphs'] += result['paragraphs']
            report['changed_runs'] += result['changed_runs']
    if report['changed_paragraphs']:
        report['status'] = 'applied'
    else:
        report['reason'] = 'insufficient_block_evidence'
    return report
