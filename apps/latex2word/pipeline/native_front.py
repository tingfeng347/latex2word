"""Calibrate an editable title block against first-page PDF text and rules.

Only local formatting is written. No reordering, field reconstruction, new
breaks, style edits, or font-family substitutions are required.
"""
from collections import Counter, defaultdict
from dataclasses import dataclass
from itertools import islice
import math
import re
from statistics import median
import unicodedata

from lxml import etree
from pdfminer.fontmetrics import FONT_METRICS

from .native_columns import opening_columns

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
WP = '{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'


def _key(text):
    return ''.join(c for c in unicodedata.normalize('NFKC', text).casefold() if c.isalnum())


def _val(node, path, attr='val', default=''):
    child = node.find(W + path.replace('/', '/' + W))
    return child.get(W + attr, default) if child is not None else default


def _style(p):
    return _val(p, 'pPr/pStyle')


def _tag(sdt):
    return _val(sdt, 'sdtPr/tag')


def _text(run):
    return ''.join(t.text or '' for t in run.findall(W + 't'))


def _rows(p):
    """Visible text runs per hard line. Never apply exact leading to objects."""
    if any(n.tag in (W + 'drawing', W + 'pict', W + 'object', W + 'del', M + 'oMath',
                     W + 'txbxContent', W + 'tab') for n in p.iter()):
        return []
    rows = [[]]
    for run in p.iter(W + 'r'):
        for node in run:
            if node.tag in (W + 'br', W + 'cr'):
                if node.get(W + 'type', 'textWrapping') != 'textWrapping':
                    return []
                rows.append([])
            elif node.tag == W + 't' and node.text and (not rows[-1] or run is not rows[-1][-1]):
                rows[-1].append(run)
    return rows


def _keys(p):
    return [_key(''.join(_text(r) for r in row if _val(r, 'rPr/vertAlign') != 'superscript'))
            for row in _rows(p)]


@dataclass(frozen=True)
class _Line:
    key: str
    y: float  # text matrix baseline from page top, in points
    left: float
    right: float
    size: float
    font: str
    pieces: tuple = ()

    @property
    def center(self):
        return (self.left + self.right) / 2


def _lines(page):
    # Fold in slightly raised/lowered letters (TeX logos and subscripts).
    # Splitting on wide gaps keeps two-column abstracts and bylines distinct.
    groups = defaultdict(list)
    for c in page.chars:
        if (c.get('upright', True) and c['text'].strip() and c.get('matrix')
                and c['matrix'][0] > 0 and 0 < c['size'] < 100
                and 0 < c['matrix'][5] < page.height and 0 <= c['x0'] < c['x1'] <= page.width):
            groups[round(page.height - c['matrix'][5], 1)].append(c)
    lines = []
    for y in sorted(groups, key=lambda k: -len(groups[k])):
        if y not in groups:
            continue
        chars = [c for b in list(groups) if abs(b - y) <= 2.2 for c in groups.pop(b)]
        parts = []
        for c in sorted(chars, key=lambda item: item['x0']):
            if not parts or c['x0'] - parts[-1][-1]['x1'] > max(12, c['size']):
                parts.append([])
            parts[-1].append(c)
        for part in parts:
            text = _key(''.join(c['text'] for c in part))
            if not text:
                continue
            baseline = median(page.height - c['matrix'][5] for c in part)
            font = Counter(c['fontname'].split('+')[-1] for c in part).most_common(1)[0][0]
            lines.append(_Line(text, baseline, part[0]['x0'], part[-1]['x1'],
                               median(c['size'] for c in part), font))
    return sorted(lines, key=lambda line: (line.y, line.left))


def _matches(p, lines, *, byline=False):
    """Require a whole normalized paragraph, allowing wraps within its column."""
    keys = _keys(p)
    key = ''.join(keys)
    if not all(keys) or len(key) < 4:
        return []
    hits = []
    footnote = p.find('.//' + W + 'footnoteReference') is not None
    for first in lines:
        if not key.startswith(first.key) and not first.key.startswith(key):
            continue
        run, rest, line = [], key, first
        while True:
            run.append(line)
            if (line.key == rest or (footnote and line.key.startswith(rest) and line.key[len(rest):].isdigit())
                    or (byline and len(run) == len(keys) > 1 and line.key == rest + 'and')):
                hits.append(run)
                break
            if not rest.startswith(line.key):
                break
            rest = rest[len(line.key):]
            neighbors = [n for n in lines if 0.8 * line.size < n.y - line.y < 2 * line.size
                         and (abs(n.left - line.left) < 18 or abs(n.center - line.center) < 10)
                         and (rest.startswith(n.key) or n.key.startswith(rest))]
            if len(neighbors) != 1:
                break
            line = neighbors[0]
    return [hit for hit in hits if all(6 <= line.size <= 42 for line in hit)
            and _pitch(hit) >= max(line.size for line in hit)]


def _bylines(paragraphs, lines):
    """Resolve repeated affiliations in occurrence order, never from footnotes."""
    grouped = defaultdict(list)
    for line in lines:
        grouped[round(line.y, 1)].append(line)
    for row in grouped.values():
        if len(row) > 1 and max(x.size for x in row) - min(x.size for x in row) < 0.5:
            row.sort(key=lambda x: x.left)
            first = row[0]
            lines.append(_Line(''.join(x.key for x in row), first.y, first.left, row[-1].right,
                               first.size, first.font, tuple(row)))
    keys = [''.join(_keys(p)) for p in paragraphs]
    counts, seen, matches = Counter(keys), Counter(), {}
    for p, key in zip(paragraphs, keys):
        if len(key) < 4:
            continue
        hits = _matches(p, lines, byline=True)
        if not hits and len(_keys(p)) == 1:
            # Conjunctions and date labels can be supplied by the TeX class.
            hits = [[x] for x in lines if 6 <= x.size <= 24 and not x.pieces and (
                (len(key) >= 6 and any(c.isdigit() for c in key) and x.key.endswith(key)
                 and len(x.key) <= len(key) + 8) or
                (key in x.key and any(other != key and len(other) >= 4 and other in x.key.replace(key, '')
                                      for other in keys)))]
        if len(hits) == counts[key]:
            matches[p] = sorted(hits, key=lambda h: h[0].y)[seen[key]]
        seen[key] += 1
    return matches


# Insert only the missing properties, preserving schema order and extensions.
_ORDER = {
    'pPr': 'pStyle keepNext keepLines pageBreakBefore framePr widowControl numPr suppressLineNumbers '
           'pBdr shd tabs suppressAutoHyphens kinsoku wordWrap overflowPunct topLinePunct autoSpaceDE '
           'autoSpaceDN bidi adjustRightInd snapToGrid spacing ind contextualSpacing mirrorIndents '
           'suppressOverlap jc textDirection textAlignment textboxTightWrap outlineLvl divId cnfStyle '
           'rPr sectPr pPrChange',
    'rPr': 'rStyle rFonts b bCs i iCs caps smallCaps strike dstrike outline shadow emboss imprint '
           'noProof snapToGrid vanish webHidden color spacing w kern position sz szCs highlight u '
           'effect bdr shd fitText vertAlign rtl cs em lang eastAsianLayout specVanish oMath rPrChange',
    'tcPr': 'cnfStyle tcW gridSpan hMerge vMerge tcBorders shd noWrap tcMar textDirection tcFitText '
            'vAlign hideMark cellIns cellDel cellMerge tcPrChange',
    'tcMar': 'top left bottom right',
    'pBdr': 'top left bottom right between bar',
}
_ORDER = {W + k: {W + name: i for i, name in enumerate(v.split())} for k, v in _ORDER.items()}


def _set(parent, name, **attrs):
    node = parent.find(W + name)
    if node is None:
        node = etree.Element(W + name)
        order = _ORDER.get(parent.tag, {})
        pos = next((i for i, c in enumerate(parent) if order.get(c.tag, 100) > order.get(node.tag, 0)),
                   len(parent))
        parent.insert(pos, node)
    for k, v in attrs.items():
        node.set(W + k, str(v))
    return node


def _size(rpr, size):
    for name in ('sz', 'szCs'):
        _set(rpr, name, val=round(2 * size))


def _name_spacing(row, pieces):
    spaces = [r for r in row if not _text(r).strip('\u2003')]
    if len(spaces) != len(pieces) - 1:
        return
    for r, a, b in zip(spaces, pieces, pieces[1:]):
        # The converter emits em spaces between names. Keep the original text.
        gap = b.left - a.right - 0.35 * a.size  # reserve space for a raised marker
        extra = gap / len(_text(r)) - a.size
        if 0 < extra < 2 * a.size:
            _set(_set(r, 'rPr'), 'spacing', val=round(20 * extra))


def _alignment(props, lines, frame):
    if not frame or any(_val(props, 'ind', attr, '0') != '0' for attr in
                        ('left', 'right', 'start', 'end', 'firstLine', 'hanging')):
        return None
    left, right, _ = frame
    # Full-width lines do not distinguish centered text from flush-left text.
    short = [line for line in lines if line.right - line.left < (right - left) * 0.95]
    if short:
        for alignment, distances in (
                ('center', [line.center - (left + right) / 2 for line in short]),
                ('left', [line.left - left for line in short]),
                ('right', [line.right - right for line in short])):
            if all(abs(dx) <= 3 for dx in distances):
                _set(props, 'jc', val=alignment)
                return alignment
    return None


def _format(p, lines, pitch, before, *, after=0, role, frame=None):
    props = _set(p, 'pPr')
    alignment = _alignment(props, lines, frame) if role in ('title', 'subtitle', 'abstract_heading') else None
    gaps = {name: round(20 * max(0, value)) for name, value in [('before', before), ('after', after)]
            if value is not None}
    _set(props, 'spacing', line=round(20 * pitch), lineRule='exact', **gaps)
    _size(_set(props, 'rPr'), lines[-1].size)
    rows = _rows(p)
    for i, row in enumerate(rows):
        line = lines[i] if len(rows) == len(lines) else lines[0]
        bold = re.search(r'bold|cmbx|(?:libertine|biolinum)tb', line.font, re.I)
        italic = re.search(r'italic|oblique|cmti|cmsl', line.font, re.I)
        if role == 'subtitle' and line.pieces:
            _name_spacing(row, line.pieces)
        for run in row:
            rp = _set(run, 'rPr')
            _size(rp, line.size)
            if role == 'subtitle':
                _set(rp, 'i', val=int(bool(italic)))
            if bold and role in ('title', 'subtitle', 'abstract_heading'):
                _set(rp, 'b', val=1)
    for marker in p.iter(W + 'footnoteReference'):
        _size(_set(marker.getparent(), 'rPr'), lines[-1].size)
    return {'role': role, 'alignment': alignment,
            'first_y': round(lines[0].y, 2), 'last_y': round(lines[-1].y, 2),
            'half_points': [round(2 * line.size) for line in lines], 'line_twips': round(20 * pitch),
            'before_twips': gaps.get('before'), 'after_twips': gaps.get('after')}


def _author_cells(table):
    """Recognize the writer's borderless, one-row author grid before matching."""
    borders = table.find(W + 'tblPr/' + W + 'tblBorders')
    rows = table.findall(W + 'tr')
    if (len(rows) != 1 or _val(table, 'tblPr/jc') != 'center'
            or _val(table, 'tblPr/tblLayout', 'type') != 'fixed'
            or _val(table, 'tblPr/tblW', 'type') != 'dxa'
            or any(n.tag in (W + 'tblCaption', W + 'tblDescription', W + 'tblStyle',
                             W + 'gridSpan', W + 'vMerge', W + 'hMerge') for n in table.iter())
            or borders is None or len(borders) != 6
            or any(edge.get(W + 'val') != 'nil' for edge in borders)
            or rows[0].find(W + 'trPr/' + W + 'cantSplit') is None):
        return []
    cells = rows[0].findall(W + 'tc')
    if len(cells) != len(table.findall(W + 'tblGrid/' + W + 'gridCol')):
        return []
    paragraphs = []
    for cell in cells:
        p = cell.find(W + 'p')
        if (p is None or len(cell) != 2 or _style(p) or _val(p, 'pPr/jc') != 'center'
                or _val(cell, 'tcPr/tcW', 'type') != 'dxa'
                or len(_keys(p)) < 2 or any(len(k) < 2 for k in _keys(p))):
            return []
        paragraphs.append(p)
    return paragraphs


def _grid_matches(tables, lines):
    matched = []
    for table in tables:
        row = []
        for p in _author_cells(table):
            # An affiliation, city or even a name may recur elsewhere. Resolve
            # the complete cell by both x position and the sequence of lines.
            keys = _keys(p)
            candidates = []
            for first in lines:
                if first.key != keys[0]:
                    continue
                cell = [first]
                for key in keys[1:]:
                    hits = [n for n in lines if n.key == key and abs(n.center - first.center) < 8
                            and 0.8 * n.size <= n.y - cell[-1].y <= 1.8 * n.size]
                    if len(hits) != 1:
                        break
                    cell.append(hits[0])
                if len(cell) == len(keys) and all(6 <= n.size <= 24 for n in cell):
                    candidates.append(cell)
            if len(candidates) != 1:
                return []
            row.append((p, candidates[0]))
        if (not row or any(abs(a[0].y - b[0].y) > 1 or b[0].center <= a[0].center
                           for (_, a), (_, b) in zip(row, row[1:]))
                or (matched and not 0 < row[0][1][0].y - max(c[-1].y for _, c in matched[-1])
                    <= 4 * row[0][1][0].size)):
            return []
        matched.append(row)
    # A matching contact table can contain email addresses too. Require
    # either an author identifier, or the name/affiliation size hierarchy.
    if not any('orcid.org/' in (n.text or '') for t in tables for n in t.iter(W + 'instrText')):
        email = any(re.search(r'\S+@\S+\.\S+', _text(r)) for t in tables for r in t.iter(W + 'r'))
        if not email or any(cell[0].size < cell[-1].size + 0.5 for row in matched for _, cell in row):
            return []
    return matched


def _legacy_list(nodes):
    # A description list inside a legacy abstract is emitted as Normal with
    # a bold term, a double space and a hanging block. Require the closing
    # continuous section on the final item as well as later PDF confirmation.
    items = []
    for p in nodes:
        if p.tag != W + 'p' or _style(p) != 'Normal' or not _val(p, 'pPr/ind', 'left'):
            break
        runs = p.findall(W + 'r')
        if (len(runs) < 3 or runs[0].find(W + 'rPr/' + W + 'b') is None
                or _text(runs[1]) != '  ' or _val(p, 'pPr/numPr/numId')):
            break
        items.append(p)
        if p.find(W + 'pPr/' + W + 'sectPr') is not None:
            return items if _val(p, 'pPr/sectPr/type') == 'continuous' and len(items) >= 2 else []
    return []


def _scope(body):
    authors, tables, abstract, items = [], [], [], []
    nodes = list(body)[1:]
    while nodes and nodes[0].tag == W + 'p' and _style(nodes[0]) in ('Subtitle', 'Author'):
        authors.append(nodes.pop(0))
    while nodes and nodes[0].tag == W + 'tbl' and _author_cells(nodes[0]):
        tables.append(nodes.pop(0))
    teaser = None
    if nodes and nodes[0].tag == W + 'sdt' and _tag(nodes[0]).startswith('tex2word:figure:'):
        teaser = nodes.pop(0)
    if (nodes and nodes[0].tag == W + 'p' and len(nodes[0]) == 1
            and _val(nodes[0], 'pPr/sectPr/type') == 'continuous'):
        nodes.pop(0)
    if nodes and _tag(nodes[0]) == 'tex2word:abstract-section:1:abstract':
        content = nodes[0].find(W + 'sdtContent')
        for child in content if content is not None else ():
            if child.tag == W + 'p' and _style(child) in ('Normal', 'Abstract'):
                abstract.append((child, 'abstract'))
            elif _tag(child) == 'tex2word:abstract-section-title:1':
                p = child.find(W + 'sdtContent/' + W + 'p')
                if p is not None and _style(p) in ('ArticleAbstractHeading', 'UnnumberedHeading1'):
                    abstract.append((p, 'abstract_heading'))
    else:
        while nodes and nodes[0].tag == W + 'p' and _style(nodes[0]) == 'Abstract':
            p = nodes.pop(0)
            heading = not abstract and _val(p, 'pPr/jc') == 'center' and len(''.join(_keys(p))) <= 30
            abstract.append((p, 'abstract_heading' if heading else 'abstract'))
        if (abstract and abstract[-1][1] == 'abstract'
                and abstract[-1][0].find(W + 'pPr/' + W + 'sectPr') is None):
            items = _legacy_list(nodes)
    return authors, tables, teaser, abstract, items


def _abstract_matches(abstract, items, lines):
    matched = []
    for p, role in abstract + [(item, 'abstract_item') for item in items]:
        hits = _matches(p, lines)
        if len(hits) != 1:
            break
        hit = hits[0]
        if matched:
            last = matched[-1][1][-1]
            if not 0 < hit[0].y - last.y < 4 * last.size:
                break
            if role == 'abstract_item' and (abs(last.size - hit[0].size) > 0.5
                                            or abs(last.left - hit[0].left) > 2):
                break
        if role == 'abstract' and (len(''.join(n.key for n in hit)) < 12
                                   or max(n.size for n in hit) - min(n.size for n in hit) > 0.6):
            break
        matched.append((p, hit, role))
    if len(matched) != len(abstract) + len(items):
        matched = matched[:len(abstract)]
    return matched if any(role == 'abstract' for _, _, role in matched) else []


def _frame(body, page):
    section = next(body.iter(W + 'sectPr'), None)
    if section is None:
        return None
    width = int(_val(section, 'pgSz', 'w', 0)) / 20
    left, right, top = (int(_val(section, 'pgMar', attr, 0)) / 20 for attr in ('left', 'right', 'top'))
    if abs(width - page.width) <= 2 and 0 < left + right < width and top > 0:
        return left, width - right, top
    return None


def _pitch(lines):
    if len(lines) == 1:
        return lines[0].size * 1.15
    return median(b.y - a.y for a, b in zip(lines, lines[1:]))


def _gap(last, first, pitch):
    # Approximate the descender reserve in Word's fixed-height line box.
    return max(0, first.y - last.y - pitch + 0.2 * (first.size - last.size))


def _rules(page, title, frame, pitch):
    """Use a pair of native paragraph borders for two corroborating PDF rules."""
    if not frame:
        return {}
    left, right, _ = frame
    hits = defaultdict(list)
    for shape in [*getattr(page, 'lines', []), *getattr(page, 'rects', [])]:
        if abs(shape['x0'] - left) > 2 or abs(shape['x1'] - right) > 2:
            continue
        width = shape['bottom'] - shape['top']
        y = (shape['bottom'] + shape['top']) / 2
        if width < 0.1:
            width = shape.get('linewidth') or 0
        elif not shape.get('fill'):
            continue
        if not 0.25 <= width <= 8:
            continue
        above = title[0].y - pitch + 0.2 * title[0].size - (y + width / 2)
        below = y - width / 2 - (title[-1].y + 0.2 * title[-1].size)
        if 0 <= above <= 31:
            hits['top'].append((y - width / 2, width, above))
        if 0 <= below <= 31:
            hits['bottom'].append((y - width / 2, width, below))
    if len(hits['top']) == len(hits['bottom']) == 1:
        return {k: v[0] for k, v in hits.items()}
    return {}


def _title_layout(title, match, frame, rules, pitch, after):
    props = _set(title, 'pPr')
    before = None
    if frame:
        y = match[0].y - pitch + 0.2 * match[0].size
        before = min(36, (rules['top'][0] if rules else y) - frame[2])
    if rules:
        borders = _set(props, 'pBdr')
        for side, (_, width, gap) in rules.items():
            border = _set(borders, side, val='single', sz=round(8 * width), space=round(gap))
            if W + 'color' not in border.attrib:
                border.set(W + 'color', 'auto')
    elif props.find(W + 'pBdr') is not None:
        # Unknown border padding already consumes space above/below the title.
        before = after = None
    record = _format(title, match, pitch, before, after=after, role='title', frame=frame)
    record['rules'] = {side: {'top_pt': round(y, 2), 'width_pt': round(width, 2), 'space_pt': round(gap)}
                       for side, (y, width, gap) in rules.items()}
    return record


def _teaser_top(teaser, page, last):
    if teaser is None:
        return None
    extent = teaser.find('.//' + WP + 'inline/' + WP + 'extent')
    if extent is None:
        return None
    width, height = (int(extent.get(k, 0)) / 12700 for k in ('cx', 'cy'))
    hits = [img['top'] for img in getattr(page, 'images', [])
            if abs(img['width'] - width) < 2 and abs(img['height'] - height) < 2
            and last.y < img['top'] <= last.y + 4 * last.size]
    return hits[0] if len(hits) == 1 else None


def _teaser_caption(teaser, top, frame, page, lines):
    """The headings pass starts after the abstract, beyond the spanning teaser."""
    if (top is None or not frame or not _tag(teaser).endswith(':spanning')
            or teaser.find(f'{W}sdtPr/{W}lock') is not None):
        return
    content = teaser.find(W + 'sdtContent')
    if content is None or len(content) != 2 or _style(content[1]) != 'Caption':
        return
    p = content[1]
    extents = content[0].findall(f'.//{WP}inline/{WP}extent')
    if (len(extents) != 1 or abs(int(extents[0].get('cx')) / 12700 - (frame[1] - frame[0])) > 2
            or len(_rows(p)) != 1 or next(p.iter(W + 'ins', W + 'rStyle', W + 'rPrChange'), None) is not None):
        return
    bottom = top + int(extents[0].get('cy')) / 12700
    hits = _matches(p, lines)
    if len(hits) != 1 or len(hits[0]) != 1:
        return
    line = hits[0][0]
    if (not 7 <= line.size <= 14 or not line.size <= line.y - bottom <= 3 * line.size
            or abs(line.center - (frame[0] + frame[1]) / 2) > 2
            or not re.search(r'bold|cmbx|(?:libertine|biolinum)tb', line.font, re.I)):
        return
    # A bold label alone is insufficient. Check the caption body as well.
    if any(c['fontname'].split('+')[-1] != line.font or abs(c['size'] - line.size) > .25
           for c in page.chars if c.get('matrix') and c['text'].strip() and line.left <= c['x0'] < line.right
           and abs(page.height - c['matrix'][5] - line.y) <= 2.2):
        return
    # Match the complete rendered caption, but never change a field or its
    # cache. The only editable targets are plain, direct text runs.
    if (p.find('.//' + W + 'fldSimple') is not None
            or any(c.getparent().tag != W + 'r' or c.getparent().getparent() is not p
                   or len(c.getparent().findall(W + 'fldChar')) != 1 for c in p.iter(W + 'fldChar'))):
        return
    runs = []
    depth = 0
    for run in p.findall(W + 'r'):
        field = _val(run, 'fldChar', 'fldCharType')
        if field:
            if field == 'begin':
                depth += 1
            elif depth and field in ('end', 'separate'):
                depth -= int(field == 'end')
            else:
                return
        elif not depth and _text(run):
            runs.append(run)
    size = str(round(2 * line.size))
    if (not depth and runs and all(_val(r, 'rPr/b') in ('', '1', 'true', 'on')
            and all(_val(r, 'rPr/' + slot) in ('', size) for slot in ('sz', 'szCs')) for r in runs)):
        return runs, line


def _grid_layout(grid, frame, image_top):
    records = []
    staggered = len({len(row) for row in grid}) > 1
    for i, row in enumerate(grid):
        # One paragraph per cell: distribute the measured height across its
        # hard lines. Allow enough room for the larger name on the first line.
        pitches = [max(lines[0].size, (lines[-1].y - lines[0].y) / (len(lines) - 1))
                   for _, lines in row]
        last = max((lines[-1] for _, lines in row), key=lambda n: n.y)
        after = None
        if i + 1 < len(grid):
            following = grid[i + 1][0][1]
            after = _gap(last, following[0], _pitch(following))
        elif image_top is not None:
            after = image_top - last.y - 0.2 * last.size
        table = row[0][0].getparent().getparent().getparent()
        # Keep adjacent grids at the same full width even for a short final row.
        adjust = False
        if frame:
            left, right, _ = frame
            width = math.floor(20 * (right - left) / len(row)) / 20
            deltas = [median(n.center for n in lines) - (left + (j + 0.5) * width)
                      for j, (_, lines) in enumerate(row)]
            adjust = all(abs(dx) < width / 4 and width - 2 * abs(dx) >= max(n.right - n.left for n in lines) - 2
                         for dx, (_, lines) in zip(deltas, row))
            insets = [dict(left=round(40 * max(0, dx)), right=round(40 * max(0, -dx))) for dx in deltas]
            if staggered:
                # WPS can share the outer cell margins of adjacent grids, shifting
                # *both* rows. Keep these margins neutral and the offsets local to
                # each centered paragraph. Do not replace custom indents.
                for (p, _), inset in zip(row, insets):
                    ind = p.find(f'{W}pPr/{W}ind')
                    if ind is not None and any(v not in ('0', str(inset.get(k.removeprefix(W), 0)))
                                               for k, v in ind.items()):
                        adjust = False
            if adjust:
                _set(table.find(W + 'tblPr'), 'tblW', type='dxa', w=round(20 * width) * len(row))
        for j, ((p, lines), pitch) in enumerate(zip(row, pitches)):
            if adjust:
                column = table.find(W + 'tblGrid')[j]
                column.set(W + 'w', str(round(20 * width)))
                tc = p.getparent().find(W + 'tcPr')
                _set(tc, 'tcW', type='dxa', w=round(20 * width))
                margins = _set(tc, 'tcMar')
                for side, value in insets[j].items():
                    _set(margins, side, type='dxa', w=0 if staggered else value)
                if staggered:
                    _set(p.find(W + 'pPr'), 'ind', **insets[j])
            record = _format(p, lines, pitch, 0, after=after, role='author_cell')
            record.update(row=i, column=j, inset_calibrated=adjust,
                          center_pt=round(median(n.center for n in lines), 2))
            records.append(record)
    return records


def _abstract_indent(p, lines, role, frame):
    if not frame or role == 'abstract_heading':
        return
    left, right, _ = frame
    # A short, left-column abstract also matches the text margin. Never
    # interpret a column gutter or a ragged last line as a right indent.
    x = min(n.left for n in lines)
    indent = x - left
    if not 1 < indent < (right - left) / 4:
        return
    props = p.find(W + 'pPr')
    if role == 'abstract_item':
        _set(props, 'ind', left=round(20 * indent))
    elif (len(lines) >= 2 and abs(lines[0].right + x - left - right) <= 3
          and 0 <= lines[0].left - x <= 2 * lines[0].size):
        _set(props, 'ind', left=round(20 * indent), right=round(20 * indent),
             firstLine=round(20 * (lines[0].left - x)))


def _abstract_width(p, lines, styles):
    """Try a small width correction only for justified, uniform Latin prose.

    An extra line can arise from word wrapping even with matching leading.
    Estimate the line count *and* last-line width; keep natural Word reflow.
    """
    if (len(lines) < 5 or styles is None or _val(p, 'pPr/jc') != 'both' or len(_rows(p)) != 1
            or any(n.tag in (W + 'rFonts', W + 'spacing', W + 'kern') for rp in p.iter(W + 'rPr') for n in rp)
            or any(_val(r, 'rPr/rStyle') for r in _rows(p)[0])):
        return None
    family = _val(styles, 'docDefaults/rPrDefault/rPr/rFonts', 'ascii')
    metrics = {'Times New Roman': 'TimesNewRoman', 'Times': 'Times-Roman',
               'Arial': 'Arial', 'Helvetica': 'Helvetica'}.get(family)
    if not metrics:
        return None
    for style in styles.findall(W + 'style'):
        if (style.get(W + 'styleId') in ('Normal', _style(p))
                and (style.find(W + 'rPr/' + W + 'rFonts') is not None
                     or _val(style, 'basedOn') not in ('', 'Normal'))):
            return None
    spans = [n.right - n.left for n in lines]
    width = median(spans[:-1])
    if width < 100 or max(abs(s - width) for s in spans[:-1]) > 3:
        return None
    advances = FONT_METRICS[metrics][1]
    size = round(2 * lines[0].size) / 2
    text = ''.join(_text(r) for r in _rows(p)[0])
    if not text.isascii() or any(c not in advances for c in text):
        return None
    words = [sum(advances[c] for c in word) * size / 1000 for word in text.split()]
    space = advances[' '] * size / 1000
    if not words or max(words) >= width:
        return None
    for percent in range(100, 95, -1):
        count, used = 1, 0
        for word in words:
            if (used + word) * percent > 100 * width:
                count += 1
                used = 0
            used += word + space
        if count < len(lines) or count == len(lines) and percent == 100:
            break
        if count == len(lines) and abs((used - space) * percent / 100 - spans[-1]) < width * 0.12:
            if all(_val(r, 'rPr/w') in ('', str(percent)) for r in _rows(p)[0]):
                return percent
    return None


def _opening_text(p):
    """Plain writer paragraphs only, including our own formatting on a second pass."""
    rows = _rows(p)
    allowed = ('pStyle', 'ind', 'jc', 'spacing', 'rPr', 'keepLines', 'keepNext', 'numPr')
    props = p.find(W + 'pPr')
    return (len(rows) == 1 and bool(rows[0]) and props is not None
            and all(c.tag in (W + 'pPr', W + 'r') for c in p)
            and all(c.tag in (W + 'rPr', W + 't') for c in p.findall(f'{W}r/*'))
            and all(c.tag.removeprefix(W) in allowed for c in props)
            and all(set(ind.attrib) <= {W + 'firstLine'} for ind in props.findall(W + 'ind'))
            and _val(props, 'jc') in ('', 'both', 'left')
            and all(_val(props, flag, default='1') in ('1', 'true', 'on') for flag in ('keepNext', 'keepLines'))
            and next(p.iter(W + 'rtl', W + 'vanish', W + 'rStyle', W + 'rPrChange'), None) is None)


def _opening(summary, grid, lines, page):
    """Match existing inline keywords, an author note and the first short lead.

    The writer emits the note after the keywords even if the PDF places the note
    at the left foot and the keywords on the right. Keep that editable order.
    """
    if not grid or not summary or summary[-1][2] != 'abstract':
        return
    block = summary[-1][0].getparent().getparent()
    if (block is None or _tag(block) != 'tex2word:abstract-section:1:abstract'
            or block.find(f'{W}sdtPr/{W}lock') is not None or summary[-1][0].getnext() is not None):
        return
    geo = opening_columns(block, page)
    group = list(islice(block.itersiblings(), 4))
    if (not geo or len(group) != 4 or any(p.tag != W + 'p' for p in group)
            or [_style(p) for p in group] != ['Normal', 'Normal', 'Heading1', 'Normal']
            or not all(_opening_text(p) for p in group)):
        return
    words, note, heading, lead = group
    label, mark = _rows(words)[0][0], _rows(note)[0][0]
    if (not re.fullmatch(r'[1-9][0-9]{0,8}', _val(heading, 'pPr/numPr/numId'))
            or any(p.find(f'{W}pPr/{W}numPr') is not None for p in (words, note, lead))
            or _text(label).strip() != 'Keywords:' or label.find(f'{W}rPr/{W}b') is None
            or _val(label, 'rPr/b') in ('0', 'false', 'off')
            or _val(mark, 'rPr/vertAlign') != 'superscript' or not _text(mark).isdecimal()
            or not any(_text(r) == _text(mark) and _val(r, 'rPr/vertAlign') == 'superscript'
                       for row in grid for p, _ in row for r in p.iter(W + 'r'))):
        return
    # A shared first-line indent is generated by the writer. An asymmetric
    # override must not be treated as a matching pair of opening paragraphs.
    if _val(words, 'pPr/ind', 'firstLine', '0') != _val(note, 'pPr/ind', 'firstLine', '0'):
        return
    hits = [_matches(p, lines) for p in (words, note, lead)]
    if any(len(hit) != 1 for hit in hits):
        return
    kw, foot, prose = (hit[0] for hit in hits)
    key = ''.join(_keys(heading))
    titles = [n for n in lines if key and n.key.endswith(key) and n.key[:-len(key)].isdecimal()]
    if (len(titles) != 1 or len(kw) != 2 or kw[0].key != _key(_text(label)) or len(foot) != 1
            or not 2 <= len(prose) <= 8 or len(prose[0].key) < 16):
        return
    title = titles[0]
    left, right = geo.starts
    end = summary[-1][1][-1]
    if (any(abs(n.left - left) > 4 or n.right > left + geo.column + 2 for n in (end, *foot))
            or any(abs(n.left - right) > 2 or n.right > right + geo.column + 2 for n in (*kw, title, *prose))
            or not summary[0][1][0].y <= kw[0].y < kw[-1].y < title.y
            or not title.size <= prose[0].y - title.y <= 2 * title.size
            or not 6 <= foot[0].size < kw[1].size < kw[0].size <= 16
            or abs(title.size - kw[0].size) > 1 or abs(prose[0].size - kw[1].size) > .5):
        return
    # Keep explicit sizes and indents. On a repeated pass the only local
    # sizes allowed are the ones we wrote for the matching PDF row.
    for p, rows in ((words, kw), (note, foot)):
        for i, run in enumerate(_rows(p)[0]):
            target = str(round(2 * rows[min(i, len(rows) - 1)].size))
            if any(_val(run, 'rPr/' + key) not in ('', target) for key in ('sz', 'szCs')):
                return
        mark_size = str(round(2 * rows[-1].size))
        if (next(p.iter(W + 'position', W + 'fitText'), None) is not None
                or any(_val(p, 'pPr/rPr/' + key) not in ('', mark_size) for key in ('sz', 'szCs'))):
            return
    # Budget the two native paragraphs between the two left-column anchors.
    # Only a modest heading gap can carry over from the right column: the PDF
    # may contain publisher-generated material absent from the native story.
    gap = (_gap(end, foot[0], _pitch(foot)) - len(kw) * _pitch(kw)) / 2
    before = min(2 * _pitch(titles), _gap(kw[-1], title, _pitch(titles)) - gap - _pitch(foot))
    if not (0 <= gap <= 2 * _pitch(kw) and before >= 0):
        return
    for p, rows in ((words, kw), (note, foot), (heading, titles)):
        expected = {W + 'before': str(round(20 * (before if p is heading else gap)))}
        if p is not heading:
            expected.update({W + 'after': '0', W + 'line': str(round(20 * _pitch(rows))), W + 'lineRule': 'exact'})
        if any(expected.get(k) != v for s in p.findall(f'{W}pPr/{W}spacing') for k, v in s.items()
               if p is not heading or k.startswith(W + 'before')):
            return
    return dict(paragraphs=((words, kw, 'keywords'), (note, foot, 'author_note')), gap=gap,
                heading=heading, title=title, before=before, lead=lead, count=len(prose))


def _opening_layout(records, paragraphs, gap, heading, title, before, lead, count):
    for p, lines, role in paragraphs:
        record = _format(p, lines, _pitch(lines), gap, role=role)
        if role == 'keywords':
            # Preserve the inline label and its separator. No forced line break.
            for r in _rows(p)[0][1:]:
                _size(_set(r, 'rPr'), lines[1].size)
        pp = p.find(W + 'pPr')
        if pp.find(W + 'ind') is None:
            _set(pp, 'ind', firstLine=0)
        _set(pp, 'jc', val='left')
        record['alignment'] = 'left'
        records.append(record)
    _set(heading.find(W + 'pPr'), 'spacing', before=round(20 * before))
    _set(heading.find(W + 'pPr'), 'keepNext')
    _set(lead.find(W + 'pPr'), 'keepLines')
    return dict(reference_heading_column=2, reference_heading_y=round(title.y, 2), lead_lines=count,
                heading_before_twips=round(20 * before))


def _measure(document, styles, page):
    body = document.find(W + 'body')
    if body is None or not len(body) or body[0].tag != W + 'p' or _style(body[0]) != 'Title':
        return 'no leading Title paragraph'
    title = body[0]
    lines = _lines(page)
    hits = _matches(title, lines)
    if (len(hits) != 1 or len(''.join(_keys(title))) < 6 or hits[0][0].y > page.height * 0.4
            or len(hits[0]) < len(_rows(title))):
        return 'no unique first-page title match'
    match = hits[0]
    if not all(9 <= n.size <= 42 and math.isfinite(n.y) for n in match):
        return 'implausible title metrics'
    frame = _frame(body, page)
    authors, tables, teaser, abstract, items = _scope(body)
    rest = [n for n in lines if n.y > match[-1].y]
    summary = _abstract_matches(abstract, items, rest)
    widths = {p: _abstract_width(p, cell, styles) for p, cell, role in summary if role == 'abstract'}
    limit = summary[0][1][0].y if summary else page.height * 0.55
    header = [n for n in rest if n.y < limit]
    grid = _grid_matches(tables, header)
    matched = _bylines(authors, header)
    image_top = None
    if grid:
        last = max((cell[-1] for _, cell in grid[-1]), key=lambda n: n.y)
        image_top = _teaser_top(teaser, page, last)
    pitch = _pitch(match)
    rules = _rules(page, match, frame, pitch)
    if not matched and not grid and not summary and not rules:
        return 'no corroborating front matter'
    if len(match) == 1 and frame and not rules:
        size = match[0].size
        pitch = max(1.05 * size, min(pitch, match[0].y - frame[2] + 0.2 * size))
    after = None
    next_lines = matched.get(authors[0]) if authors else grid[0][0][1] if grid else None
    if next_lines:
        after = _gap(match[-1], next_lines[0], _pitch(next_lines))
        if rules:
            after -= rules['bottom'][1] + round(rules['bottom'][2])
        if frame and not rules:
            after -= max(0, frame[2] + pitch - 0.2 * match[0].size - match[0].y)
        after = min(36, after)
    result = {'status': 'applied', 'layout_verified': False,
              'matched_authors': len(matched), 'author_paragraphs': len(authors),
              'author_grids': len(grid), 'author_cells': sum(map(len, grid)),
              'abstract_paragraphs': len(summary), 'title_lines': len(match),
              'author_line_count': sum(len(cell) for row in grid for _, cell in row),
              'unmatched_subtitles': [i for i, p in enumerate(authors) if p not in matched]}
    return dict(result=result, title_args=(title, match, frame, rules, pitch, after),
                authors=authors, matched=matched, grid=grid, image_top=image_top,
                summary=summary, widths=widths, separate=teaser is not None or bool(tables),
                opening=_opening(summary, grid, rest, page),
                caption=_teaser_caption(teaser, image_top, frame, page, header))


def _apply_layout(result, title_args, authors, matched, grid, image_top, summary, widths, separate, opening, caption):
    _, match, frame, *_ = title_args
    records = [_title_layout(*title_args)]
    # Some source classes collect names first and affiliations second. Their
    # PDF instead interleaves the two. Applying absolute gaps in source order
    # would count those affiliations twice and introduce large empty blocks.
    ordered = list(matched.values())
    monotone = all(a[-1].y < b[0].y for a, b in zip(ordered, ordered[1:]))
    result['bylines_in_pdf_order'] = monotone
    previous = None
    for p in authors:
        cell = matched.get(p)
        if cell:
            pitch = _pitch(cell)
            before = min(24, _gap(previous, cell[0], pitch)) if previous and monotone else 0
            records.append(_format(p, cell, pitch, before, role='subtitle', frame=frame))
        previous = cell[-1] if cell else None
    records.extend(_grid_layout(grid, frame, image_top))
    if caption:
        runs, line = caption
        for r in runs:
            props = _set(r, 'rPr')
            _size(props, line.size)
            _set(props, 'b', val=1)
        result['teaser_caption'] = dict(reference_y=round(line.y, 2), half_points=round(2 * line.size), bold=True)
    if summary:
        if separate:
            previous = None
        elif not authors:
            previous = match[-1]
        for i, (p, cell, role) in enumerate(summary):
            pitch = _pitch(cell)
            if role == 'abstract_item' and len(cell) == 1:
                pitch = _pitch(summary[i - 1][1])
            before = min(36, _gap(previous, cell[0], pitch)) if previous else 0
            after = None if i == len(summary) - 1 else 0
            records.append(_format(p, cell, pitch, before, after=after, role=role, frame=frame))
            if widths.get(p):
                records[-1]['width_percent'] = widths[p]
                for r in _rows(p)[0]:
                    _set(_set(r, 'rPr'), 'w', val=widths[p])
            _abstract_indent(p, cell, role, frame)
            previous = cell[-1]
    if opening:
        result['publication'] = _opening_layout(records, **opening)
    result['changes'] = records
    return result


def apply(document, styles, pages):
    """Modify only word/document.xml in place. Caller owns the pages and package."""
    try:
        page = next(iter(pages), None)
        if page is None:
            return {'status': 'skipped', 'reason': 'no reference page'}
        result = _measure(document, styles, page)
    except Exception as exc:  # pdfplumber resolves PDF resources lazily, before any XML edits
        return {'status': 'skipped', 'reason': f'unusable front matter: {type(exc).__name__}'}
    if isinstance(result, str):
        return {'status': 'skipped', 'reason': result}
    return _apply_layout(**result)
