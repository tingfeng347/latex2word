"""Fit editable, single-line data tables to unambiguous ruled PDF regions.

The caption may move (or be renumbered). Require every cell to agree in
reading order, with whitespace separating columns on *all* rows. Never
reconstruct cells from PDF text or set a fixed row height.
"""
from bisect import bisect_right
from collections import Counter, defaultdict
from dataclasses import dataclass
from math import isfinite
import re
from statistics import median
import unicodedata

from lxml import etree
from pdfplumber.page import Page

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'


def _key(text):
    # Keep signs, decimal points, and math symbols. TeX can overlay accents
    # and can use typographical minus in place of an ASCII hyphen.
    return ''.join(unicodedata.normalize('NFKD', text).replace('−', '-').split())


@dataclass
class _Cell:
    node: etree._Element
    start: int
    stop: int
    text: str
    note: bool


def _data_rows(table):
    # Exclude figure/code owners, author blocks, nested tables, styled grids
    # and unsupported geometry before measuring anything.
    for ancestor in table.iterancestors():
        if ancestor.tag in (W + 'tbl', W + 'txbxContent'):
            return
        if ancestor.tag == W + 'sdt':
            tag = ancestor.find(f'{W}sdtPr/{W}tag')
            if tag is None or not tag.get(W + 'val', '').startswith(
                    ('tex2word:page-break:', 'tex2word:table:', 'tex2word:layout:widetext:')):
                return
    unsupported = (
        'tbl', 'drawing', 'pict', 'object', 'br', 'cr', 'tab', 'tblStyle', 'tblpPr',
        'tblLayout', 'tblInd', 'tblCellSpacing', 'tcMar', 'textDirection', 'hMerge',
        'gridBefore', 'gridAfter', 'ins', 'del', 'trHeight', 'tblPrEx', 'pPrChange',
        'sdt', 'sectPr', 'bidiVisual', 'tblPrChange', 'tcPrChange', 'tblGridChange')
    if next(table.iterdescendants(*(W + name for name in unsupported)), None) is not None:
        return
    if (any(p.get(W + 'val') != 'Normal' for p in table.iter(W + 'pStyle'))
            or any('code' in s.get(W + 'val', '').casefold() for s in table.iter(W + 'rStyle'))):
        return
    width = table.find(f'{W}tblPr/{W}tblW')
    if width is not None and width.get(W + 'type') != 'auto':
        return
    grid = table.findall(f'{W}tblGrid/{W}gridCol')
    columns = len(grid)
    margins = table.find(f'{W}tblPr/{W}tblCellMar')
    if margins is not None:
        # Only replace the generated equal-grid padding (tables.rs).
        try:
            padding = min(108, min(int(c.get(W + 'w', '0')) for c in grid) // 20)
        except ValueError:
            return
        if ({n.tag for n in margins} != {W + 'left', W + 'right'} or any(
                n.get(W + 'type') != 'dxa' or n.get(W + 'w') != str(padding) for n in margins)):
            return
    rows = []
    for tr in table.findall(W + 'tr'):
        row, start = [], 0
        for tc in tr.findall(W + 'tc'):
            if len(tc.findall(W + 'p')) != 1:
                return
            span = tc.find(f'{W}tcPr/{W}gridSpan')
            try:
                n = int(span.get(W + 'val', '0')) if span is not None else 1
            except ValueError:
                return
            if n < 1 or start + n > columns:
                return
            text = _key(''.join(t.text or '' for t in tc.iter(W + 't', M + 't')))
            note = next(tc.iter(W + 'footnoteReference'), None) is not None
            row.append(_Cell(tc, start, start + n, text, note))
            start += n
        if start != columns or not any(c.text for c in row):
            return
        rows.append(row)
    # At least two distinct observations in a common data column.
    numeric = defaultdict(set)
    for row in rows[1:]:
        for c in row:
            if re.match(r'^[+\-.,]?\d', c.text):
                numeric[c.start].add(c.text)
    if (len(rows) >= 3 and columns >= 2 and any(len(values) >= 2 for values in numeric.values())
            and sum(sum(bool(c.text) for c in row) >= 2 for row in rows[1:]) >= 2):
        return rows


@dataclass(frozen=True)
class _Rule:
    y: float
    weight: float
    double: bool = False


@dataclass
class _Line:
    y: float
    size: float
    glyphs: list


@dataclass
class _Match:
    page: Page
    left: float
    right: float
    rules: list[_Rule]
    lines: list[_Line]
    widths: list[int]
    margin: int

    def anchors(self):
        # Even a sub-table and a larger grid must not share PDF evidence.
        return [(self.page.page_number, line.y, line.glyphs[0][1]) for line in self.lines]


def _lines(chars):
    # Keep sub/superscripts with their row, but measure its main baseline.
    groups = []
    for y, g in sorted(chars, key=lambda item: item[0]):
        if not groups or y - groups[-1][-1][0] > .48 * max(g['size'], groups[-1][-1][1]['size']):
            groups.append([])
        groups[-1].append((y, g))
    lines = []
    for group in groups:
        y = median(b for b, _ in group)
        size = median(g['size'] for _, g in group)
        if not 5 <= size <= 16 or any(abs(b - y) > .5 * size for b, _ in group):
            return []
        # A TeX accent can start at the same x as the base letter.
        glyphs = [(char, g['x0'], g['x1'], b) for b, g in sorted(
            group, key=lambda pair: (pair[1]['x0'], -pair[0])) for char in _key(g['text'])]
        lines.append(_Line(y, size, glyphs))
    return lines


def _regions(page, counts):
    """Group aligned horizontal rules, clipping *before* baseline grouping."""
    if page.rotation or page.bbox[:2] != (0, 0):
        return
    groups = defaultdict(list)
    for edge in (*page.lines, *page.rects):
        if edge['width'] >= 30 and edge['height'] <= 1.5:
            y = (edge['top'] + edge['bottom']) / 2
            weight = max(edge['height'], edge['linewidth'] or 0.4)
            if 0 < weight <= 2:
                groups[round(edge['x0'], 1), round(edge['x1'], 1)].append(_Rule(y, weight))
    for (left, right), rules in groups.items():
        if len(rules) < 2:
            continue
        edges = []
        for rule in sorted(rules, key=lambda r: r.y):
            if edges and rule.y - edges[-1].y < 3:
                prev = edges.pop()
                rule = _Rule((prev.y + rule.y) / 2, rule.weight, rule.y - prev.y > .7)
            edges.append(rule)
        if len(edges) < 2:
            continue
        # Pre-group successive strips once, even for a dense line plot.
        ys = [rule.y for rule in edges]
        groups_by_y = [[] for _ in edges[1:]]
        for g in page.chars:
            if not left <= (g['x0'] + g['x1']) / 2 <= right or not g['text'].strip():
                continue
            y = page.height - g['matrix'][5]
            if ys[0] < y < ys[-1]:
                groups_by_y[bisect_right(ys, y) - 1].append((y, g))
        strips = [_lines(group) if all(g['upright'] for _, g in group) else [] for group in groups_by_y]
        for i in range(len(strips)):
            lines = []
            for j in range(i, len(strips)):
                if not strips[j]:
                    break
                lines.extend(strips[j])
                if len(lines) > max(counts):
                    break
                if len(lines) in counts:
                    yield left, right, edges[i:j + 2], list(lines)


def _boxes(row, line, grouped, leading):
    """Consume whole cells, including footnote markers, without fuzzy hits."""
    chars = line.glyphs
    text = ''.join(g[0] for g in chars)
    pos = 0
    boxes = []
    for cell in row:
        if not cell.text:
            continue
        token = cell.text
        if not text.startswith(token, pos):
            # TeX number formatting can leave thousands groups separated by
            # thin spaces, which don't appear as PDF glyphs.
            if not re.fullmatch(r'[+-]?\d{0,3}(,\d{3})+(\.\d+)?', token):
                return
            # Reject ordinary decimal commas. Non-leading separators must
            # coincide with a real inter-group gap rather than a digit pair.
            cuts = [pos + m.start() - j for j, m in enumerate(re.finditer(',', token))]
            token = token.replace(',', '')
            if not text.startswith(token, pos) or any(
                    k > pos and chars[k][1] - chars[k - 1][2] < .08 * line.size for k in cuts):
                return
            (leading if cuts[0] == pos else grouped).add(cell.start)
        end = pos + len(token)
        if cell.note:
            if end == len(chars) or chars[end][3] >= line.y - .2 * line.size:
                return
            end += 1
        boxes.append((cell, chars[pos][1], max(c[2] for c in chars[pos:end])))
        pos = end
    if pos == len(chars):
        return boxes


def _measure(rows, page, left, right, rules, lines):
    boxes = []
    grouped, leading = set(), set()
    for row, line in zip(rows, lines):
        current = _boxes(row, line, grouped, leading)
        if not current:
            return
        boxes.extend(current)
    # A leading separator alone cannot prove a thousands grouping convention.
    if not leading.issubset(grouped):
        return
    size = median(line.size for line in lines)
    if (not isfinite(size) or any(abs(line.size - size) > .6 for line in lines)
            or any(not .95 * size <= b.y - a.y <= 2.2 * size for a, b in zip(lines, lines[1:]))
            or not .5 * size <= lines[0].y - rules[0].y <= 2 * size
            or not 0 < rules[-1].y - lines[-1].y <= size):
        return
    # A boundary must lie in the common whitespace between the two columns.
    # Spanning headers are checked against their union, never one column.
    cuts = [left]
    for col in range(1, rows[0][-1].stop):
        before = max((x1 for c, _, x1 in boxes if c.stop == col), default=right)
        after = min((x0 for c, x0, _ in boxes if c.start == col), default=left)
        if after - before < 1:
            return
        cuts.append((before + after) / 2)
    cuts.append(right)
    margin = 3.0
    for cell, x0, x1 in boxes:
        a, b = cuts[cell.start], cuts[cell.stop]
        if not a - .2 <= x0 < x1 <= b + .2:
            return
        # Leave some space for a different Word face, especially long formula
        # labels in an otherwise very dense numeric grid.
        margin = min(margin, (b - a - (x1 - x0) * 1.06 - .7) / 2)
    positions = [round(20 * (x - left)) for x in cuts]
    widths = [b - a for a, b in zip(positions, positions[1:])]
    if min(widths) < 20 * size:
        return
    return _Match(page, left, right, rules, lines, widths, max(0, round(20 * margin)))


def _available_width(table):
    # The terminating section describes the content preceding it, including
    # a table wrapped in a float-page content control.
    sections = table.xpath('following::w:sectPr[1]', namespaces={'w': W[1:-1]})
    if not sections:
        return None
    section = sections[0]
    size = section.find(W + 'pgSz')
    margins = section.find(W + 'pgMar')
    cols = section.find(W + 'cols')
    if size is None or margins is None:
        return None
    try:
        width = int(size.get(W + 'w', '0')) - sum(
            int(margins.get(W + name, '0')) for name in ('left', 'right', 'gutter'))
        if cols is None:
            return width
        n = int(cols.get(W + 'num', '1'))
        if n < 1 or cols.get(W + 'equalWidth') in ('false', '0'):
            return 0
        return (width - (n - 1) * int(cols.get(W + 'space', '720'))) // n
    except ValueError:
        return 0


def _ensure(parent, tag, after=''):
    """Insert missing OOXML properties after their schema predecessors."""
    node = parent.find(W + tag)
    if node is None:
        node = etree.Element(W + tag)
        predecessors = {W + t for t in after.split()}
        pos = next((i for i, child in enumerate(parent) if child.tag not in predecessors), len(parent))
        parent.insert(pos, node)
    return node


def _width(node, twips):
    node.set(W + 'type', 'dxa')
    node.set(W + 'w', str(twips))


def _font(properties, half):
    # Never replace an explicit size or override a character style.
    if any(properties.find(W + t) is not None for t in ('sz', 'szCs', 'rStyle', 'vertAlign', 'position')):
        return
    before = ('rStyle rFonts b bCs i iCs caps smallCaps strike dstrike outline shadow emboss imprint '
              'noProof snapToGrid vanish webHidden color spacing w kern position')
    _ensure(properties, 'sz', before).set(W + 'val', str(half))
    _ensure(properties, 'szCs', before + ' sz').set(W + 'val', str(half))


def _paragraph(p, half, pitch):
    pp = _ensure(p, 'pPr')
    if pp.find(W + 'spacing') is None:
        spacing = _ensure(pp, 'spacing', 'pStyle keepNext keepLines pageBreakBefore framePr widowControl '
                          'numPr suppressLineNumbers pBdr shd tabs suppressAutoHyphens kinsoku wordWrap '
                          'overflowPunct topLinePunct autoSpaceDE autoSpaceDN bidi adjustRightInd snapToGrid')
        for key, value in [('before', '0'), ('after', '0'), ('line', str(pitch)), ('lineRule', 'atLeast')]:
            spacing.set(W + key, value)
    # The paragraph mark can otherwise force the Normal line height even
    # when every visible run is small. Leave all fields and math unmodified.
    if pp.find(W + 'rPr') is None:
        _font(etree.SubElement(pp, W + 'rPr'), half)
    if next(p.iter(W + 'fldChar', W + 'instrText'), None) is not None:
        return
    for run in p.findall(W + 'r'):
        if run.find(W + 't') is not None:
            _font(_ensure(run, 'rPr'), half)


def _borders(pr, rows, rules, lines, no_vertical):
    # The converter emits either a uniform fallback grid or booktabs rules
    # on individual cells. Do not erase custom borders, shading or colors.
    grid = pr.find(W + 'tblBorders')
    default = {W + 'val': 'single', W + 'sz': '4', W + 'color': 'auto'}
    implicit = grid is None or (len(grid) == 6 and all(dict(edge.attrib) == default for edge in grid))
    fallback = (no_vertical and implicit and not any(
        c.node.find(f'{W}tcPr/{W}tcBorders') is not None for row in rows for c in row))
    if fallback and grid is not None:
        for edge in grid:
            edge.set(W + 'val', 'nil')
    elif not fallback and (grid is None or not all(e.get(W + 'val') == 'nil' for e in grid)):
        return
    for rule in rules:
        i = sum(line.y < rule.y for line in lines)
        side = 'bottom' if i else 'top'
        for cell in rows[max(0, i - 1)]:
            props = cell.node.find(W + 'tcPr')
            if fallback:
                borders = _ensure(props, 'tcBorders', 'cnfStyle tcW gridSpan hMerge vMerge')
                edge = etree.SubElement(borders, W + side)
                edge.set(W + 'val', 'double' if rule.double else 'single')
            else:
                edge = props.find(f'{W}tcBorders/{W}{side}')
                if (edge is None or len(edge.attrib) != 4 or edge.get(W + 'val') != 'single'
                        or edge.get(W + 'color') != 'auto'
                        or edge.get(W + 'sz') not in ('6', '8') or edge.get(W + 'space') != '0'):
                    continue
            edge.set(W + 'sz', str(max(2, round(rule.weight * 8))))


def _shading(table, rows, match):
    """Require repeated, unambiguous cell-shaped fills with matching edges."""
    page = match.page
    if (next(table.iter(W + 'shd', W + 'color', W + 'highlight'), None) is not None or not page.rects
            or page.bbox != (0, 0, page.width, page.height) or page.cropbox != page.bbox
            or page.width * page.height > 1_500_000):
        return {}
    positions = [match.left]
    for width in match.widths:
        positions.append(positions[-1] + width / 20)
    fills = {}
    for row, line in zip(rows, match.lines):
        for cell in row:
            if not re.fullmatch(r'[+\-]?[\d.,]+', cell.text):
                continue
            rects = [r for r in page.rects if r.get('fill') and r['top'] < line.y < r['bottom']
                     and abs(r['x0'] - positions[cell.start]) < 1
                     and abs(r['x1'] - positions[cell.stop]) < 1
                     and line.size <= r['height'] < 2 * line.size]
            if len(rects) == 1:
                fills[cell.node] = rects[0]
    if (len(fills) < 4 or len({r['top'] for r in fills.values()}) < 2
            or len({r['x0'] for r in fills.values()}) < 2):
        return {}
    # Let the PDF renderer handle the document's color spaces. Only RGB
    # values enter the XML, never a raster or a replacement for the cell.
    try:
        image = page.to_image(resolution=144).original
    except Exception:  # Optional rendering may be unavailable for a stream.
        return {}
    result = {}
    for tc, rect in fills.items():
        crop = image.crop(tuple(round(2 * rect[k]) for k in ('x0', 'top', 'x1', 'bottom')))
        colors = crop.getcolors()
        if colors:
            count, rgb = max(colors)
            if count >= .6 * crop.width * crop.height and max(rgb) - min(rgb) >= 10 and sum(rgb) >= 330:
                result[tc] = '%02X%02X%02X' % rgb
    return result if len(result) == len(fills) else {}


def _fit(table, rows, match):
    page, left, right = match.page, match.left, match.right
    rules, lines = match.rules, match.lines
    widths, margin = match.widths, match.margin
    shading = _shading(table, rows, match)
    pr = _ensure(table, 'tblPr')
    before = 'tblStyle tblpPr tblOverlap bidiVisual tblStyleRowBandSize tblStyleColBandSize'
    _width(_ensure(pr, 'tblW', before), sum(widths))
    if abs(left + right - page.width) < 1 and pr.find(W + 'jc') is None:
        _ensure(pr, 'jc', before + ' tblW').set(W + 'val', 'center')
    before += ' tblW jc tblCellSpacing tblInd tblBorders shd'
    _ensure(pr, 'tblLayout', before).set(W + 'type', 'fixed')
    mar = _ensure(pr, 'tblCellMar', before + ' tblLayout')
    _width(_ensure(mar, 'left', 'top'), margin)
    _width(_ensure(mar, 'right', 'top left bottom'), margin)
    for col, width in zip(table.findall(f'{W}tblGrid/{W}gridCol'), widths):
        col.set(W + 'w', str(width))
    pitches, sizes, math_cells = [], [], []
    # Account for the glyph descent and horizontal border (also charged
    # by Word). Don't put the bottom padding of the table above its header.
    previous = rules[0].y - .22 * lines[0].size
    for row_index, (row, line) in enumerate(zip(rows, lines), 1):
        pitch = line.y - previous - sum(r.weight for r in rules if previous < r.y < line.y)
        pitch = max(line.size, pitch)
        previous = line.y
        pitches.append(round(20 * pitch))
        # Numeric glyphs and text in the same TeX size can have different
        # font metrics. Keep the mark consistent with a uniform explicit size.
        half = round(line.size * 2)
        explicit = {run.find(f'{W}rPr/{W}sz') for c in row for run in c.node.iter(W + 'r', M + 'r')
                    if run.find(W + 't') is not None or run.find(M + 't') is not None}
        explicit = {n.get(W + 'val') if n is not None else None for n in explicit}
        if len(explicit) == 1:
            value = explicit.pop()
            if value and re.fullmatch(r'\d{1,3}', value) and abs(int(value) - half) <= 1:
                half = int(value)
        sizes.append(half)
        for c in row:
            props = _ensure(c.node, 'tcPr')
            width = sum(widths[c.start:c.stop])
            _width(_ensure(props, 'tcW', 'cnfStyle'), width)
            if next(c.node.iter(M + 'oMath'), None) is not None:
                math_cells.append(dict(row=row_index, column=c.start + 1, usable_twips=width - 2 * margin))
            if c.node in shading:
                shd = _ensure(props, 'shd', 'cnfStyle tcW gridSpan hMerge vMerge tcBorders')
                shd.set(W + 'val', 'clear')
                shd.set(W + 'fill', shading[c.node])
            _paragraph(c.node.find(W + 'p'), half, pitches[-1])
    no_vertical = not any(g['width'] < 1 and g['height'] > 3 and left - 1 <= g['x0'] <= right + 1
                          and g['top'] < rules[-1].y and g['bottom'] > rules[0].y
                          for g in (*page.lines, *page.rects))
    _borders(pr, rows, rules, lines, no_vertical)
    return dict(page=page.page_number, width_twips=sum(widths), grid_twips=widths, margin_twips=margin,
                shaded_cells=len(shading), matched_cells=sum(bool(c.text) for row in rows for c in row),
                half_points=sizes, line_twips=pitches, math_cells_to_verify=math_cells,
                baselines_pt=[round(line.y, 2) for line in lines], rules_pt=[round(r.y, 2) for r in rules])


def _matches(candidates, pages):
    hits = defaultdict(list)
    claims = Counter()
    if candidates:
        counts = defaultdict(list)
        for i, rows in candidates.items():
            counts[len(rows)].append(i)
        for page in pages:
            for left, right, rules, lines in _regions(page, counts):
                for i in counts[len(lines)]:
                    match = _measure(candidates[i], page, left, right, rules, lines)
                    if match:
                        claims.update(match.anchors())
                        hits[i].append(match)
    return hits, claims


def apply(document, styles, pages):
    """Mutate only verified native tables. The caller owns the package and PDF."""
    tables = list(document.iter(W + 'tbl'))
    report = dict(status='skipped', tables=len(tables), applied_tables=0, layout_verified=False)
    normal = styles.find(f'{W}style[@{W}styleId="Normal"]')
    if ((normal is not None and any(normal.find(W + key) is not None for key in ('basedOn', 'pPr', 'rPr')))
            or any(s is not normal and s.get(W + 'type') == 'paragraph'
                   and s.get(W + 'default') in ('1', 'true', 'on') for s in styles.findall(W + 'style'))):
        return {**report, 'reason': 'custom_normal'}
    details = [dict(table=i + 1, status='skipped', reason='unsupported_grid') for i in range(len(tables))]
    candidates = {i: rows for i, t in enumerate(tables) if (rows := _data_rows(t))}
    report.update(candidate_tables=len(candidates), details=details)
    try:
        hits, claims = _matches(candidates, pages)
    except Exception as error:  # Lazy PDF failure could hide a second match.
        return {**report, 'reason': 'pdf_unavailable', 'error': type(error).__name__}
    for i, rows in candidates.items():
        if not hits[i]:
            details[i]['reason'] = 'no_exact_match'
        elif len(hits[i]) > 1 or any(claims[key] > 1 for key in hits[i][0].anchors()):
            details[i]['reason'] = 'ambiguous_match'
        else:
            match = hits[i][0]
            available = _available_width(tables[i])
            if available is not None and sum(match.widths) > available + 2:
                details[i]['reason'] = 'exceeds_section'
                continue
            details[i] = dict(table=i + 1, status='applied', **_fit(tables[i], rows, match))
            report['applied_tables'] += 1
            report['status'] = 'applied'
    return report
