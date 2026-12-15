"""Recover flush column edges without changing the section or breaking the flow."""
from collections import defaultdict
from dataclasses import dataclass
import re

from . import native_body as body, native_wrap as wrap
from .native_body import W


@dataclass(frozen=True)
class _Columns:
    width: float
    height: float
    starts: tuple[float, float]
    column: float


def _geometry(section):
    bounds = wrap._bounds(section)
    column = body._column(section)
    height = wrap._number(section.find(W + 'pgSz'), 'h') / 20
    if (not bounds or not height or wrap._columns(section) != 2 or not column or column < 120
            or any(len(section.findall(W + name)) != 1 for name in ('pgSz', 'pgMar', 'cols'))
            or any(section.find(W + name) is not None for name in ('bidi', 'textDirection', 'sectPrChange'))
            or section.find(W + 'pgMar').get(W + 'gutter', '0') != '0'):
        return None
    left, right, width = bounds
    if right - left - 2 * column >= 6:
        return _Columns(width, height, (left, right - column), column)


def opening_columns(block, page):
    """The full-width title ends *before* block. Its next sectPr owns the opening."""
    carrier = block.getprevious()
    if carrier is None or not wrap._carrier(carrier) or getattr(page, 'rotation', 0):
        return None
    first = carrier[0][0]
    story = block.getparent()
    sections = story.findall(f'{W}p/{W}pPr/{W}sectPr') + story.findall(W + 'sectPr')
    if (len(sections) < 2 or sections[0] is not first or wrap._columns(first) != 1
            or sections != list(story.iter(W + 'sectPr'))):
        return None
    second = sections[1]
    if any(body._value(s, W + 'type') != 'continuous' for s in (first, second)):
        return None
    for key in ('pgSz', 'pgMar'):
        a, b = first.find(W + key), second.find(W + key)
        if a is None or b is None or a.attrib != b.attrib:
            return None
    geo = _geometry(second)
    if geo and abs(geo.width - page.width) <= 1 and abs(geo.height - page.height) <= 1:
        return geo


def _plain(pp):
    # Never override a local/inherited alignment, list, frame or writing direction.
    if pp is None:
        return True
    if any(e.tag not in (W + 'pStyle', W + 'spacing', W + 'ind', W + 'rPr') for e in pp):
        return False
    return all(key in (W + 'firstLine', W + 'left', W + 'hanging')
               and re.fullmatch('[0-9]{1,4}', value) and int(value) <= 720
               for ind in pp.findall(W + 'ind') for key, value in ind.items())


def _styles(styles):
    if not _plain(styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr')):
        return set()
    supported = set()
    for name, base in (('Normal', None), ('Bibliography', 'Normal')):
        nodes = styles.findall(f'{W}style[@{W}styleId="{name}"]')
        if (len(nodes) == 1 and nodes[0].get(W + 'type', 'paragraph') == 'paragraph'
                and body._value(nodes[0], W + 'basedOn') == base
                and (not base or base in supported) and _plain(nodes[0].find(W + 'pPr'))):
            supported.add(name)
    return supported


def _prose(node):
    if node.tag == W + 'p' and body._style(node) == 'Normal':
        yield node
    elif (node.tag == W + 'sdt' and body._value(node, f'{W}sdtPr/{W}tag') == 'tex2word:bibliography'
          and node.find(f'{W}sdtPr/{W}lock') is None):
        for p in node.findall(f'{W}sdtContent/{W}p'):
            if body._style(p) == 'Bibliography':
                yield p


def _field_paragraphs(story):
    """Complex fields can own entire paragraphs with no field runs of their own."""
    protected = set()
    depth = 0
    for node in story.iter(W + 'p', W + 'fldChar'):
        if node.tag == W + 'p':
            if depth:
                protected.add(node)
            continue
        protected.update(node.iterancestors(W + 'p'))
        kind = node.get(W + 'fldCharType')
        if kind == 'begin':
            depth += 1
        elif not depth or kind not in ('separate', 'end'):
            return None
        elif kind == 'end':
            depth -= 1
    return None if depth else protected


def _candidates(document, styles):
    story = document.find(W + 'body')
    if story is None or not len(story) or story[-1].tag != W + 'sectPr':
        return {}, {}
    sections = story.findall(f'{W}p/{W}pPr/{W}sectPr') + [story[-1]]
    if sections != list(document.iter(W + 'sectPr')):
        return {}, {}  # Ambiguous ownership (e.g. nested or tracked sections).
    protected = _field_paragraphs(story)
    if protected is None:
        return {}, {}
    supported = _styles(styles)
    paragraphs, groups = {}, {}
    number = len(sections) + 1
    geometry = None
    # A section describes the flow ending at its carrier, never the following one.
    for node in reversed(story):
        section = node if node.tag == W + 'sectPr' else node.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            geometry = _geometry(section)
            number -= 1
            continue
        if not geometry:
            continue
        for p in _prose(node):
            if p in protected:
                continue
            style = body._style(p)
            if (style not in supported or len(p.findall(W + 'pPr')) != 1 or not _plain(p.find(W + 'pPr'))
                    or any(e.tag not in (W + 'pPr', W + 'r', W + 'bookmarkStart', W + 'bookmarkEnd') for e in p)
                    or any(e.tag not in (W + 't', W + 'rPr') for e in p.findall(f'{W}r/*'))
                    or next(p.iter(W + 'rtl', W + 'vanish', W + 'rStyle', W + 'rPrChange'), None) is not None):
                continue  # Includes note calls, links, fields, equations and manual breaks.
            text = body._text(p)
            key = body._key(text)
            if len(key) < 2 * body.ANCHOR or re.search(r'\S{40,}|https?://|www\.', text, re.I):
                continue  # Long unbreakable tokens risk excessive space expansion.
            i = len(paragraphs)
            paragraphs[i] = body._Paragraph(p, key, [], geometry.column)
            groups[i] = (number, style, geometry)
    return paragraphs, groups


def _edges(lines, paragraph, geometry, pages):
    """Only the first of two consecutive lines in the same column must fill it."""
    lines = sorted(lines, key=lambda line: line.begin)
    pairs = list(zip(lines, lines[1:]))
    length = len(paragraph.text)
    covered = sum(min(line.end, length) - max(0, line.begin) for line in lines)
    if covered < .45 * length or any(b.begin < a.end - 3 or b.page < a.page for a, b in pairs):
        return
    for a, b in pairs:
        page = pages[a.page]
        if (not body._same_column(a, b) or abs(a.end - b.begin) > 3
                or abs(a.size - b.size) > .3 or not a.size <= b.y - a.y <= 1.75 * a.size
                or not (abs(page.width - geometry.width) <= 1 and abs(page.height - geometry.height) <= 1)
                or getattr(page, 'rotation', 0)):
            continue
        for side, start in enumerate(geometry.starts):
            if all(start - 1.5 <= x <= start + 3 * a.size for x in (a.x, b.x)):
                # Allow optical punctuation protrusion at a justified TeX edge.
                yield side, abs(a.chars[-1]['x1'] - (start + geometry.column)) <= 1.5


def apply(document, styles, pages):
    """Justify only paragraphs with their own evidence and agreement on both sides."""
    report = dict(status='skipped', layout_verified=False, changed_paragraphs=0, groups=[])
    paragraphs, groups = _candidates(document, styles)
    if not paragraphs:
        return {**report, 'reason': 'no eligible two-column paragraphs'}
    votes = defaultdict(dict)
    try:
        for i, lines in body._match(pages, paragraphs).items():
            group = groups[i]
            edges = list(_edges(lines, paragraphs[i], group[2], pages))
            if edges:
                votes[group][i] = edges
    except Exception as exc:  # pdfplumber resolves reference resources lazily.
        return {**report, 'reason': 'unavailable reference', 'error': type(exc).__name__}

    for (section, style, geo), evidence in votes.items():
        # Count distinct paragraphs, so one long entry cannot determine alignment.
        counts, aligned = [], []
        for side in (0, 1):
            samples = [all(ok for s, ok in edges if s == side) for edges in evidence.values()
                       if any(s == side for s, _ in edges)]
            counts.append(len(samples))
            aligned.append(sum(samples))
        agreed = all(n >= 3 and good >= .8 * n for n, good in zip(counts, aligned))
        targets = [i for i, edges in evidence.items() if agreed and all(ok for _, ok in edges)]
        gap = geo.starts[1] - geo.starts[0] - geo.column
        report['groups'].append(dict(section=section, style=style, column_pt=geo.column, gap_pt=round(gap, 3),
                                     samples=counts, aligned=aligned, changed_paragraphs=len(targets)))
        for i in targets:
            pp = paragraphs[i].node.find(W + 'pPr')
            body._property(pp, 'jc').set(W + 'val', 'both')
        report['changed_paragraphs'] += len(targets)
    if not report['changed_paragraphs']:
        return {**report, 'reason': 'insufficient two-sided edge agreement'}
    return {**report, 'status': 'applied'}
