"""Measure simple numbered URL notes without flattening their fields or markers."""
from collections import Counter, defaultdict
from statistics import median
from math import isfinite

from lxml import etree

from .native_body import W, _column, _rows, _style, _text, _value


def _eligible(note):
    if len(note) != 1 or note[0].tag != W + 'p' or _style(note[0]) != 'FootnoteText':
        return False
    p = note[0]
    # Only the writer's default paragraph with a real note marker. Leave
    # custom indents, sizes, hard breaks, math and other field kinds alone.
    if (len(p.findall(W + 'pPr')) != 1 or len(p.find(W + 'pPr')) != 1 or len(p.findall(f'{W}r/{W}footnoteRef')) != 1
            or any(child.tag not in (W + 'pPr', W + 'r') for child in p)
            or any(child.tag not in {W + t for t in ('t', 'rPr', 'footnoteRef', 'fldChar', 'instrText')}
                   for run in p.findall(W + 'r') for child in run)
            or any(elem.tag not in (W + 'rFonts', W + 'rStyle')
                   for rp in p.iter(W + 'rPr') for elem in rp)
            or any(st.get(W + 'val') not in ('FootnoteReference', 'Hyperlink') for st in p.iter(W + 'rStyle'))
            or any(not (f.text or '').lstrip().startswith('HYPERLINK ') for f in p.iter(W + 'instrText'))):
        return False
    text = _text(p).strip()
    return text.startswith(('https://', 'http://')) and text.isascii() and not any(c.isspace() for c in text)


def _measure(pages, keys, size, left, width, page_width):
    rows = defaultdict(list)
    for index, page in enumerate(pages):
        if abs(page.width - page_width) > 1 or getattr(page, 'rotation', 0):
            continue
        for y, line in _rows(page):
            if y < -page.height * .2 or y > -size or not line[0]['text'].isdecimal():
                continue
            key = ''.join(c['text'] for c in line)
            if (key in keys and all(abs(c['size'] - size) < .15 and isfinite(c['x0']) for c in line)
                    and 0 < line[0]['x0'] - left < 2 * size and line[-1]['x1'] < left + .9 * width):
                rows[key].append((index, y, line[0]['x0'] - left))
    return {keys[k]: hits[0] for k, hits in rows.items() if len(hits) == 1}


def apply(notes, document, styles, pages):
    """Only accept a consistent note grid proven by consecutive original numbers."""
    skipped = {'status': 'skipped', 'reason': 'no consistent numbered URL note grid'}
    sections = list(document.iter(W + 'sectPr'))
    style = styles.find(f'{W}style[@{W}styleId="FootnoteText"]')
    if (len(sections) != 1 or style is None or notes.tag != W + 'footnotes'
            or _value(sections[0], W + 'cols', 'num') not in (None, '1')
            or len(styles.findall(f'{W}style[@{W}styleId="FootnoteText"]')) != 1
            or _value(style, W + 'basedOn') != 'Normal'
            or any(tag.tag != W + 'spacing' for tag in style.findall(f'{W}pPr/*'))
            or any(tag.tag not in (W + 'sz', W + 'szCs') for tag in style.findall(f'{W}rPr/*'))
            or _value(style, f'{W}pPr/{W}spacing', 'lineRule') != 'atLeast'
            or style.find(f'{W}pPr/{W}spacing').get(W + 'after') != '0'
            or styles.find(f'{W}style[@{W}styleId="Normal"]/{W}pPr/{W}ind') is not None):
        return skipped
    section = sections[0]
    try:
        left = int(_value(section, W + 'pgMar', 'left')) / 20
        page_width = int(_value(section, W + 'pgSz', 'w')) / 20
        size = int(_value(style, f'{W}rPr/{W}sz')) / 2
    except (ValueError, TypeError, OverflowError):
        return skipped
    width = _column(section)
    if not width or width <= 0 or not 0 < left < page_width or not 7 <= size <= 11:
        return skipped
    referenced = Counter(elem.get(W + 'id') for elem in document.iter(W + 'footnoteReference'))
    ids = Counter(n.get(W + 'id') for n in notes)
    keys = {n.get(W + 'id') + _text(n).strip(): n for n in notes
            if n.tag == W + 'footnote' and referenced[n.get(W + 'id')] == 1 and ids[n.get(W + 'id')] == 1
            and (n.get(W + 'id') or '').isdecimal() and len(n.get(W + 'id')) <= 6 and _eligible(n)}
    if len(keys) < 3:
        return skipped
    rows = _measure(pages, keys, size, left, width, page_width)
    order = sorted(rows, key=lambda n: int(n.get(W + 'id')))
    gaps = [rows[b][1] - rows[a][1] for a, b in zip(order, order[1:])
            if rows[a][0] == rows[b][0] and int(b.get(W + 'id')) == int(a.get(W + 'id')) + 1]
    indents = [r[2] for r in rows.values()]
    if (len(gaps) < 2 or max(gaps) - min(gaps) > .25 or max(indents) - min(indents) > .75
            or min(gaps) < size * 1.05 or max(gaps) > size * 1.4):
        return skipped
    indent, line = round(median(indents) * 20), round(median(gaps) * 20)
    for note in order:
        pp = note.find(f'{W}p/{W}pPr')
        etree.SubElement(pp, W + 'spacing', {W + 'before': '0', W + 'after': '0',
                                              W + 'line': str(line), W + 'lineRule': 'exact'})
        etree.SubElement(pp, W + 'ind', {W + 'firstLine': str(indent)})
    return {'status': 'applied', 'notes': len(order), 'pairs': len(gaps),
            'first_line_twips': indent, 'line_twips': line}
