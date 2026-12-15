"""Wrap a narrow native object and its own bottom caption in one floating cell.

Keep the original body order, including a neighbouring heading. Reference pages
identify the text that should flow alongside the object, never a page anchor.
"""
from collections import Counter
import re

from lxml import etree

from . import native_floats as floats, native_tables as tables, native_wrap as wrap
from .native_exhibits import _pictures

W, WP, M = floats.W, floats.WP, floats.M
MARKER = 'tex2word:sidecar'


def _candidate(item):
    if item.kind == 'Table':
        return item.nodes == (item.content, item.caption)
    return (len(item.nodes) == 1 and floats._plain_control(item.nodes[0], floats.FIGURE, 2)
            and floats._picture(item.content) and item.content.getnext() is item.caption)


def _dxa(node):
    if node is not None and node.get(W + 'type') == 'dxa':
        return wrap._number(node, 'w')
    return 0


def _table_width(table):
    """Require agreement between the fixed width, the grid and every cell."""
    pr = table.find(W + 'tblPr')
    if (pr is None or len({c.tag for c in pr}) != len(pr)
            or any(c.tag not in (W + 'tblW', W + 'jc', W + 'tblBorders', W + 'tblLayout',
                                 W + 'tblCellMar') for c in pr)):
        return
    layout = pr.find(W + 'tblLayout')
    width = _dxa(pr.find(W + 'tblW'))
    grid = [wrap._number(c, 'w') for c in table.findall(f'{W}tblGrid/{W}gridCol')]
    if (layout is None or layout.get(W + 'type') != 'fixed' or len(grid) < 2 or not all(grid)
            or sum(grid) != width or next(table.iterdescendants(W + 'tbl', W + 'drawing', W + 'sdt',
                W + 'trHeight', W + 'tcMar', W + 'tblPrEx', W + 'vMerge', W + 'hMerge', W + 'gridSpan',
                W + 'gridBefore', W + 'gridAfter', W + 'tblCellSpacing'), None) is not None):
        return
    for row in table.findall(W + 'tr'):
        cells = row.findall(W + 'tc')
        if ([_dxa(c.find(f'{W}tcPr/{W}tcW')) for c in cells] != grid
                or any(len(c.findall(W + 'p')) != 1 for c in cells)):
            return
    return width


def _same_rows(table, label, page, height):
    """Reuse native_tables' cell and glyph checks on the already fixed grid."""
    rows = [[tables._Cell(tc, i, i + 1, tables._key(floats._text(tc)), False)
             for i, tc in enumerate(tr.findall(W + 'tc'))] for tr in table.findall(W + 'tr')]
    if len(rows) < 2:
        return False
    hits = 0
    for left, right, rules, lines in tables._regions(page, {len(rows)}):
        if (abs(left - label.x) <= 3 and 0 <= label.position.y - rules[-1].y <= 24
                and abs(rules[-1].y - rules[0].y - height) <= 1
                and tables._measure(rows, page, left, right, rules, lines)):
            hits += 1
    return hits == 1


def _width(item, width, height):
    if item.kind == 'Table':
        twips = _table_width(item.content)
    else:
        try:
            [(_, _, cx, cy)] = _pictures(item.content)
        except (ValueError, TypeError, OverflowError):
            return
        if abs(cy - height) > 1:
            return
        twips = round(cx * 20)
    if twips and abs(twips - width * 20) <= 20:
        return max(twips, round(width * 20))


def _heading(p):
    return p.tag == W + 'p' and bool(re.fullmatch('Heading[1-9]', floats._val(p, 'pPr/pStyle')))


def _continuation(rows, caption_y, left, x):
    """Read left text alongside the caption up to the first full-width row."""
    parts = []
    for row in rows:
        # _wrap_box includes the first caption row, with a 2 pt allowance.
        if not caption_y + 2 < row.y <= caption_y + 120 or not left - 3 <= row.words[0]['x0'] <= left + 18:
            continue
        end = row.words[0]['x0']
        words = []
        for word in row.words:
            if word['x0'] - end > 7:
                break
            words.append(word['text'])
            end = max(end, word['x1'])
        key = floats._key(''.join(words))
        if end > x + 12:
            if len(key) >= 24:
                return ''.join(parts) + key[:32]
            return
        parts.append(key)


def _anchors(children, item, styles, blocked, label, ref, bounds, box, info):
    """Match the immediately adjacent left text, allowing one short heading.

    A heading can be on its own PDF line or run into the adjacent paragraph.
    Do not skip any other block to find a better match further down the page.
    """
    first, after = item.start - 1, item.end
    if first < 0 or after >= len(children):
        return
    prev = children[first]
    intervening = _heading(children[after])
    anchor = after + intervening
    if (anchor >= len(children) or prev.tag != W + 'p' or children[anchor].tag != W + 'p'
            or any(i in blocked for i in range(first, anchor + 1))):
        return
    p = children[anchor]
    if (floats._val(p, 'pPr/pStyle') not in ('', 'Normal', 'BodyText')
            or any(floats._paragraph_flag(p, styles, flag) for flag in ('keepNext', 'keepLines'))
            or p.find(f'{W}pPr/{W}numPr') is not None
            or floats._paragraph_flag(item.caption, styles, 'keepNext')):
        return
    for node in children[first:anchor + 1]:
        if next(node.iter(W + 'br', W + 'cr', W + 'tab', W + 'lastRenderedPageBreak', W + 'textDirection',
                          W + 'footnoteReference', W + 'endnoteReference', M + 'oMathPara'), None) is not None:
            return
    width, height, _, prose = box
    # The caption begins within 24 pt of the bottom rule or image. Recover
    # the first line used by _wrap_box and the preceding full line(s).
    rows = ref.rows[label.position.page]
    y = label.position.y - height
    left, right, _ = bounds
    starts = []
    for index, row in enumerate(rows):
        if y - 28 <= row.y <= y + 10 and left - 3 <= row.words[0]['x0'] <= left + 18:
            key = floats._key(''.join(w['text'] for w in row.words if w['x0'] < right - width - 4))
            if key and prose.startswith(key):
                starts.append(index)
    if len(starts) != 1:
        return
    start = starts[0]
    header = children[after] if intervening else prev
    if _heading(header):
        name = floats._key(floats._text(header))
        if not name or not floats._paragraph_flag(header, styles, 'keepNext'):
            return
        if prose.startswith(name):
            prose = prose[len(name):]
        elif start and rows[start - 1].key.endswith(name) and rows[start].y - rows[start - 1].y <= 42:
            start -= 1
        else:
            return
    if header is not prev or not _heading(prev):
        tail = floats._key(floats._text(prev))[-20:]
        if (floats._val(prev, 'pPr/pStyle') not in ('', 'Normal', 'BodyText', 'Caption')
                or floats._paragraph_flag(prev, styles, 'keepNext') or len(tail) < 16 or not start
                or rows[start].y - rows[start - 1].y > 48
                or not ''.join(r.key for r in rows[max(0, start - 2):start]).endswith(tail)):
            return
    # A short paragraph can leave the next kept heading and footnoted text
    # beside the table. WPS may then defer that entire group to the next page.
    # Require one unbroken paragraph from the top through the first line that
    # crosses the gutter below the caption, even if the initial words match.
    key = floats._key(floats._text(p))
    info.update(anchor_index=anchor, paragraph_chars=len(key), beside_chars=len(prose))
    resumed = _continuation(rows, label.position.y, left, right - width)
    if len(prose) < 80 or not resumed or not key.startswith(prose + resumed):
        info['reason'] = 'wrap not contained in one paragraph'
        return
    return anchor


def _carrier(width, gap):
    table = etree.Element(W + 'tbl')
    pr = etree.SubElement(table, W + 'tblPr')
    position = dict(horzAnchor='margin', vertAnchor='text', tblpXSpec='right', tblpY='0',
                    leftFromText=str(gap), rightFromText='0', topFromText='0', bottomFromText='0')
    etree.SubElement(pr, W + 'tblpPr', {W + k: v for k, v in position.items()})
    etree.SubElement(pr, W + 'tblOverlap', {W + 'val': 'never'})
    size = {W + 'type': 'dxa', W + 'w': str(width)}
    etree.SubElement(pr, W + 'tblW', size)
    borders = etree.SubElement(pr, W + 'tblBorders')
    for side in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'):
        etree.SubElement(borders, W + side, {W + 'val': 'nil'})
    etree.SubElement(pr, W + 'tblLayout', {W + 'type': 'fixed'})
    margins = etree.SubElement(pr, W + 'tblCellMar')
    for side in ('top', 'left', 'bottom', 'right'):
        etree.SubElement(margins, W + side, {W + 'type': 'dxa', W + 'w': '0'})
    etree.SubElement(pr, W + 'tblCaption', {W + 'val': MARKER})
    etree.SubElement(etree.SubElement(table, W + 'tblGrid'), W + 'gridCol', {W + 'w': str(width)})
    row = etree.SubElement(table, W + 'tr')
    etree.SubElement(etree.SubElement(row, W + 'trPr'), W + 'cantSplit')
    cell = etree.SubElement(row, W + 'tc')
    etree.SubElement(etree.SubElement(cell, W + 'tcPr'), W + 'tcW', size)
    return table, cell


def apply(document, styles, pages):
    """Plan all edits first. A failed or ambiguous reference must not leak edits."""
    report = dict(status='skipped', added_tables=0, layout_verified=False, items=[])
    body = document.find(W + 'body')
    if body is None or not len(body) or body[-1].tag != W + 'sectPr' or len(list(body.iter(W + 'sectPr'))) != 1:
        return {**report, 'reason': 'unsupported sections'}
    section = body[-1]
    bounds = wrap._bounds(section)
    if (not bounds or wrap._columns(section) != 1 or section.find(W + 'pgMar').get(W + 'gutter', '0') != '0'
            or next(section.iter(W + 'bidi', W + 'rtlGutter', W + 'textDirection'), None) is not None):
        return {**report, 'reason': 'unsupported page geometry'}
    if (next(body.iter(W + 'tblpPr', W + 'framePr', WP + 'anchor', W + 'pict'), None) is not None
            or any(c.get(W + 'val') == MARKER for c in body.iter(W + 'tblCaption'))):
        return {**report, 'reason': 'existing floating object'}
    children = list(body)
    items = list(floats._floats(children))
    if not any(map(_candidate, items)):
        return {**report, 'reason': 'no independent bottom captions'}
    style_map = {s.get(W + 'styleId'): s for s in styles.findall(W + 'style')}
    blocked, _ = floats._barriers(children, style_map, items, {})
    plans = []
    try:
        ref = floats._Reference(pages)
        labels = {item: ref.caption(item.kind, item.key) for item in items}
        counts = Counter((label.position, label.x) for label in labels.values() if label)
        for item, label in labels.items():
            if not label or not _candidate(item):
                continue
            page = label.position.page
            box = wrap._wrap_box(item, pages[page - 1], label, bounds, ref)
            if not box:
                continue
            width, height, gap, _ = box
            info = dict(kind=item.kind, index=item.start, reference_page=page, number=item.number,
                        reference_number=label.number, side='right', width_pt=round(width, 2),
                        gap_pt=round(gap, 2), status='skipped')
            report['items'].append(info)
            twips = _width(item, width, height)
            if counts[label.position, label.x] != 1:
                info['reason'] = 'ambiguous caption'
            elif (not twips or not 4 <= gap <= 24 or label.position.y > .75 * ref.heights[page]
                  or abs(ref.heights[page] * 20 - wrap._number(section.find(W + 'pgSz'), 'h')) > 40):
                info['reason'] = 'unsupported object or page geometry'
            elif item.kind == 'Table' and not _same_rows(item.content, label, pages[page - 1], height):
                info['reason'] = 'unmatched table data'
            elif _anchors(children, item, style_map, blocked, label, ref, bounds, box, info) is None:
                info.setdefault('reason', 'unsafe or unmatched neighbours')
            else:
                plans.append((item, info, twips, round(gap * 20)))
    except Exception as error:
        return {**report, 'reason': 'reference unavailable', 'error': type(error).__name__, 'items': []}
    per_page = Counter(i['reference_page'] for i in report['items'])
    for item, info, width, gap in plans:
        if per_page[info['reference_page']] != 1:
            info['reason'] = 'multiple side objects on page'
            continue
        table, cell = _carrier(width, gap)
        item.nodes[0].addprevious(table)
        cell.extend(item.nodes)
        info['status'] = report['status'] = 'applied'
        report['added_tables'] += 1
    return report
