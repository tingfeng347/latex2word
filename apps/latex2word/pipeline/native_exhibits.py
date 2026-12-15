"""Fit native pictures and listing panels to their own reference PDF frames.

Read the float pass's caption index without performing float placement. Require
one reference page to contain the complete caption *and* every panel. Nothing
here inserts a break, moves a block or edits text, fields, styles or media.
"""
from collections import Counter
from dataclasses import dataclass
from difflib import SequenceMatcher
from math import isfinite
import re
from statistics import median
import unicodedata

from lxml import etree
from pdfminer.layout import LTFigure
from pdfminer.pdftypes import resolve1
from pdfminer.utils import apply_matrix_rect

from . import native_floats as floats
from .native_tables import _available_width, _ensure, _width

W = floats.W
WP = floats.WP
A = '{http://schemas.openxmlformats.org/drawingml/2006/main}'
PIC = '{http://schemas.openxmlformats.org/drawingml/2006/picture}'
EMU = 12700  # per PDF point
_VIDEO = re.compile(r'^(?:video|视频)\s*(\d+|[IVXLCDM]+)\s*[.:：．]', re.I)


@dataclass(frozen=True)
class _Box:
    left: float
    top: float
    right: float
    bottom: float

    @property
    def width(self):
        return self.right - self.left

    @property
    def height(self):
        return self.bottom - self.top

    def contains(self, x, y):
        return self.left <= x <= self.right and self.top <= y <= self.bottom


@dataclass
class _Exhibit:
    kind: str
    content: etree._Element
    caption: etree._Element
    key: str
    number: str


def _video(p):
    """Writer fallback: linked frames, whitespace between them, raw caption tail."""
    if p.tag != W + 'p' or len(list(p.iter(W + 'drawing'))) < 2:
        return
    # Only accept complete, separate HYPERLINK results. No prose between
    # drawings, line breaks or tabs. The trailing TeX stays in the same runs.
    events, suffix = [], []
    for child in p:
        if child.tag == W + 'pPr':
            continue
        if child.tag != W + 'r':
            return
        for el in child:
            if el.tag == W + 'rPr':
                continue
            if el.tag == W + 't':
                suffix.append(el.text or '')
            elif el.tag == W + 'fldChar':
                events.append(el.get(W + 'fldCharType'))
            elif el.tag == W + 'instrText' and re.match(r'\s*HYPERLINK\s', el.text or '', re.I):
                events.append('link')
            elif el.tag == W + 'drawing' and not ''.join(suffix).strip():
                events.append('drawing')
                suffix.clear()
            else:
                return
    if events != ['begin', 'link', 'separate', 'drawing', 'end'] * events.count('drawing'):
        return
    match = re.fullmatch(r'\s*(?:\\setfloatlink[^{}\\]*)?\\caption\s*\{\s*'
                         r'(?:\\label\{[^{}]*\})?([^{}]+)\}\s*', ''.join(suffix))
    if match and len(floats._key(match[1])) >= 20:
        return _Exhibit('video', p, p, floats._key(match[1]), '')


def _candidates(children):
    for f in floats._floats(children):
        if f.content.tag == W + 'p':
            kind = 'picture'
        elif next(f.content.iter(W + 'drawing'), None) is not None:
            kind = 'image_grid'
        elif f.kind == 'Figure' and any(s.get(W + 'val') == 'SourceCode'
                                        for s in f.content.iter(W + 'pStyle')):
            kind = 'code_grid'
        else:
            continue
        # Only bottom captions, including a last caption in a clearpage SDT.
        if (len(f.nodes) == 2 and f.content is not floats._wrapped(f.nodes[0])) or (
                len(f.nodes) == 1 and f.content.getnext() is not f.caption):
            continue
        yield _Exhibit(kind, f.content, f.caption, f.key, f.number)
    for node in children:
        if (item := _video(node)) is not None:
            yield item


def _caption(reference, item):
    """Match by caption body, not sequence numbers. Also require its suffix
    on this page: a long prefix alone cannot establish a same-page group.
    """
    hits = {}
    if item.kind == 'video':
        starts = [(page, row.y, w['x0']) for page, rows in reference.rows.items()
                  for row in rows for w in row.words if w['text'].casefold().startswith(('video', '视频'))]
        pattern = _VIDEO
    else:
        label = floats._caption(item.caption)
        found = reference.caption(floats._kind(label), item.key)
        if not found:
            return
        starts = [(found.position.page, found.position.y, found.x)]
        pattern = floats.LABEL
    for page, y, x in starts:
        for right in (reference.widths[page] / 2, reference.widths[page]):
            if right <= x:
                continue
            value = ''
            edge = x
            for row in reference.rows[page]:
                if not y <= row.y <= y + 135:
                    continue
                words = [w for w in row.words if x - 4 <= w['x0'] < right]
                if not words:
                    continue
                edge = max(edge, max(w['x1'] for w in words))
                value += ''.join(w['text'] for w in words)
                label = pattern.match(value)
                if not label:
                    break
                key = floats._key(value[label.end():])
                if not key.startswith(item.key):
                    # Long labels can contain interleaved subscripts or a
                    # renumbered REF. Check the *same* reading end to end.
                    n = len(item.key)
                    if item.kind == 'video' or n < 48 or not key.startswith(item.key[:18]):
                        continue
                    suffix = key.find(item.key[-14:], n - 19, n + 5)
                    if suffix < 0 or SequenceMatcher(None, item.key, key[:suffix + 14],
                                                     autojunk=False).ratio() < .95:
                        continue
                hits[page, y, x] = (page, _Box(x, y, edge, max(w['bottom'] for w in words)))
                break
            if (page, y, x) in hits:
                break
    if len(hits) == 1:
        return next(iter(hits.values()))


def _frames(page):
    """Top-level Form and Image XObjects only, never nested plot details.

    A PDF Form BBox is (xmin, ymin, xmax, ymax). The layout object's bbox
    can instead treat the final coordinates as *sizes*, notably for cropped
    graphics. Transform the original BBox using the actual placement matrix.
    """
    objects = resolve1(page.page_obj.resources.get('XObject', {}))
    for obj in page.layout:
        if not isinstance(obj, LTFigure) or obj.name not in objects:
            continue
        source = resolve1(objects[obj.name])
        bbox = resolve1(source.get('BBox'))
        if bbox is not None:
            x0, y0, x1, y1 = apply_matrix_rect(obj.matrix, tuple(map(resolve1, bbox)))
        else:
            x0, y0, x1, y1 = obj.bbox
        if (0 <= x0 < x1 <= page.width + .1 and 0 <= y0 < y1 <= page.height + .1):
            yield _Box(x0, page.height - y1, x1, page.height - y0)


def _room(node):
    width = _available_width(node)
    if not width or width <= 0:
        return
    section = node.xpath('following::w:sectPr[1]', namespaces={'w': W[1:-1]})[0]
    margins = section.find(W + 'pgMar')
    height = int(section.find(W + 'pgSz').get(W + 'h')) - sum(
        abs(int(margins.get(W + k))) for k in ('top', 'bottom'))
    if height > 0:
        return width / 20, height / 20


def _pictures(node):
    """Return both synchronized extents, rejecting custom transformations."""
    for drawing in node.iter(W + 'drawing'):
        inline = drawing.find(WP + 'inline')
        if inline is None or len(drawing) != 1 or next(inline.iter(A + 'srcRect'), None) is not None:
            raise ValueError('unsupported drawing')
        outer = inline.find(WP + 'extent')
        transforms = inline.findall(f'.//{PIC}pic/{PIC}spPr/{A}xfrm')
        if (outer is None or len(transforms) != 1 or transforms[0].get('rot', '0') != '0'
                or any(transforms[0].get(k) not in (None, '0', 'false') for k in ('flipH', 'flipV'))
                or len(list(inline.iter(A + 'blip'))) != 1):
            raise ValueError('unsupported picture')
        inner = transforms[0].find(A + 'ext')
        if inner is None or any(outer.get(k) != inner.get(k) for k in ('cx', 'cy')):
            raise ValueError('inconsistent extents')
        width, height = (int(outer.get(k)) / EMU for k in ('cx', 'cy'))
        if not 0 < min(width, height) or not isfinite(width + height):
            raise ValueError('invalid extents')
        yield outer, inner, width, height


def _resize_plan(pictures, boxes):
    edits = []
    for (outer, inner, w, h), box in zip(pictures, boxes, strict=True):
        # Rasterization can round the original by a pixel. Never stretch it
        # to hide an aspect mismatch, even when every other cell matches.
        if abs((w / h) / (box.width / box.height) - 1) > .015:
            raise ValueError('aspect mismatch')
        scale = min(box.width / w, box.height / h)
        if max(w, h) * abs(scale - 1) > .25:
            edits.append((outer, inner, round(w * scale * EMU), round(h * scale * EMU)))
    return edits


def _inline(item, page, cap, width, styles):
    pictures = list(_pictures(item.content))
    frames = sorted((b for b in _frames(page) if 0 <= cap.top - b.bottom <= 24
                     and b.right > cap.left and b.left < cap.left + width), key=lambda b: b.left)
    if (not pictures or len(frames) != len(pictures) or min(b.height for b in frames) < 10
            or any(abs(b.top - frames[0].top) > 2 or abs(b.bottom - frames[0].bottom) > 2
                   for b in frames) or any(a.right > b.left for a, b in zip(frames, frames[1:]))):
        return
    # In two columns a similarly sized picture above the neighbouring
    # caption is not evidence for this one. Require overlapping centres.
    left, right = frames[0].left, frames[-1].right
    if not (cap.left <= (left + right) / 2 <= cap.right or left <= (cap.left + cap.right) / 2 <= right):
        return
    reserved = 0
    indent = item.content.find(f'{W}pPr/{W}ind')
    if indent is not None:
        reserved = sum(max(0, int(indent.get(W + k, '0'))) for k in ('left', 'firstLine', 'right')) / 20
    if item.kind == 'video':
        # Include inter-frame spaces in the line budget. Keep the actual
        # text runs (including the trailing TeX caption) intact.
        default = floats._val(styles, 'docDefaults/rPrDefault/rPr/sz') or '22'
        text = floats._text(item.content)
        reserved += (len(text) - len(text.lstrip())) * int(default) / 2
    if max(right - left, sum(b.width for b in frames) + reserved) > width + .1:
        return
    return frames, frames[0].top, max(b.bottom for b in frames), _resize_plan(pictures, frames)


@dataclass
class _Grid:
    rows: list
    widths: list[int]
    boxes: list[_Box]
    heights: list[float]
    top: float
    bottom: float
    edits: list
    pitch: int = 0
    minima_twips: list[int] | None = None


def _rows(table):
    """Rectangular, unmerged writer grids only. Reject ordinary mixed cells."""
    grid = table.find(W + 'tblGrid')
    if grid is None or any(c.tag != W + 'gridCol' for c in grid):
        return
    cols = len(grid)
    trs = table.findall(W + 'tr')
    rows = [row.findall(W + 'tc') for row in trs]
    if (cols < 2 or not rows or any(len(row) != cols for row in rows)
            or any(n.tag not in (W + 'trPr', W + 'tc') for tr in trs for n in tr)
            or any(n.tag not in (W + 'tblPr', W + 'tblGrid', W + 'tr') for n in table)
            or next(table.iter(*(W + t for t in ('gridSpan', 'vMerge', 'hMerge', 'gridBefore',
                    'gridAfter', 'tcMar', 'tblpPr', 'tblInd', 'tblCellSpacing', 'tblStyle', 'noWrap',
                    'textDirection', 'fldChar', 'fldSimple', 'instrText', 'footnoteReference'))), None)
            is not None or table.find('.//' + W + 'tbl') is not None):
        return
    return rows


def _cell_chars(page, box):
    return [c for c in page.chars if box.contains((c['x0'] + c['x1']) / 2,
                                                 (c['top'] + c['bottom']) / 2)]


def _image_cell(cell):
    # tex2word places a figure SDT and a mandatory empty end paragraph
    # in a cell. Only the latter may get the tiny exact line height.
    parts = [n for n in cell if n.tag != W + 'tcPr']
    if len(parts) == 2:
        tail = parts.pop()
        if tail.tag != W + 'p' or any(n.tag != W + 'pPr' for n in tail):
            return False
    if len(parts) != 1:
        return False
    image = parts[0]
    if image.tag == W + 'sdt':
        content = image.find(W + 'sdtContent')
        if floats._owner(image) != floats.FIGURE or content is None or len(content) != 1:
            return False
        image = content[0]
    return floats._picture(image) and not floats._text(cell).strip()


def _image_row_minima(table, rows, heights):
    """Convert PDF rule-centre distances to native minimum heights in twips.

    WPS adds half of each bounding stroke outside the minimum. Only the
    writer's unambiguous cell rules qualify: one top, then a bottom per row
    shared with the next row. Leave the full height for uncertain borders.
    """
    full = [round(20 * h) for h in heights]
    borders = table.find(f'{W}tblPr/{W}tblBorders')
    sides = ('top', 'left', 'bottom', 'right', 'insideH', 'insideV')
    if (borders is None or [edge.tag for edge in borders] != [W + side for side in sides]
            or any(edge.get(W + 'val') != 'nil' for edge in borders)):
        return full
    strokes = []
    for i, row in enumerate(rows):
        expected = [W + 'bottom'] if i else [W + 'top', W + 'bottom']
        sizes = set()
        for cell in row:
            edges = cell.findall(f'{W}tcPr/{W}tcBorders/*')
            if [edge.tag for edge in edges] != expected:
                return full
            for edge in edges:
                if (edge.get(W + 'val') != 'single' or edge.get(W + 'space') != '0'
                        or edge.get(W + 'color') != 'auto' or len(edge.attrib) != 4
                        or not re.fullmatch(r'[1-9][0-9]?', edge.get(W + 'sz', ''))):
                    return full
            sizes.add(tuple(int(edge.get(W + 'sz')) for edge in edges))
        if len(sizes) != 1:
            return full
        strokes.extend(sizes.pop())
    # Border sizes are eighths of a point. Round only the final minimum.
    minima = [round(20 * (h - (a + b) / 16))
              for h, a, b in zip(heights, strokes[:-1], strokes[1:], strict=True)]
    return minima if min(minima) > 0 else full


def _image_layout_matches(table, rows, widths, minima):
    """Allow the writer's auto grid or our own measured layout on a re-run."""
    tw = table.find(f'{W}tblPr/{W}tblW')
    if tw is not None and (tw.get(W + 'type'), tw.get(W + 'w')) not in (
            ('auto', '0'), ('dxa', str(sum(widths)))):
        return False
    if any(m.get(W + 'w') != '0' for m in table.findall(f'{W}tblPr/{W}tblCellMar/*')):
        return False
    for column, target in zip(table.find(W + 'tblGrid'), widths):
        if column.get(W + 'w') not in (None, str(target)):
            return False
    for row, minimum in zip(rows, minima):
        tr = row[0].getparent()
        if any(h.get(W + 'val') != str(minimum) for h in tr.iter(W + 'trHeight')):
            return False
        for cell, target in zip(row, widths):
            if floats._val(cell, 'tcPr/vAlign') not in ('', 'center') or any(
                    w.get(W + 'w') != str(target) for w in cell.iter(W + 'tcW')):
                return False
    for p in table.iter(W + 'p'):
        spacing = p.find(f'{W}pPr/{W}spacing')
        if spacing is not None and any(spacing.get(W + k, v) != v for k, v in (
                ('before', '0'), ('after', '0'), ('line', '20'), ('lineRule', _image_line_rule(p)))):
            return False
    return True


def _image_line_rule(p):
    # Never use an exact (potentially clipping) height on visible content.
    return 'exact' if all(n.tag == W + 'pPr' for n in p) else 'atLeast'


def _image_grid(table, page, cap, width):
    rows = _rows(table)
    if (not rows or len(rows) < 2 or any(not _image_cell(c) for row in rows[1:] for c in row)
            or any(len(c.findall(W + 'p')) != 1 or not floats._key(floats._text(c))
                   or any(n.tag not in (W + 'tcPr', W + 'p') for n in c)
                   or c.find('.//' + W + 'drawing') is not None for c in rows[0])):
        return
    # Require one rule above and below each row and the matching header
    # text in each column. This also establishes the available row padding.
    rules = sorted((r for r in page.lines if r['height'] < .5 and abs(r['width'] - width) < 1
                    and r['top'] < cap.top and abs(r['x0'] - cap.left) < 3), key=lambda r: r['top'])
    if len(rules) < len(rows) + 1:
        return
    rules = rules[-len(rows) - 1:]
    ys = [r['top'] for r in rules]
    left = rules[0]['x0']
    if cap.top - ys[-1] > 24 or any(abs(r['x0'] - left) > .5 for r in rules):
        return
    count = len(rows[0])
    col = rules[0]['width'] / count
    for j, cell in enumerate(rows[0]):
        header = _Box(left + j * col, ys[0], left + (j + 1) * col, ys[1])
        chars = sorted(_cell_chars(page, header), key=lambda c: c['x0'])
        if floats._key(''.join(c['text'] for c in chars)) != floats._key(floats._text(cell)):
            return
    # Map by coordinates, never by PDF stream order. Missing or extra frames
    # invalidate the whole grid before any OOXML is touched.
    frames = [b for b in _frames(page) if b.bottom > ys[1] and b.top < ys[-1]
              and b.right > left and b.left < rules[0]['x1']]
    if len(frames) != count * (len(rows) - 1):
        return
    ordered = []
    for y0, y1 in zip(ys[1:], ys[2:]):
        line = sorted((b for b in frames if y0 < b.top and b.bottom < y1), key=lambda b: b.left)
        if len(line) != count:
            return
        for j, box in enumerate(line):
            if (box.left < left + j * col or box.right > left + (j + 1) * col
                    or abs(box.top + box.bottom - y0 - y1) > 5 or box.width > col - 2):
                return
        ordered.extend(line)
    cuts = [round(min(width, rules[0]['width']) * 20 * k / count) for k in range(count + 1)]
    widths = [b - a for a, b in zip(cuts, cuts[1:])]
    heights = [b - a for a, b in zip(ys, ys[1:])]
    minima = _image_row_minima(table, rows, heights)
    if not _image_layout_matches(table, rows, widths, minima):
        return
    return _Grid(rows, widths, ordered, heights, ys[0], ys[-1], _resize_plan(_pictures(table), ordered),
                 minima_twips=minima)


def _compact(s):
    # Preserve case, operators and punctuation in source listings.
    return ''.join(unicodedata.normalize('NFKC', s).split())


def _code_grid(table, page, cap, width):
    rows = _rows(table)
    if not rows or table.find('.//' + W + 'drawing') is not None:
        return
    widths = [int(c.get(W + 'w')) for c in table.findall(f'{W}tblGrid/{W}gridCol')]
    if (abs(sum(widths) / 20 - width) > 1 or max(widths) - min(widths) > 1
            or len(page.chars) == 0):
        return
    # A filled panel may have a second, slightly inset background. Take
    # outer frames only and require a single complete rectangular array.
    col = width / len(widths)
    frames = [_Box(r['x0'], r['top'], r['x1'], r['bottom']) for r in page.curves + page.rects
              if .9 * col <= r['width'] <= col + .5 and r['height'] > 14 and r['bottom'] < cap.top
              and cap.left - 2 <= r['x0'] and r['x1'] <= cap.left + width + 2]
    frames = [box for box in frames if not any(other != box and other.contains(box.left, box.top)
              and other.contains(box.right, box.bottom) for other in frames)]
    if len(frames) != len(rows) * len(widths):
        return
    frames.sort(key=lambda b: b.top)
    ordered, heights, steps = [], [], []
    for i, row in enumerate(rows):
        line = sorted(frames[i * len(row):(i + 1) * len(row)], key=lambda b: b.left)
        if ((ordered and line[0].top < ordered[-1].bottom)
                or any(a.right > b.left for a, b in zip(line, line[1:]))):
            return
        heights.append(line[0].height)
        for j, (cell, box) in enumerate(zip(row, line)):
            if (abs(box.top - line[0].top) > 1 or abs(box.bottom - line[0].bottom) > 1 or
                    abs((box.left + box.right) / 2 - cap.left - col * (j + .5)) > col * .06):
                return
            ps = cell.findall(W + 'p')
            if not ps or cell.find(W + 'tcPr') is None or len(ps) + 1 != len(cell):
                return
            title = ''
            if floats._val(ps[-1], 'pPr/pStyle') == 'Caption':
                title = _compact(floats._text(ps.pop()))
            if not ps or any(floats._val(p, 'pPr/pStyle') != 'SourceCode' for p in ps):
                return
            source = _compact(''.join(map(floats._text, ps)))
            chars = _cell_chars(page, box)
            pdf = _compact(''.join(c['text'] for c in chars))
            if len(source) < 16 or pdf not in (source + title, title + source):
                return
            tops = sorted(set(round(c['top'], 2) for c in chars))
            size = median(c['size'] for c in chars)
            local = [b - a for a, b in zip(tops, tops[1:]) if size <= b - a <= 1.45 * size]
            if not local:
                return
            steps.append(median(local))
            ordered.append(box)
    if max(steps) - min(steps) > .25 or cap.top - ordered[-1].bottom > 30:
        return
    pitch = round(20 * median(steps))
    # Only use a measured minimum pitch when compatible with the writer's
    # explicit code face. Keep Word free to expand lines for tall glyphs.
    for p in table.iter(W + 'p'):
        if floats._val(p, 'pPr/pStyle') != 'SourceCode':
            continue
        half = int(floats._val(p, 'pPr/rPr/sz'))
        if not 10 * half <= pitch <= 15 * half:
            return
    return _Grid(rows, widths, ordered, heights, ordered[0].top, ordered[-1].bottom, [], pitch)


def _spacing(p, **values):
    spacing = _ensure(_ensure(p, 'pPr'), 'spacing',
                      'pStyle keepNext keepLines pageBreakBefore framePr widowControl numPr '
                      'suppressLineNumbers pBdr shd tabs suppressAutoHyphens kinsoku wordWrap '
                      'overflowPunct topLinePunct autoSpaceDE autoSpaceDN bidi adjustRightInd snapToGrid')
    for k, v in values.items():
        spacing.set(W + k, str(v))


def _format_grid(table, grid):
    if not grid.pitch:
        pr = _ensure(table, 'tblPr')
        _width(_ensure(pr, 'tblW', 'tblStyle tblpPr tblOverlap bidiVisual tblStyleRowBandSize '
                       'tblStyleColBandSize'), sum(grid.widths))
        before = 'tblW jc tblBorders shd'
        _ensure(pr, 'tblLayout', before).set(W + 'type', 'fixed')
        margins = _ensure(pr, 'tblCellMar', before + ' tblLayout')
        for edge, predecessors in [('top', ''), ('left', 'top'), ('bottom', 'top left'),
                                   ('right', 'top left bottom')]:
            _width(_ensure(margins, edge, predecessors), 0)
        for c, width in zip(table.find(W + 'tblGrid'), grid.widths):
            c.set(W + 'w', str(width))
    for i, cells in enumerate(grid.rows):
        tr = _ensure(cells[0].getparent(), 'trPr')
        _ensure(tr, 'cantSplit', 'cnfStyle divId gridBefore gridAfter wBefore wAfter')
        if grid.minima_twips is not None:
            # A minimum, never a fixed height. Allow edits and tall glyphs
            # to grow the row. The header still has its original text style.
            row_height = _ensure(tr, 'trHeight', 'cnfStyle divId cantSplit')
            row_height.set(W + 'hRule', 'atLeast')
            row_height.set(W + 'val', str(grid.minima_twips[i]))
        for cell, width in zip(cells, grid.widths):
            if not grid.pitch:
                cp = _ensure(cell, 'tcPr')
                _width(_ensure(cp, 'tcW', 'cnfStyle'), width)
                _ensure(cp, 'vAlign', 'cnfStyle tcW tcBorders shd').set(W + 'val', 'center')
            for p in cell.iter(W + 'p'):
                # Include the last row and every cell's end paragraph. The
                # external Caption has keepLines but does not bind to prose.
                floats._keep(p, 'keepNext')
                if grid.pitch:
                    if floats._val(p, 'pPr/pStyle') == 'SourceCode':
                        _spacing(p, before=0, after=0, line=grid.pitch, lineRule='atLeast')
                else:
                    _spacing(p, before=0, after=0, line=20, lineRule=_image_line_rule(p))


def _safe(item, style_map):
    for node in (item.content, item.caption):
        if any(c.find(f'{W}sdtPr/{W}{tag}') is not None for c in node.iterancestors(W + 'sdt')
               for tag in ('lock', 'dataBinding')):
            return False
        if next(node.iter(W + 'sectPr', W + 'br', W + 'cr', W + 'tab', W + 'framePr', W + 'txbxContent',
                          W + 'pict', W + 'object', W + 'altChunk', W + 'tblPrChange', W + 'tblGridChange',
                          W + 'pPrChange', W + 'trPrChange', W + 'tcPrChange', W + 'ins', W + 'del',
                          W + 'lock', W + 'dataBinding', WP + 'anchor'), None) is not None:
            return False
        for p in node.iter(W + 'p'):
            if floats._paragraph_flag(p, style_map, 'pageBreakBefore'):
                return False
            flag = 'keepLines' if p is item.caption else 'keepNext'
            prop = p.find(f'{W}pPr/{W}{flag}')
            if prop is not None and not floats._enabled(prop):
                return False
    if floats._paragraph_flag(item.caption, style_map, 'keepNext'):
        return False
    return (all(floats._enabled(el) for el in item.content.iter(W + 'cantSplit'))
            and all(el.get(W + 'hRule') == 'atLeast' for el in item.content.iter(W + 'trHeight')))


def apply(document, styles, pages):
    """Edit in place. Page numbers and measured heights describe the PDF only."""
    report = dict(status='skipped', candidates=0, matched=0, changed=0, resized=0,
                  image_grids=0, code_grids=0, videos=0, items=[])
    body = document.find(W + 'body')
    items = list(_candidates(list(body))) if body is not None else []
    report['candidates'] = len(items)
    if not items or not pages:
        return report
    style_map = {s.get(W + 'styleId'): s for s in styles.iter(W + 'style')}
    try:
        reference = floats._Reference(pages)
        hits = [_caption(reference, item) for item in items]
    except Exception as error:
        report['reason'] = f'unavailable reference: {type(error).__name__}'
        return report
    # A short and a longer version of the same caption can resolve to the
    # same label but end on different lines. Neither may claim its frame.
    counts = Counter((i, box.top, box.left) for i, box in filter(None, hits))
    for item, hit in zip(items, hits):
        record = dict(kind=item.kind, number=item.number)
        report['items'].append(record)
        if not hit or counts[hit[0], hit[1].top, hit[1].left] != 1:
            record['reason'] = 'missing or ambiguous full caption'
            continue
        idx, cap = hit
        page = pages[idx - 1]
        record['reference_page'] = idx
        grid = None
        try:
            room = _room(item.content)
            if (not room or not _safe(item, style_map) or page.rotation
                    or page.bbox[:2] != (0, 0)):
                record['reason'] = 'unsupported layout or pagination'
                continue
            width, height = room
            if item.kind in ('picture', 'video'):
                match = _inline(item, page, cap, width, styles)
                if not match:
                    record['reason'] = 'no unique inline frame group'
                    continue
                frames, top, bottom, edits = match
            else:
                measure = _code_grid if item.kind == 'code_grid' else _image_grid
                grid = measure(item.content, page, cap, width)
                if not grid:
                    record['reason'] = 'grid geometry or content mismatch'
                    continue
                frames, top, bottom, edits = grid.boxes, grid.top, grid.bottom, grid.edits
        except (ValueError, TypeError, AttributeError, IndexError, KeyError, OverflowError) as error:
            record['reason'] = f'invalid extent or unsupported geometry: {type(error).__name__}'
            continue
        if not 0 < cap.bottom - top <= height:
            record['reason'] = 'group exceeds section height'
            continue
        record.update(panels=len(frames), reference_height_pt=round(bottom - top, 2),
                      caption_gap_pt=round(cap.top - bottom, 2), caption_same_reference_page=True,
                      reference_group_height_pt=round(cap.bottom - top, 2),
                      section_height_pt=height, section_width_pt=width, resized=len(edits))
        report['matched'] += 1
        before = (etree.tostring(item.content), etree.tostring(item.caption))
        for outer, inner, cx, cy in edits:
            for extent in (outer, inner):
                extent.set('cx', str(cx))
                extent.set('cy', str(cy))
        floats._keep(item.caption, 'keepLines')
        if grid:
            _format_grid(item.content, grid)
            record['row_heights_pt'] = [round(h, 2) for h in grid.heights]
            if grid.minima_twips is not None:
                record['row_minima_twips'] = grid.minima_twips
            if grid.pitch:
                record['code_pitch_twips'] = grid.pitch
                # Leave room for an extra wrapped caption line on dense
                # listing pages. Do not cap the height of any text or row.
                if cap.bottom - top > height * .9:
                    _spacing(item.caption, before=0, after=0)
        elif item.kind == 'picture':
            floats._keep(item.content, 'keepNext')
        record['changed'] = before != (etree.tostring(item.content), etree.tostring(item.caption))
        if record['changed']:
            report['status'] = 'applied'
            report['changed'] += 1
            report['resized'] += len(edits)
            if item.kind != 'picture':
                report[item.kind + 's'] += 1
    return report
