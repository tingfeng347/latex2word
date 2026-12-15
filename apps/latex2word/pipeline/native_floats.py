"""Place native, captioned floats using evidence from the same paper's PDF.

Move whole floats. Only the writer's synthetic queue break and the carrier of
a trailing clearpage can change at a float boundary. The diagnostic page numbers
are physical pages of the reference, not predictions of Word pagination.
"""
from bisect import bisect_right
from collections import Counter
from dataclasses import dataclass
from difflib import SequenceMatcher
import re
import unicodedata

from lxml import etree

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
WP = '{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}'
FIGURE = 'tex2word:figure'
TOP_TABLE = 'tex2word:table:1:top:1'
FLOAT_PAGE = 'tex2word:page-break:floatpage'
CLEAR_AFTER = 'tex2word:page-break-after:clearpage'
BIB = 'tex2word:bibliography'
LABEL = re.compile(r'^\s*(figure|fig\.?|table|图|表)\s*(\d+|[IVXLCDM]+)\s*[:.：．]\s*', re.I)


def _key(value):
    return ''.join(c for c in unicodedata.normalize('NFKC', value).casefold() if c.isalnum())


def _text(node):
    return ''.join(t.text or '' for t in node.iter(W + 't', M + 't'))


def _val(node, path):
    prop = node.find('/'.join(W + part for part in path.split('/')))
    return prop.get(W + 'val', '') if prop is not None else ''


def _owner(node):
    return _val(node, 'sdtPr/tag') if node.tag == W + 'sdt' else ''


def _kind(match):
    return 'Table' if match[1].casefold() in ('table', '表') else 'Figure'


@dataclass
class _Line:
    y: float
    words: list
    key: str


@dataclass(frozen=True, order=True)
class _Position:
    page: int
    y: float


@dataclass
class _Label:
    kind: str
    number: str
    position: _Position
    x: float
    text: str


class _Reference:
    """Index PDF rows once. A line can contain a caption beside unrelated prose."""

    def __init__(self, pages):
        self.rows = {}
        self.lines = []
        self.labels = []
        self.heights = {}
        self.widths = {}
        offsets, positions, stream = [], [], []
        size = 0
        for page_number, page in enumerate(pages, 1):
            self.heights[page_number] = page.height
            self.widths[page_number] = page.width
            groups = []
            for word in sorted(page.extract_words(), key=lambda w: w['top']):
                if not groups or word['top'] - groups[-1][0]['top'] > 3.2:
                    groups.append([])
                groups[-1].append(word)
            rows = self.rows[page_number] = []
            for words in groups:
                y = words[0]['top']
                words.sort(key=lambda w: w['x0'])
                key = _key(''.join(w['text'] for w in words))
                if key:
                    rows.append(_Line(y, words, key))
                    self.lines.append(rows[-1])
                    offsets.append(size)
                    positions.append(_Position(page_number, y))
                    stream.append(key)
                    size += len(key)
            stream.append('|')
            size += 1
            self._read_labels(page_number, rows)
        self.stream = ''.join(stream)
        self.offsets = offsets
        self.positions = positions

    def _read_labels(self, page, rows):
        mid = self.widths[page] / 2
        for i, row in enumerate(rows):
            for j, word in enumerate(row.words):
                if not word['text'].casefold().startswith(('fig', 'table', '图', '表')):
                    continue
                # Ignore a cross-reference in the middle of a sentence.
                x = word['x0']
                if j and x - row.words[j - 1]['x1'] < 7:
                    continue
                start = ''.join(w['text'] for w in row.words[j:])
                label = LABEL.match(start)
                if not label:
                    continue
                # Try both a column and a full-width line, retaining a single
                # occurrence even when both readings match the same caption.
                for right in (mid, self.widths[page]) if x < mid else (self.widths[page],):
                    value = ''.join(w['text'] for line in rows[i:i + 12] if line.y - row.y < 135
                                    for w in line.words if x - 4 <= w['x0'] < right)
                    if value.startswith(label[0]):
                        self.labels.append(_Label(_kind(label), label[2], _Position(page, row.y),
                                                  x, _key(value[label.end():])))

    def caption(self, kind, key):
        hits = {}
        for label in self.labels:
            if label.kind != kind or len(key) < 16 or not label.text.startswith(key[:18]):
                continue
            # PDF subscripts and field results may be interleaved or renumbered.
            # Require agreement beyond the prefix, including for similar titles.
            sample = key[:320]
            other = label.text[:len(sample)]
            if other == sample or (len(sample) >= 48 and
                                   SequenceMatcher(None, sample, other, autojunk=False).ratio() >= .92):
                hits[label.position, label.x] = label
        return next(iter(hits.values())) if len(hits) == 1 else None

    def paragraph(self, key):
        start = self.stream.find(key)
        if start >= 0 and self.stream.find(key, start + 1) < 0:
            return self.positions[bisect_right(self.offsets, start) - 1]
        return None

    def table_side(self, table, label, multi_column):
        """Locate consecutive cell strings on the caption's page, on just one side."""
        keys = set()
        for row in table.findall(W + 'tr'):
            cells = [_key(_text(c)) for c in row.findall(W + 'tc')]
            for i in range(len(cells) - 1):
                if cells[i] and cells[i + 1]:
                    signature = ''.join(cells[i:i + 4])
                    if 12 <= len(signature) <= 120:
                        keys.add(signature)
        page, y = label.position.page, label.position.y
        sides = set()
        for row in self.rows[page]:
            if abs(row.y - y) < 5 or abs(row.y - y) > self.heights[page] * .72:
                continue
            line = row.key
            if multi_column:
                mid = self.widths[page] / 2
                line = _key(''.join(w['text'] for w in row.words if (w['x0'] < mid) == (label.x < mid)))
            if any(key in line for key in keys):
                sides.add('above' if row.y > y else 'below')
        return sides.pop() if len(sides) == 1 else None


@dataclass(eq=False)
class _Float:
    start: int
    nodes: tuple
    caption: etree._Element
    content: etree._Element
    kind: str
    number: str
    key: str
    label: _Label | None = None
    side: str | None = None
    reason: str = ''
    bracket: tuple | None = None
    continuation: tuple[int, int] | None = None

    @property
    def end(self):
        return self.start + len(self.nodes)


def _caption(node):
    if (node.tag == W + 'p' and _val(node, 'pPr/pStyle') == 'Caption'
            and node.find('.//' + W + 'drawing') is None):
        return LABEL.match(_text(node))


def _picture(node):
    return (node.tag == W + 'p' and not _text(node).strip()
            and len(node.findall('.//' + W + 'drawing')) == 1
            and len(node.findall('.//' + WP + 'inline')) == 1
            and node.find('.//' + WP + 'anchor') is None)


def _wrapped(node):
    content = node.find(W + 'sdtContent')
    if (content is not None and len(content) == 1 and
            (_owner(node), content[0].tag) in ((FLOAT_PAGE, W + 'tbl'), (CLEAR_AFTER, W + 'p'))):
        return content[0]
    return node


def _plain_control(node, kind, size=1):
    """Require a tag-only writer SDT of the expected size, without extra metadata."""
    return (_owner(node) == kind and not node.attrib
            and [c.tag for c in node] == [W + 'sdtPr', W + 'sdtContent']
            and len(node[0]) == 1 and len(node[1]) == size and not node[0].attrib and not node[1].attrib
            and not len(node[0][0]) and set(node[0][0].attrib) == {W + 'val'})


def _floats(children):
    """Read only known writer shapes. Reject odd runs such as table/caption/table."""
    i = 0
    while i < len(children):
        node = children[i]
        # A transferred terminal marker wraps the intact figure control. Keep
        # it visible to subsequent passes, but never move it out of the marker.
        if _plain_control(node, CLEAR_AFTER) and _owner(node[1][0]) == FIGURE:
            node = node[1][0]
        owner = _owner(node)
        if owner in (FIGURE, FIGURE + ':1:spanning', TOP_TABLE):
            content = node.find(W + 'sdtContent')
            if content is not None and len(content) == 2:
                main, cap = reversed(content) if owner == TOP_TABLE else content
                label = _caption(cap)
                if (label and _kind(label) == ('Table' if owner == TOP_TABLE else 'Figure')
                        and (main.tag == W + 'tbl' or (_kind(label) == 'Figure' and _picture(main)))):
                    yield _Float(i, (children[i],), cap, main, _kind(label), label[2],
                                 _key(_text(cap)[label.end():]))
            i += 1
            continue
        start = i
        run = []
        while i < len(children):
            part = _wrapped(children[i])
            if part.tag != W + 'tbl' and not _caption(part) and not _picture(part):
                break
            run.append(part)
            i += 1
        if not run:
            i += 1
        elif len(run) % 2 == 0:
            pairs = []
            for j in range(0, len(run), 2):
                main, cap = run[j:j + 2]
                if _caption(main):
                    main, cap = cap, main
                label = _caption(cap)
                if not label or not (main.tag == W + 'tbl' if _kind(label) == 'Table' else _picture(main)):
                    break
                index = start + j
                nodes = tuple(children[index:index + 2])
                if (_owner(nodes[0]) == CLEAR_AFTER or _owner(nodes[1]) == FLOAT_PAGE
                        or (_owner(nodes[1]) == CLEAR_AFTER and main.tag != W + 'tbl')):
                    break
                pairs.append(_Float(index, nodes, cap, main,
                                    _kind(label), label[2], _key(_text(cap)[label.end():])))
            else:
                yield from pairs


def _enabled(node):
    return node is not None and node.get(W + 'val', '1') not in ('0', 'false', 'off')


def _paragraph_flag(p, styles, flag, *, inherited=False):
    seen = set()
    current = p
    while current is not None:
        prop = current.find(f'{W}pPr/{W}{flag}')
        if prop is not None and (not inherited or current is not p):
            return _enabled(prop)
        parent = (_val(p, 'pPr/pStyle') or 'Normal') if current is p else _val(current, 'basedOn')
        if not parent:
            break
        if parent in seen:
            return True
        seen.add(parent)
        current = styles.get(parent)
    return False


def _queue_break(node, styles):
    """Recognize the bare flag inserted by resolve_page_break_flow on a new queue."""
    if not _plain_control(node, FLOAT_PAGE) or node[1][0].tag != W + 'tbl':
        return None
    flags = list(node.iter(W + 'pageBreakBefore'))
    if len(flags) != 1 or flags[0].attrib or len(flags[0]) or next(node.iter(W + 'tblStyle'), None) is not None:
        return None
    # Match the writer's first rendered paragraph, skipping empty header cells
    # but never skipping a drawing, a formula or another non-text object.
    for p in node.iter(W + 'p'):
        if not _text(p).strip() and next(p.iter(W + 'drawing', W + 'sym', W + 'br', W + 'pict',
                                               W + 'object', W + 'footnoteReference', W + 'endnoteReference',
                                               M + 'oMath', M + 'oMathPara'), None) is None:
            continue
        if (p.find(f'{W}pPr/{W}pageBreakBefore') is flags[0]
                and not _paragraph_flag(p, styles, 'pageBreakBefore', inherited=True)):
            return flags[0]
        break
    return None


# Word ranges can extend over multiple complete body children. Do not move
# within, into, out of or through them, even if neither endpoint is a float.
_UNSAFE = {W + tag for tag in (
    'sectPr', 'ins', 'del', 'moveFrom', 'moveTo', 'moveFromRangeStart', 'moveFromRangeEnd',
    'moveToRangeStart', 'moveToRangeEnd', 'commentRangeStart', 'commentRangeEnd', 'commentReference',
    'permStart', 'permEnd', 'customXml', 'altChunk', 'tblpPr', 'framePr', 'pict', 'object', 'txbxContent',
    'lock', 'dataBinding', 'fldSimple', 'pPrChange', 'rPrChange', 'tblPrChange', 'delInstrText',
    'subDoc', 'contentPart', 'webHidden',
)} | {WP + 'anchor'}


def _barriers(children, styles, floats, queue_breaks):
    allowed = {i for f in floats for i in range(f.start, f.end)}
    blocked = set()
    multi_column = set()
    section = 0
    ranges = set()
    depth = 0
    field = None
    sequences = {x for f in floats for x in f.caption.iter(W + 'instrText')
                 if re.fullmatch(rf'\s*SEQ\s+{f.kind}(?:\s+\\\*\s+ARABIC)?\s*', x.text or '', re.I)}
    for i, node in enumerate(children):
        if ranges or depth:
            blocked.add(i)
        # A section's properties describe the preceding flow, not the next.
        for sect in node.iter(W + 'sectPr'):
            cols = sect.find(W + 'cols')
            if cols is not None and (cols.get(W + 'num', '1') != '1' or len(cols) > 1):
                multi_column.update(range(section, i + 1))
            section = i + 1
        owner = _owner(node)
        if i not in allowed:
            if owner == BIB:
                entries = node.find(W + 'sdtContent')
                if (entries is None or not len(entries) or any(p.tag != W + 'p' or
                        _val(p, 'pPr/pStyle') not in ('Heading1', 'UnnumberedHeading1', 'Bibliography')
                        for p in entries)):
                    blocked.add(i)
            elif (node.tag != W + 'p' or _val(node, 'pPr/pStyle') == 'Caption'
                  or node.find('.//' + W + 'drawing') is not None):
                blocked.add(i)
        for item in node.iter():
            tag = item.tag
            if not isinstance(tag, str):
                continue
            if tag in (W + 'bookmarkStart', W + 'permStart') or tag.endswith('RangeStart'):
                key = (tag[:-5], item.get(W + 'id'))
                if not key[1] or key in ranges or tag != W + 'bookmarkStart':
                    blocked.add(i)
                ranges.add(key)
            if tag in (W + 'bookmarkEnd', W + 'permEnd') or tag.endswith('RangeEnd'):
                key = (tag[:-3], item.get(W + 'id'))
                if key not in ranges or tag != W + 'bookmarkEnd':
                    blocked.add(i)
                ranges.discard(key)
            if tag in _UNSAFE or (tag == W + 'br' and item.get(W + 'type') in ('page', 'column')):
                blocked.add(i)
            elif (tag in (W + 'vanish', W + 'specVanish')
                  and next(item.iterancestors(W + 'pPr'), None) is None):
                # The writer hides the paragraph mark of run-in headings.
                blocked.add(i)
            elif tag == W + 'sdt':
                if (len(item.findall(W + 'sdtContent')) != 1 or len(item.findall(W + 'sdtPr')) != 1
                        or len(item.findall(f'{W}sdtPr/{W}tag')) != 1):
                    blocked.add(i)
                if item is not node:
                    if _owner(item) == FIGURE:
                        if next(item.iterancestors(W + 'tc'), None) is None:
                            blocked.add(i)
                    elif _owner(item) != 'tex2word:run-in-gap' or _text(item).strip():
                        blocked.add(i)
            elif tag == W + 'p' and _paragraph_flag(item, styles, 'pageBreakBefore'):
                if i not in queue_breaks or item.find(f'{W}pPr/{W}pageBreakBefore') is not queue_breaks[i]:
                    blocked.add(i)
            elif tag == W + 'fldChar':
                kind = item.get(W + 'fldCharType')
                if item.get(W + 'fldLock') or len(item):
                    blocked.add(i)
                if kind == 'begin':
                    depth += 1
                    if depth > 1:
                        blocked.add(i)
                    field = 'begin'
                elif kind == 'separate' and field == 'instruction':
                    field = 'result'
                elif kind == 'end' and depth:
                    if field != 'result':
                        blocked.add(i)
                    depth -= 1
                    field = None
                else:
                    blocked.add(i)
            elif tag == W + 'instrText':
                code = (item.text or '').strip()
                if (field != 'begin' or not re.match(r'^(?:REF|PAGEREF|HYPERLINK|SEQ)\s', code, re.I)
                        or re.search(r'\\p\b', code, re.I)
                        or (re.match(r'^SEQ\s', code, re.I) and item not in sequences
                            and not (i not in allowed and code == r'SEQ Equation \* ARABIC'))):
                    blocked.add(i)
                field = 'instruction'
        if ranges or depth or field is not None:
            blocked.add(i)
    return blocked, multi_column


def _anchors(children, occupants, reference):
    # Use a paragraph start, not a repeated phrase in the middle of a paragraph.
    # A heading and a display equation aren't standalone body-text anchors.
    keys = {}
    for i, p in enumerate(children):
        if (i not in occupants and p.tag == W + 'p' and _val(p, 'pPr/pStyle') in ('', 'Normal', 'BodyText')
                and p.find('.//' + W + 'drawing') is None):
            key = _key(_text(p))[:32]
            if len(key) >= 22:
                keys[i] = key
    counts = Counter(keys.values())
    return [(i, location) for i, key in keys.items()
            if counts[key] == 1 and (location := reference.paragraph(key)) is not None]


def _prose_key(text):
    # Preserve signs, decimal separators and percentages. A line-ending
    # hyphen in alphabetic prose remains discretionary.
    text = unicodedata.normalize('NFKC', text).casefold().replace('−', '-')
    return ''.join(re.findall(r'[^\W_]|(?<=\d)[.,](?=\d)|[+\-](?=\d)|[%‰]', text))


def _matches_prose(p, printed):
    """Compare the whole split paragraph, allowing one flat numeric REF cache.

    A later counter permutation can change that result. Do not ignore numbers
    in ordinary text or relax matching for a general field instruction.
    """
    printed = _prose_key(printed)
    codes = list(p.iter(W + 'instrText'))
    if not codes:
        return _prose_key(_text(p)) == printed
    if len(codes) != 1 or not re.fullmatch(r'\s*REF\s+[\w.-]+(?:\s+\\h)?\s*', codes[0].text or '', re.I):
        return False
    run = codes[0].getparent()
    if run.getparent() is not p or p.index(run) + 2 >= len(p):
        return False
    cache = _cache(codes[0], _text(p[p.index(run) + 2]))
    if cache is None:
        return False
    # Join adjacent runs before checking punctuation. Keep the counter
    # boundary explicit so it cannot swallow neighboring literal digits.
    text = ''.join('\0' if t is cache else t.text or '' for t in p.iter(W + 't'))
    left, right = text.split('\0')
    pattern = re.escape(_prose_key(left)) + r'(?<!\d)\d+(?!\d)' + re.escape(_prose_key(right))
    return re.fullmatch(pattern, printed) is not None


def _continuation_gap(f, children, anchors, reference, styles, blocked):
    """A page-top figure may interrupt a paragraph that Word must keep whole.

    Prefer the earlier gap only when at least twice as much of that paragraph
    follows the caption as precedes it. Require adjacent prose on both sides
    and an exact reconstruction across the page turn, not just fragment hits.
    """
    left, right = f.bracket
    position = f.label.position
    if (f.kind != 'Figure' or f.number != f.label.number or not _plain_control(f.nodes[0], FIGURE, 2)
            or not _picture(f.content) or _paragraph_flag(f.caption, styles, 'keepNext')
            or (right != left + 1 and (f.start != left + 1 or f.end != right))):
        return
    for p, flag in ((f.content, 'keepNext'), (f.caption, 'keepLines')):
        prop = p.find(f'{W}pPr/{W}{flag}')
        if prop is not None and not _enabled(prop):
            return
    # Allow the same figure to be in either gap already on a subsequent pass.
    prior = f.start - 1 if f.end == left else left - 1
    locations = dict(anchors)
    previous = locations[left]
    if (previous.page + 1 != position.page or prior not in locations or prior in blocked
            or locations[prior].page != previous.page or locations[prior] >= previous
            or _paragraph_flag(children[prior], styles, 'keepNext')
            or reference.paragraph(f.key) != position):
        return
    paragraph = children[left]
    if next(paragraph.iter(W + 'footnoteReference', W + 'endnoteReference', W + 'numPr', W + 'br',
                           W + 'cr', W + 'sdt', W + 'hyperlink', M + 'oMath'), None) is not None:
        return
    # Both keys are unique. Take only complete rows between the full caption
    # and the next body anchor, never a fragment of either boundary line.
    start = reference.stream.find(f.key) + len(f.key)
    end = reference.stream.find(_key(_text(children[right]))[:32])
    if start not in reference.offsets or end not in reference.offsets or start >= end:
        return
    tail = reference.stream[start:end]
    key = _key(_text(paragraph))
    head_length = len(key) - len(tail)
    if (head_length < 32 or len(tail) < 2 * head_length or not key.endswith(tail)
            or reference.paragraph(tail) is None):
        return
    head = [r for r in reference.rows[previous.page] if r.y >= previous.y]
    if head and head[-1].key == str(previous.page):  # standalone folio
        head.pop()
    rows = head + reference.lines[reference.offsets.index(start):reference.offsets.index(end)]
    printed = ''.join(w['text'] for row in rows for w in row.words)
    if _matches_prose(paragraph, printed):
        f.continuation = head_length, len(tail)
        return prior, left


def _slot(f, children, occupants, anchors, reference, styles, blocked):
    """Find a unique paragraph gap containing this caption in PDF reading order."""
    position = f.label.position
    page = position.page
    if f.label.x >= reference.widths[page] / 2:
        return None  # wrapped to the right of the body
    before = [(i, p) for i, p in anchors if p < position]
    after = [(i, p) for i, p in anchors if p > position]
    if not before or not after:
        return None
    left, previous = max(before, key=lambda pair: pair[1])
    right, following = min(after, key=lambda pair: pair[1])
    if (previous.page < page - 1 or following.page != page or left >= right
            or left in blocked or right in blocked or any(p == position for _, p in anchors)
            or sum(p == previous or p == following for _, p in anchors) != 2
            or following.y - position.y > reference.heights[page] * .34
            or any(i > left for i, _ in before) or any(i < right for i, _ in after)
            or _paragraph_flag(children[left], styles, 'keepNext')):
        return None
    # A header belongs to the following prose. A numbered display belongs to
    # the preceding prose. Never split either a native paragraph or a control.
    slot = right
    for i in range(left + 1, right):
        other = occupants.get(i)
        if other:
            if other is not f:
                if not other.label or other.label.position == position:
                    return None
                if other.label.position > position:
                    slot = min(slot, other.start)
            continue
        p = children[i]
        if p.tag != W + 'p':
            return None
        if re.fullmatch(r'(?:Unnumbered)?Heading\d+', _val(p, 'pPr/pStyle')):
            key = _key(_text(p))
            if not key or not any(key in row.key for row in reference.rows[page]
                                  if position.y < row.y <= following.y + 3):
                return None
            slot = min(slot, i)
        elif not (p.find('.//' + M + 'oMath') is not None and
                  len(''.join(t.text or '' for t in p.iter(W + 't'))) < 10 and slot == right):
            return None
    f.bracket = left, right
    if earlier := _continuation_gap(f, children, anchors, reference, styles, blocked):
        f.bracket = earlier
        slot = left
    if f.start <= slot <= f.end:
        return f.start
    return slot


def _has_numbering(f):
    return any(next(n.iter(W + 'footnoteReference', W + 'endnoteReference', W + 'numPr'), None)
               is not None for n in f.nodes)


def _terminal_pair(table, figure, children, reference, anchors, styles):
    """Only rehome a final clearpage when two distinct closing pages prove the order."""
    last = len(reference.rows)
    if (table.end != len(children) - 1 or children[-1].tag != W + 'sectPr'
            or table.nodes[0] is not table.content or table.side != 'below'
            or not _plain_control(table.nodes[-1], CLEAR_AFTER) or _has_numbering(table)
            or not _plain_control(figure.nodes[0], FIGURE, size=2)
            or (table.label.position.page, figure.label.position.page) != (last - 1, last)
            or any(pos.page >= last - 1 for _, pos in anchors)
            or any(_paragraph_flag(f.caption, styles, 'keepNext') for f in (table, figure))):
        return False
    # A label may have both a column and a full-width reading at one location.
    locations = {(label.position, label.x) for label in reference.labels if label.position.page >= last - 1}
    return locations == {(f.label.position, f.label.x) for f in (table, figure)}


def _tail_slot(f, occupants, children, reference, anchors, styles):
    """A figure can precede a queue of tables on earlier, dedicated PDF pages.

    A slot at the terminal carrier means transfer it to the complete figure.
    The original caption stays with its table, before the carrier.
    """
    if f.kind != 'Figure' or f.label.number != f.number or _owner(f.nodes[0]) != FIGURE:
        return None
    last_page = 0
    slot = f.end
    while (other := occupants.get(slot)) is not None:
        if other.kind != 'Table' or other.reason or other.label.number != other.number:
            return None
        page = other.label.position.page
        if page <= last_page or page == f.label.position.page:
            return None
        if page > f.label.position.page:
            return slot if slot != f.end else None
        if _owner(other.nodes[-1]) == CLEAR_AFTER:
            if _terminal_pair(other, f, children, reference, anchors, styles):
                return other.end - 1
            return None
        last_page = page
        slot = other.end
    return None


def _cache(code, expected):
    """Accept only the writer's flat begin/instruction/separate/digits/end runs."""
    run = code.getparent()
    if run.tag != W + 'r' or run.getparent().tag != W + 'p':
        return None
    p = run.getparent()
    index = p.index(run)
    if not 1 <= index <= len(p) - 4:
        return None
    runs = p[index - 1:index + 4]
    if any(r.tag != W + 'r' for r in runs):
        return None
    payload = [[x for x in r if x.tag != W + 'rPr'] for r in runs]
    if any(len(items) != 1 for items in payload):
        return None
    parts = [items[0] for items in payload]
    if (parts[1] is code and parts[3].tag == W + 't'
            and parts[3].text == expected and expected.isdecimal()
            and [x.get(W + 'fldCharType') for x in parts if x.tag == W + 'fldChar']
            == ['begin', 'separate', 'end'] and not any(x.get(W + 'fldLock') for x in parts)):
        return parts[3]
    return None


def _sequence_updates(children, original, proposed, blocked):
    """SEQ is order-sensitive. Validate the entire counter, not just a moved pair."""
    if proposed == original:
        return []
    kind = original[0].kind
    if not all(f.label and not f.reason and f.label.number == str(i)
               for i, f in enumerate(proposed, 1)):
        return None
    instructions = [x for child in children for x in child.iter(W + 'instrText')
                    if re.match(rf'\s*SEQ\s+"?{kind}\b', x.text or '', re.I)]
    if not instructions:
        return [] if all(f.number == f.label.number for f in proposed) else None
    if len(instructions) != len(original):
        return None
    # Restrict this exception to the writer's simple bookmarked ARABIC fields.
    # Update only verified caches. Reject the whole permutation on any doubt.
    targets = {}
    updates = []
    for i, (f, code) in enumerate(zip(original, instructions), 1):
        if (f.number != str(i) or code not in f.caption.iter(W + 'instrText')
                or (code.text or '').strip() != rf'SEQ {kind} \* ARABIC'):
            return None
        cache = _cache(code, f.number)
        if cache is None:
            return None
        if f is proposed[i - 1]:
            continue
        starts = f.caption.findall(W + 'bookmarkStart')
        ends = f.caption.findall(W + 'bookmarkEnd')
        if (len(starts) != 1 or len(ends) != 1 or not starts[0].get(W + 'name')
                or starts[0].get(W + 'id') != ends[0].get(W + 'id')):
            return None
        middle = list(f.caption)[f.caption.index(starts[0]) + 1:f.caption.index(ends[0])]
        if len(middle) != 5 or code.getparent() is not middle[1] or cache.getparent() is not middle[3]:
            return None
        targets[starts[0].get(W + 'name').casefold()] = (f.number, f.label.number)
        updates.append((cache, f.label.number, 'SEQ'))
    bookmarks = [x for node in children for x in node.iter(W + 'bookmarkStart')]
    names = Counter(x.get(W + 'name', '').casefold() for x in bookmarks)
    if (any(names[name] != 1 for name in targets)
            or len({x.get(W + 'id') for x in bookmarks}) != len(bookmarks)):
        return None
    for index, node in enumerate(children):
        if next(node.iter(W + 'fldSimple'), None) is not None:
            return None
        for instr in node.iter(W + 'instrText'):
            parts = (instr.text or '').split()
            if len(parts) < 2 or parts[0].upper() not in ('REF', 'PAGEREF', 'SEQ', 'HYPERLINK'):
                return None  # e.g. a split instruction may conceal another reference
            name = parts[1].strip('"').casefold()
            if parts[0].upper() == 'REF' and name in targets:
                old, new = targets[name]
                cache = _cache(instr, old)
                if (index in blocked or parts[2:] not in ([], [r'\h']) or cache is None
                        or cache.getparent().getparent() is not node):
                    return None
                updates.append((cache, new, 'REF'))
    # Do not silently orphan hard-coded citations. This also catches a number
    # typed in a separate run or in a hyperlink with no REF instruction.
    caches = {cache for cache, _, _ in updates}
    prefix = r'Tables?|表' if kind == 'Table' else r'Figures?|Figs?\.?|图'
    old_numbers = '|'.join(old for old, _ in targets.values())
    literal = re.compile(rf'(?:{prefix})\s*(?:{old_numbers})\b', re.I)
    for node in children:
        for p in node.iter(W + 'p'):
            if literal.search(''.join('#' if x in caches else x.text or '' for x in p.iter(W + 't'))):
                return None
    return updates


def _keep(p, name):
    """Add only missing pagination hints. Respect explicit false values."""
    pr = p.find(W + 'pPr')
    if pr is None:
        pr = etree.Element(W + 'pPr')
        p.insert(0, pr)
    if pr.find(W + name) is not None:
        return 0
    predecessors = {W + 'pStyle'}
    if name == 'keepLines':
        predecessors.add(W + 'keepNext')
    pr.insert(sum(el.tag in predecessors for el in pr), etree.Element(W + name))
    return 1


def apply(document, styles, pages):
    """Apply reference-backed float edits in place, without owning the PDF or ZIP."""
    body = document.find(W + 'body')
    children = list(body) if body is not None else []
    floats = list(_floats(children))
    report = dict(status='skipped', floats=len(floats), matched=0, moved=0,
                  floatpage_breaks_disabled=0, trailing_clearpages_transferred=0,
                  captions_reordered=0, keep_properties=0, seq_updated=0, ref_updated=0, items=[])
    if not floats:
        return report
    try:
        reference = _Reference(pages)
    except Exception as error:
        report['reason'] = f'cannot measure reference: {type(error).__name__}'
        return report
    style_map = {s.get(W + 'styleId'): s for s in styles.iter(W + 'style')}
    queue_breaks = {}
    if not _enabled(styles.find(f'{W}docDefaults/{W}pPrDefault/{W}pPr/{W}pageBreakBefore')):
        for f in floats:
            flag = _queue_break(f.nodes[0], style_map)
            if flag is not None:
                queue_breaks[f.start] = flag
    blocked, multi = _barriers(children, style_map, floats, queue_breaks)
    occupants = {i: f for f in floats for i in range(f.start, f.end)}
    anchors = _anchors(children, occupants, reference)
    report['anchors'] = len(anchors)
    for f in floats:
        f.label = reference.caption(f.kind, f.key)
    occurrences = Counter((f.label.position, f.label.x) for f in floats if f.label)
    for f in floats:
        if not f.label or occurrences[f.label.position, f.label.x] != 1:
            f.reason = 'missing or ambiguous caption'
            f.label = None
        elif any(i in blocked for i in range(f.start, f.end)):
            f.reason = 'protected markup'
        elif f.kind == 'Table':
            f.side = reference.table_side(f.content, f.label, f.start in multi)
            if f.side is None:
                f.reason = 'missing or ambiguous table rows'
        if f.reason:
            blocked.update(range(f.start, f.end))
    report['matched'] = sum(f.label is not None for f in floats)
    moves = {}
    tail = set()
    for f in floats:
        if f.reason or f.start in multi or _owner(f.nodes[-1]) == CLEAR_AFTER:
            continue
        slot = _slot(f, children, occupants, anchors, reference, style_map, blocked)
        if f.start in queue_breaks and slot is not None:
            left, right = f.bracket
            if f.side != 'below' or any(i in blocked or i in multi for i in range(left, right + 1)):
                f.reason = 'uncertain floatpage boundary'
                continue
        if slot is None:
            slot = _tail_slot(f, occupants, children, reference, anchors, style_map)
            if slot is not None:
                tail.add(f)
        # A previous layout pass may already have put the marked table in
        # this gap. Releasing its break still requires the same safety checks.
        if slot is None or (slot == f.start and f.start not in queue_breaks):
            continue
        crossed = range(min(slot, f.start), max(f.end, slot))
        if (slot in blocked or slot in multi or any(i in blocked or i in multi for i in crossed)
                or any(_owner(children[i]) == CLEAR_AFTER for i in crossed)
                or (f.start and _paragraph_flag(children[f.start - 1], style_map, 'keepNext'))
                or (slot and _paragraph_flag(children[slot - 1], style_map, 'keepNext'))
                or _paragraph_flag(f.caption, style_map, 'keepNext') and f.nodes[-1] is f.caption
                or _has_numbering(f)):
            f.reason = 'unsafe path'
            continue
        if slot != f.start:
            moves[f] = slot

    # All moves use the same original indices. Check counter order before any
    # mutation and commit all linked SEQ/REF changes together.
    for f, index in list(moves.items()):
        if occupants.get(index) in moves:
            f.reason = 'unstable insertion point'
            del moves[f]
    updates = []
    for kind in ('Table', 'Figure'):
        group = [f for f in floats if f.kind == kind]
        if not any(f in moves for f in group):
            continue
        ordered = sorted(group, key=lambda f: (moves.get(f, f.start), f not in moves,
                                                f.label.position if f.label else _Position(0, 0)))
        changes = _sequence_updates(children, group, ordered, blocked)
        if ordered == group and any(f in moves and f.number != f.label.number for f in group):
            changes = None
        if changes is None:
            for f in group:
                if f in moves:
                    f.reason = 'unsafe counter order'
                    del moves[f]
        else:
            updates.extend(changes)
    for cache, value, field in updates:
        cache.text = value
        report[field.lower() + '_updated'] += 1
    for f, index in sorted(moves.items(), key=lambda pair: pair[0].label.position):
        if f in tail and _owner(children[index]) == CLEAR_AFTER:
            # The reader attaches a direct Caption to its preceding table and
            # reads the contents of this SDT before emitting the source clearpage.
            carrier = children[index]
            content = carrier.find(W + 'sdtContent')
            carrier.addprevious(content[0])
            content.append(f.nodes[0])
            report['trailing_clearpages_transferred'] += 1
            continue
        for node in f.nodes:
            children[index].addprevious(node)
    report['moved'] = len(moves)
    # Work backwards so contiguous tables can both receive their own top
    # caption without leaving two bare tables touching in the final document.
    flipped = set()
    for f in reversed(floats):
        if (not f.reason and f.side == 'above' and f.nodes == (f.content, f.caption)
                and next(f.caption.iter(W + 'footnoteReference', W + 'endnoteReference',
                                        W + 'numPr'), None) is None):
            following = f.caption.getnext()
            if following is None or following.tag != W + 'tbl':
                f.content.addprevious(f.caption)
                flipped.add(f)
    report['captions_reordered'] = len(flipped)
    for f in floats:
        record = dict(kind=f.kind, number=f.number, index=f.start)
        report['items'].append(record)
        if f.label:
            record.update(reference_page=f.label.position.page, reference_number=f.label.number,
                          reference_y=round(float(f.label.position.y), 1))
        if f.reason:
            record['reason'] = f.reason
            continue
        # Do this only after path and counter validation, including for a
        # previously moved table still carrying the original queue request.
        if f.start in queue_breaks and f.bracket and (f in moves or f.number == f.label.number):
            queue_breaks[f.start].set(W + 'val', '0')
            report['floatpage_breaks_disabled'] += 1
            record['floatpage_break_disabled'] = True
        if f in moves:
            if f in tail and _owner(children[moves[f]]) == CLEAR_AFTER:
                record['after_index'] = moves[f]
                record['trailing_clearpage_transferred'] = True
            else:
                record['before_index'] = moves[f]
            record['anchor'] = 'consecutive floats' if f in tail else 'body paragraphs'
            if f.continuation:
                record['anchor'] = 'paragraph continuation'
                record['prefix_chars'], record['continuation_chars'] = f.continuation
            if f.bracket:
                record['paragraph_indices'] = list(f.bracket)
        elif f.start in multi:
            record['placement'] = 'multi-column section'
        elif _owner(f.nodes[-1]) == CLEAR_AFTER:
            record['placement'] = 'trailing clearpage'
        else:
            record['placement'] = 'already in gap' if f.bracket else 'no unique paragraph gap'
        if f.kind == 'Table':
            record['caption_side'] = f.side
            if f in flipped:
                record['caption_reordered'] = True
            if f.side == 'above' and f.caption.getnext() is f.content:
                report['keep_properties'] += _keep(f.caption, 'keepNext')
        elif f.content.tag == W + 'p' and f.content.getnext() is f.caption:
            report['keep_properties'] += _keep(f.content, 'keepNext')
        report['keep_properties'] += _keep(f.caption, 'keepLines')
    if report['moved'] or report['captions_reordered'] or report['keep_properties'] or report['floatpage_breaks_disabled']:
        report['status'] = 'applied'
    return report
