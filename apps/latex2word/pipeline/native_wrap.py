"""Place existing spanning sections and self-contained native wrap objects.

Run after native_floats and native_exhibits. No new section, anchor, table or frame is needed.
In particular, keepNext does not make an external caption part of a floating
Word table. In that case report the reference geometry but leave it inline.
"""
from collections import Counter
from dataclasses import replace
import re

from lxml import etree

from . import native_floats as floats
from .native_exhibits import _frames, _pictures

W, M, WP = floats.W, floats.M, floats.WP


def _number(node, name):
    value = node.get(W + name, '') if node is not None else ''
    return int(value) if re.fullmatch('[0-9]{1,7}', value) else 0


def _bounds(section):
    size, margins = section.find(W + 'pgSz'), section.find(W + 'pgMar')
    width = _number(size, 'w') / 20
    left, right = _number(margins, 'left') / 20, width - _number(margins, 'right') / 20
    if 0 < left < right < width:
        return left, right, width


def _columns(section):
    cols = section.find(W + 'cols')
    if cols is None:
        return 1
    if not len(cols) and cols.get(W + 'equalWidth', '1') in ('1', 'true', 'on'):
        return _number(cols, 'num')


def _carrier(p):
    # The backend's unformatted, empty continuous-section carrier only.
    return (p.tag == W + 'p' and not p.attrib and len(p) == 1 and p[0].tag == W + 'pPr'
            and not p[0].attrib and len(p[0]) == 1 and p[0][0].tag == W + 'sectPr')


def _compatible(sections):
    """Only column count and the placement of section-local notes may differ."""
    if [_columns(s) for s in sections] != [2, 1, 2]:
        return False
    layouts = []
    for section in sections:
        if floats._val(section, 'type') != 'continuous' or section.attrib:
            return False
        layout = []
        for prop in section:
            if prop.tag == W + 'footnotePr' and len(prop) == 1 and floats._val(prop, 'pos') == 'beneathText':
                continue
            if prop.tag not in (W + 'type', W + 'pgSz', W + 'pgMar', W + 'cols') or len(prop):
                return False
            if prop.tag != W + 'cols':
                layout.append((prop.tag, dict(prop.attrib)))
        layouts.append(layout)
    return (layouts[0] == layouts[1] == layouts[2] and
            sections[0].find(W + 'cols').attrib == sections[2].find(W + 'cols').attrib)


def _column(rows, middle, right):
    return floats._key(''.join(word['text'] for row in rows for word in row.words
                              if (word['x0'] >= middle) == right))


def _unique(stream, key):
    start = stream.find(key)
    return start if start >= 0 and stream.find(key, start + 1) < 0 else -1


def _slot(children, start, end, limit, styles, blocked, ref, label):
    """Find a whole-paragraph boundary bracketing a top-of-page float.

    Read the right column before the page turn and the left column after it.
    A page-spanning paragraph stays whole. Never detach an equation from its
    introductory text, or insert a float inside a heading's keep chain.
    """
    page = label.position.page
    before = _column(ref.rows[page - 1], ref.widths[page - 1] / 2, True)
    after = _column([r for r in ref.rows[page] if r.y > label.position.y], ref.widths[page] / 2, False)
    prev = children[start - 1]
    key = floats._key(floats._text(prev))
    if (start - 1 in blocked or prev.tag != W + 'p' or len(key) < 18
            or floats._paragraph_flag(prev, styles, 'keepNext')):
        return
    # A paragraph can share its closing sentence with a neighbouring float
    # reference. Check both ends in order instead of matching the tail alone.
    first = _unique(before, key[:24])
    last = _unique(before[first:], key[-24:]) if first >= 0 else -1
    if last < 0 or abs(last + len(key[-24:]) - len(key)) > max(12, len(key) * .1):
        return
    cursor = first + last + len(key[-24:])
    heading = None
    for index in range(end + 1, min(limit, end + 17)):
        p = children[index]
        style = floats._val(p, 'pPr/pStyle')
        is_heading = bool(re.fullmatch('Heading[1-9]', style))
        if (index in blocked or p.tag != W + 'p' or not (is_heading or style in ('', 'Normal', 'BodyText'))
                or next(p.iter(W + 'br', W + 'cr', W + 'footnoteReference', W + 'endnoteReference',
                               W + 'sdt', W + 'hyperlink', W + 'lastRenderedPageBreak'), None) is not None
                or (not is_heading and p.find(f'{W}pPr/{W}numPr') is not None)
                or any(not re.fullmatch(r'\s*REF\s+[\w.-]+(?:\s+\\[hrn])*\s*', c.text or '', re.I)
                       for c in p.iter(W + 'instrText'))):
            return
        key = floats._key(floats._text(p))
        if not key:
            return
        if is_heading:
            heading = index
        if is_heading or len(key) < 32:
            # Short headings and equation fragments may confirm the order but
            # are never strong enough to determine a page transition.
            where = before.find(key, cursor)
            if where < 0 or where - cursor > 24:
                return
            cursor = where + len(key)
            continue
        left, right = key[:24], key[-24:]
        head, tail = _unique(before, left), _unique(before, right)
        new_head, new_tail = _unique(after, left), _unique(after, right)
        if new_tail >= 0 and right not in before:
            if head >= cursor and head - cursor <= 24 and left not in after:
                following = children[index + 1]
                if (following.find(M + 'oMathPara') is not None or
                        (following.find(M + 'oMath') is not None and
                         following.find(f'{W}pPr/{W}tabs') is not None)):
                    # Keep a short display subsection together at a page turn.
                    slot = heading if heading is not None else index
                else:
                    slot = index + 1
            elif 0 <= new_head <= new_tail and left not in before:
                slot = index
            else:
                return
            if (end + 1 < slot < limit and slot not in blocked and children[slot].tag == W + 'p'
                    and not floats._paragraph_flag(children[slot - 1], styles, 'keepNext')):
                return slot
            return
        if (head < cursor or head - cursor > 24 or tail < head or left in after
                or abs(tail + 24 - head - len(key)) > max(12, len(key) * .1)):
            return
        cursor = tail + len(right)


def _top(item, label, page, bounds, ref):
    left, right, width = bounds
    if abs(page.width - width) > 2 or label.position.page < 2:
        return False
    y = label.position.y
    if item.kind == 'Figure':
        return (floats._owner(item.nodes[0]) == floats.FIGURE + ':1:spanning' and
                sum(box.top < page.height * .18 and 0 <= y - box.bottom <= 32
                    and abs(box.left - left) <= 8 and abs(box.right - right) <= 8
                    for box in _frames(page)) == 1)
    # A narrow table can be centered across both columns. Its label and
    # rules must actually cross the gutter, not sit in a single column.
    mid = (left + right) / 2
    return (y <= page.height * .18 and label.x < mid
            and ref.table_side(item.content, label, False) == 'above'
            and any(y < e['top'] < y + 48 and e['x0'] < mid < e['x1']
                    and abs(e['x0'] + e['x1'] - 2 * mid) < 6 for e in page.horizontal_edges))


def _oversized_predecessor(items, labels, start, page, pages):
    """A multi-object span can split on rebalancing. Only reconsider it if
    a preceding column picture still displaces at least a full line of text.
    Re-evaluate the live extent because the picture pass may have fixed it.
    """
    previous = [f for f in items if f.end <= start]
    if not previous:
        return False
    item = previous[-1]
    label = labels.get(item)
    if (item.kind != 'Figure' or not label or label.position.page != page - 1
            or item.content.tag != W + 'p'):
        return False
    frames = [box for box in _frames(pages[page - 2]) if 0 <= label.position.y - box.bottom <= 32]
    pictures = list(_pictures(item.content))
    return (len(frames) == len(pictures) == 1 and frames[0].width < .5 * pages[page - 2].width
            and pictures[0][3] > frames[0].height + 12)


def _wide_pair(group, labels, page, bounds):
    """A top figure and a ruled table occupying the same full measure.

    The caller has already matched the figure frame, both captions and the
    cells below the second caption. Only move the group as a continuous
    section, and only if _slot also locates the surrounding text transition.
    """
    if [f.kind for f in group] != ['Figure', 'Table']:
        return False
    figure, table = group
    left, right, _ = bounds
    caption = labels[table]
    gap = caption.position.y - labels[figure].position.y
    cols = [_number(c, 'w') for c in table.content.findall(f'{W}tblGrid/{W}gridCol')]
    if (not 0 < gap <= 80 or len(cols) < 2 or not all(cols)
            or abs(sum(cols) / 20 - (right - left)) > 4
            or len(table.content.findall(W + 'tr')) < 2):
        return False
    # A double line at the head of a table is not a lower edge.
    rules = [e['top'] - caption.position.y for e in page.horizontal_edges
             if abs(e['x0'] - left) <= 4 and abs(e['x1'] - right) <= 4
             and caption.position.y < e['top'] < page.height / 2]
    return bool(rules) and min(rules) <= 48 and max(rules) - min(rules) >= 20


def _spans(children, sections, items, labels, pages, ref, styles, blocked, report):
    by_start = {f.start: f for f in items}
    for (a, first), (b, center), (limit, last) in zip(sections, sections[1:], sections[2:]):
        if not (_carrier(children[a]) and _carrier(children[b]) and a > 0
                and _compatible((first, center, last)) and _bounds(center)):
            continue
        group = []
        index = a + 1
        while index < b and index in by_start:
            item = by_start[index]
            group.append(item)
            index = item.end
        if not group or index != b:
            continue
        info = dict(kind='spanning', start=a, end=b, status='skipped')
        report['items'].append(info)
        if any(i in blocked for i in range(a + 1, b)) or any(f not in labels for f in group):
            info['reason'] = 'protected or ambiguous span'
            continue
        label = labels[group[0]]
        page = label.position.page
        info['reference_page'] = page
        if (any(labels[f].position.page != page for f in group)
                or any(labels[x].position.y >= labels[y].position.y for x, y in zip(group, group[1:]))
                or not _top(group[0], label, pages[page - 1], _bounds(center), ref)):
            info['reason'] = 'no matching top span'
            continue
        if any((f.kind == 'Table' and (f.nodes[0] is not f.caption or
                ref.table_side(f.content, labels[f], False) != 'above')) or
               not floats._paragraph_flag(f.caption if f.kind == 'Table' else f.content, styles, 'keepNext')
               for f in group):
            info['reason'] = 'unprotected caption'
            continue
        if (len(group) > 1 and not _oversized_predecessor(items, labels, a, page, pages)
                and not _wide_pair(group, labels, pages[page - 1], _bounds(center))):
            info['reason'] = 'no oversized preceding graphic'
            continue
        slot = _slot(children, a, b, limit, styles, blocked, ref, label)
        if slot is None:
            info['reason'] = 'no safe column transition'
            continue
        info.update(status='applied', before_index=slot)
        yield a, b, slot


def _contained(children):
    """Recognize an existing one-cell carrier. Never manufacture one."""
    for index, table in enumerate(children):
        if table.tag != W + 'tbl' or len(table.findall(W + 'tr')) != 1:
            continue
        row = table.find(W + 'tr')
        cells = row.findall(W + 'tc')
        if len(cells) != 1 or not floats._enabled(row.find(f'{W}trPr/{W}cantSplit')):
            continue
        content = [n for n in cells[0] if n.tag != W + 'tcPr']
        if len(content) == 2:
            for item in floats._floats(content):
                if len(item.nodes) == 2 and item.nodes[-1] is item.caption:
                    yield replace(item, start=index, nodes=(table,))


def _line_words(rows, index, left, x):
    """Put lowered type back into gaps in the left line, never across the gutter."""
    words = rows[index].words
    if index + 1 == len(rows) or rows[index + 1].words[0]['x0'] <= left + 18:
        return words
    # Tops alone can put a subscript on the next extraction row, sometimes
    # alongside unrelated table cells. Require a smaller, overlapping word
    # that fits between two existing words of this line.
    result = list(words)
    for fragment in rows[index + 1].words:
        if fragment['x1'] > x - 4:
            break
        for a, b in zip(words, words[1:]):
            if (b['x0'] < x - 4 and a['x1'] - 1 <= fragment['x0'] and fragment['x1'] <= b['x0'] + 1
                    and a['top'] < fragment['top'] < min(a['bottom'], b['bottom'])
                    and fragment['bottom'] - fragment['top'] < a['bottom'] - a['top']):
                result.append(fragment)
                break
    return sorted(result, key=lambda w: w['x0'])


def _wrap_box(item, page, label, bounds, ref):
    """Require right-edge rules or a picture, with real prose beside it."""
    left, right, width = bounds
    x, y = label.x, label.position.y
    if abs(page.width - width) > 2 or not .18 < (right - x) / (right - left) < .48:
        return
    if item.kind == 'Table':
        rules = [e for e in page.horizontal_edges if abs(e['x0'] - x) <= 3
                 and abs(e['x1'] - right) <= 3 and y - .32 * page.height < e['top'] < y]
        if len(rules) < 2 or ref.table_side(item.content, label, False) != 'below':
            return
        top, bottom = min(e['top'] for e in rules), max(e['top'] for e in rules)
        x = min(e['x0'] for e in rules)
    else:
        boxes = [box for box in _frames(page) if abs(box.left - x) <= 3
                 and abs(box.right - right) <= 3 and 0 <= y - box.bottom <= 24]
        if len(boxes) != 1:
            return
        top, bottom, x = boxes[0].top, boxes[0].bottom, boxes[0].left
    if y - bottom > 24 or bottom - top < 18:
        return
    rows = ref.rows[label.position.page]
    prose, ends = [], []
    for index, row in enumerate(rows):
        if top - 4 <= row.y <= y + 2:
            words = [w for w in _line_words(rows, index, left, x) if left - 3 <= w['x0'] < x - 4]
            if words and words[-1]['x1'] > x - 4:
                return
            if words and words[0]['x0'] <= left + 18:
                prose.append(floats._key(''.join(w['text'] for w in words)))
                ends.append(words[-1]['x1'])
    # Text resuming across the same gutter distinguishes a wrap from two
    # persistent columns, including a one-section DOCX with the wrong layout.
    resumed = False
    for index, row in enumerate(rows):
        if not y < row.y <= y + 120 or row.words[0]['x0'] > left + 18:
            continue
        end = row.words[0]['x1']
        for word in _line_words(rows, index, left, x)[1:]:
            if word['x0'] - end > 7:
                break
            end = max(end, word['x1'])
        if end > x + 12:
            resumed = True
            break
    if not resumed or len(ends) < 3 or sum(4 <= x - end <= 24 for end in ends) < 2:
        return
    return right - x, bottom - top, x - max(ends), prose


def _safe_wrap(table, item, width, height, following, text, styles):
    pr = table.find(W + 'tblPr')
    if (pr is None or any(n.tag not in (W + 'tblW', W + 'tblLayout', W + 'tblBorders',
                                         W + 'tblCellMar') for n in pr)):
        return False
    size, layout = pr.find(W + 'tblW'), pr.find(W + 'tblLayout')
    grid = table.findall(f'{W}tblGrid/{W}gridCol')
    if (size is None or size.get(W + 'type') != 'dxa' or layout is None or layout.get(W + 'type') != 'fixed'
            or abs(_number(size, 'w') - 20 * width) > 20 or len(grid) != 1
            or _number(grid[0], 'w') != _number(size, 'w')):
        return False
    cell = table.find(f'{W}tr/{W}tc/{W}tcPr/{W}tcW')
    margins = pr.find(W + 'tblCellMar')
    if (cell is None or cell.get(W + 'type') != 'dxa' or _number(cell, 'w') != _number(size, 'w')
            or margins is None or any(margins.find(W + side) is None
                                     or margins.find(W + side).get(W + 'w') != '0'
                                     for side in ('left', 'right'))):
        return False
    if item.kind == 'Figure':
        pictures = list(_pictures(item.content))
        if (len(pictures) != 1 or abs(pictures[0][2] - width) > 1
                or abs(pictures[0][3] - height) > 1):
            return False
    else:
        inner = item.content.find(f'{W}tblPr/{W}tblW')
        layout = item.content.find(f'{W}tblPr/{W}tblLayout')
        cols = item.content.findall(f'{W}tblGrid/{W}gridCol')
        if (inner is None or inner.get(W + 'type') != 'dxa' or layout is None
                or layout.get(W + 'type') != 'fixed' or not cols or not all(_number(c, 'w') for c in cols)
                or sum(_number(c, 'w') for c in cols) != _number(inner, 'w')
                or _number(inner, 'w') != _number(size, 'w')
                or len(item.content.findall(W + 'tr')) > height / 5
                or next(item.content.iterdescendants(W + 'drawing', W + 'tbl'), None) is not None):
            return False
    key = floats._key(floats._text(following))
    return (following.tag == W + 'p' and floats._val(following, 'pPr/pStyle') in ('Normal', 'BodyText', '')
            and not any(floats._paragraph_flag(following, styles, flag) for flag in ('keepNext', 'keepLines'))
            and len(key) >= 80 and len(text) >= 32 and key.startswith(text)
            and next(following.iter(W + 'numPr', W + 'br', W + 'tab', M + 'oMathPara'), None) is None
            and next(table.iter(W + 'trHeight', W + 'br', W + 'footnoteReference', W + 'endnoteReference',
                                W + 'tcMar', W + 'textDirection', W + 'tblpPr', W + 'tblOverlap'), None) is None)


def _wraps(children, section, items, labels, pages, ref, styles, blocked, report):
    bounds = _bounds(section)
    if (not bounds or _columns(section) != 1 or section.find(W + 'bidi') is not None
            or section.find(W + 'textDirection') is not None
            or _number(section.find(W + 'pgMar'), 'gutter')):
        return
    obstructed = any(next(node.iter(W + 'framePr', W + 'tblpPr', WP + 'anchor', W + 'pict'), None)
                     is not None for node in children)
    occupied = set()
    for item in items:
        if item not in labels:
            continue
        label = labels[item]
        page = label.position.page
        box = _wrap_box(item, pages[page - 1], label, bounds, ref)
        if not box:
            continue
        width, height, gap, lines = box
        info = dict(kind=item.kind, index=item.start, reference_page=page, number=item.number,
                    reference_number=label.number, side='right', width_pt=round(width, 2),
                    gap_pt=round(gap, 2), status='skipped')
        report['items'].append(info)
        table = children[item.start]
        if len(item.nodes) != 1 or table.tag != W + 'tbl':
            info['reason'] = 'caption outside table'
        elif (item.end >= len(children) or item.start in blocked or item.end in blocked or page in occupied
              or label.position.y > .75 * ref.heights[page] or obstructed
              or not _safe_wrap(table, item, width, height, children[item.end], ''.join(lines), styles)):
            info['reason'] = 'unsafe wrap geometry or anchor'
        else:
            info['status'] = 'applied'
            occupied.add(page)
            yield table.find(W + 'tblPr'), round(gap * 20)


def apply(document, styles, pages):
    """Plan against the caller's PDF first, then mutate only verified objects."""
    report = dict(status='skipped', layout_verified=False, moved_spans=0, wrapped=0, items=[])
    body = document.find(W + 'body')
    if body is None:
        return {**report, 'reason': 'no body'}
    children = list(body)
    sections = []
    for i, node in enumerate(children):
        section = node if node.tag == W + 'sectPr' else node.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            sections.append((i, section))
    if (not sections or sections[-1][0] != len(children) - 1 or children[-1].tag != W + 'sectPr'
            or len(sections) != len(list(body.iter(W + 'sectPr')))):
        return {**report, 'reason': 'unsupported sections'}
    items = list(floats._floats(children))
    if len(sections) == 1:
        items.extend(_contained(children))
    if not items:
        return {**report, 'reason': 'no captioned objects'}
    style_map = {s.get(W + 'styleId'): s for s in styles.findall(W + 'style')}
    blocked, _ = floats._barriers(children, style_map, items, {})
    try:
        ref = floats._Reference(pages)
        matches = {item: ref.caption(item.kind, item.key) for item in items}
        counts = Counter((l.position, l.x) for l in matches.values() if l)
        labels = {f: l for f, l in matches.items() if l and counts[l.position, l.x] == 1}
        moves = list(_spans(children, sections, items, labels, pages, ref, style_map, blocked, report))
        wraps = list(_wraps(children, sections[0][1], items, labels, pages, ref, style_map, blocked,
                            report)) if len(sections) == 1 else []
    except Exception as error:  # A late PDF parse failure may hide a duplicate caption.
        return dict(status='skipped', layout_verified=False, reason='reference unavailable',
                    error=type(error).__name__, moved_spans=0, wrapped=0, items=[])
    for start, end, slot in moves:
        for node in children[start:end + 1]:
            children[slot].addprevious(node)
    for pr, gap in wraps:
        position = dict(horzAnchor='margin', vertAnchor='text', tblpXSpec='right', tblpY='0',
                        leftFromText=str(gap), rightFromText='0', topFromText='0', bottomFromText='0')
        pr.insert(0, etree.Element(W + 'tblpPr', {W + k: v for k, v in position.items()}))
        pr.insert(1, etree.Element(W + 'tblOverlap', {W + 'val': 'never'}))
    if moves or wraps:
        report.update(status='applied', moved_spans=len(moves), wrapped=len(wraps))
    return report
