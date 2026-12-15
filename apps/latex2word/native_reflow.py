"""Exercise natural reflow without launching a renderer or saving the source.

    python native_reflow.py prepare original.docx edited.docx
    # Export both documents with the same application and settings.
    python native_reflow.py compare original.docx edited.docx original.pdf edited.pdf

    # Run to-latex on both DOCX files first.
    python native_reflow.py readback original.docx edited.docx original.tex edited.tex

All commands print JSON. Readback checks that the exact insertion survived
in the two LaTeX exports without any other changes. It does not check the
insertion location. Compare returns 1 for insufficient evidence. It
requires a stable upstream phrase and movement to a later page, down the
page or right into another column. This local check assumes left-to-right
prose and matching export settings. It cannot authenticate the renderer.
"""
import argparse
from collections import Counter
from hashlib import sha256
from io import BytesIO
from itertools import pairwise
import json
from pathlib import Path
import re
import unicodedata
from zipfile import BadZipFile, ZIP_DEFLATED, ZipFile, ZipInfo

from lxml import etree
from pypdfium2 import PdfiumError

from pipeline import native_columns, native_comparison as pdf


W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
DOCUMENT = 'word/document.xml'
CONTROL_TOLERANCE_PT = 1.0
MIN_SHIFT_PT = 12.0
SENTENCE = ('The team walks along the river each morning and notes the water level '
            'near the old stone bridge before heading home.')


def _unpack(data):
    with ZipFile(BytesIO(data)) as archive:
        names = archive.namelist()
        if DOCUMENT not in names or len(names) != len(set(names)):
            raise ValueError('Missing main document or duplicate DOCX parts')
        return {name: archive.read(name) for name in names}


def _xml(data):
    root = etree.fromstring(data, parser=etree.XMLParser(resolve_entities=False))
    if root.getroottree().docinfo.doctype or root.find(W + 'body') is None:
        raise ValueError('Expected a Word document body without a DTD')
    return root


def _objects(root):
    counts = Counter(node.tag for node in root.iter())
    return {etree.QName(tag).localname: counts[tag] for tag in (
        W + 'tbl', M + 'oMath', W + 'drawing', W + 'pict', W + 'object', W + 'hyperlink',
        W + 'fldChar', W + 'fldSimple', W + 'footnoteReference', W + 'endnoteReference')}


def _tokens(p):
    text = ''.join(t.text or '' for t in p.iter(W + 't'))
    return tuple(pdf._WORD.findall(unicodedata.normalize('NFKC', text).casefold()))


def _windows(tokens):
    for i, word in enumerate(tokens):
        length = 10 if pdf._IDEOGRAPH.fullmatch(word) else 5
        if i + length <= len(tokens):
            yield i, tokens[i:i + length]


def _prose(p):
    # Only append a fresh run to direct body prose. A note callout elsewhere
    # in the paragraph is harmless. Never write into an existing styled run.
    if p.tag != W + 'p' or any(c.tag not in (W + 'pPr', W + 'r') for c in p):
        return False
    props = p.find(W + 'pPr')
    if props is not None:
        if any(c.tag not in (W + 'pStyle', W + 'ind', W + 'spacing', W + 'jc',
                             W + 'widowControl') for c in props):
            return False
        style, align = props.find(W + 'pStyle'), props.find(W + 'jc')
        if style is not None and style.get(W + 'val') not in ('Normal', 'BodyText'):
            return False
        if align is not None and align.get(W + 'val') not in ('left', 'start', 'both'):
            return False
        indent = props.find(W + 'ind')
        if indent is not None and W + 'hanging' in indent.attrib:
            return False
    for run in p.findall(W + 'r'):
        if any(c.tag not in (W + 'rPr', W + 't', W + 'footnoteReference',
                             W + 'endnoteReference') for c in run):
            return False
        if next(run.iter(W + 'vanish', W + 'webHidden', W + 'specVanish',
                         W + 'rPrChange', W + 'position'), None) is not None:
            return False
        if run.find(W + 't') is not None and run.find(f'{W}rPr/{W}rStyle') is not None:
            return False
    return True


def _sites(root):
    # Count across the main story, including non-candidates (tables, captions,
    # etc.). Keep only unambiguous source phrases, in document order.
    counts = Counter(key for p in root.iter(W + 'p') for _, key in _windows(_tokens(p)))
    depth = 0
    sites = []
    for index, p in enumerate(root.find(W + 'body'), 1):
        # A complex field's result can span otherwise ordinary paragraphs.
        for field in p.iter(W + 'fldChar'):
            kind = field.get(W + 'fldCharType')
            depth += (kind == 'begin') - (kind == 'end')
        if depth or not _prose(p):
            continue
        tokens = _tokens(p)
        if not sites and sum(map(len, tokens)) < 80:
            continue
        keys = [key for _, key in _windows(tokens)
                if counts[key] == 1 and sum(map(str.isalpha, ''.join(key))) >= 10]
        if keys:
            sites.append((index, p, keys))
            if len(sites) == 2:
                return sites
    raise ValueError('Need ordinary body prose and a distinct downstream paragraph')


def _column_geometry(root, later):
    for node in root.find(W + 'body')[later - 1:]:
        section = node if node.tag == W + 'sectPr' else node.find(f'{W}pPr/{W}sectPr')
        if section is not None:
            layout = native_columns._geometry(section)
            if layout:
                return dict(starts_pt=layout.starts, width_pt=layout.width, height_pt=layout.height)
            break
    return None


def _passage(p):
    # Keep callout positions when normalizing embedded references. The
    # renderer supplies their numbers, which are absent from the w:t nodes.
    chunks = []
    for node in p.iter(W + 't', W + 'footnoteReference', W + 'endnoteReference'):
        if node.tag == W + 't':
            chunks.append(node.text or '')
        else:
            chunks.append('\0')
    text = unicodedata.normalize('NFKC', ''.join(chunks)).casefold()
    return '\0'.join(''.join(pdf._WORD.findall(part)) for part in text.split('\0'))


def _insertion_text(markers):
    return ' ' + f' {SENTENCE} '.join(markers) + '.'


def _plan(source):
    data = Path(source).read_bytes()
    digest = sha256(data).hexdigest()
    parts = _unpack(data)
    root = _xml(parts[DOCUMENT])
    (index, paragraph, control), (later, next_paragraph, downstream) = _sites(root)
    passages = (_passage(paragraph), _passage(next_paragraph))
    markers = [f'flow{digest[:8]}{i:02}' for i in range(25)]
    text = _insertion_text(markers)
    before = _objects(root)
    node = etree.SubElement(etree.SubElement(paragraph, W + 'r'), W + 't')
    node.set('{http://www.w3.org/XML/1998/namespace}space', 'preserve')
    node.text = text
    parts[DOCUMENT] = etree.tostring(root, encoding='UTF-8', xml_declaration=True, standalone=True)
    report = dict(source=str(source), source_sha256=digest, body_child=index,
                  downstream_body_child=later, inserted_words=len(text.split()),
                  markers=markers, objects_before=before, column_geometry=_column_geometry(root, later))
    return parts, report, (control, passages[0]), (downstream, passages[1])


def _verify(parts, report, data, edited):
    actual = _unpack(data)
    after = _objects(_xml(actual[DOCUMENT]))
    # Check every uncompressed part, including relationships and media. Counts
    # alone cannot detect a replaced equation or a changed table cell.
    if actual != parts or after != report['objects_before']:
        raise ValueError('Edited DOCX differs from the expected single-run insertion')
    report.update(edited=str(edited), edited_sha256=sha256(data).hexdigest(),
                  objects_after=after, native_objects_preserved=True)


def prepare(source, edited):
    """Create an exclusive new DOCX. Body child indices in reports are one-based."""
    parts, report, _, _ = _plan(source)
    buffer = BytesIO()
    with ZipFile(buffer, 'w', ZIP_DEFLATED) as archive:
        for name, content in parts.items():
            archive.writestr(ZipInfo(name), content, compress_type=ZIP_DEFLATED)
    data = buffer.getvalue()
    _verify(parts, report, data, edited)
    # Exclusive creation also refuses hard links, symlinks and existing outputs.
    with Path(edited).open('xb') as stream:
        stream.write(data)
    return report


class _Export:
    def __init__(self, path):
        data = Path(path).read_bytes()
        # Reuse native comparison's visible text, crop and baseline coordinates.
        self.pages = pdf._read(data)
        self.info = dict(path=str(path), sha256=sha256(data).hexdigest(), pages=len(self.pages))
        self.words = [w for page in self.pages for w in page.words]
        self.tokens = tuple(w.text for w in self.words)

    def matches(self, keys):
        # Include overlapping and wrapped occurrences when testing uniqueness.
        hits = {key: [] for key in keys}
        for i, key in _windows(self.tokens):
            if key in hits:
                hits[key].append(i)
        return hits

    def in_order(self, *indices):
        # Content stream order is insufficient if a later line is painted
        # above an earlier one. Allow advancing to the next LTR column.
        for i, j in pairwise(indices):
            a, b = self.words[i], self.words[j]
            if i >= j or (a.page == b.page and b.y < a.y - max(a.size, b.size)
                          and b.x - a.x < self.pages[a.page - 1].size[0] / 3):
                return False
        return True


def _anchor(keys, original, edited, evidence):
    hits = original.matches(keys)
    # Freeze the first usable original phrase before examining edited positions.
    for key, indices in hits.items():
        if len(indices) == 1:
            a = indices[0]
            span = original.words[a:a + len(key)]
            if pdf._one_line(span):
                break
    else:
        evidence['status'] = 'missing_original'
        for key, indices in hits.items():
            if indices:
                evidence.update(phrase=' '.join(key), original_hits=len(indices),
                                status='ambiguous_original' if len(indices) > 1 else 'wrapped_original')
                break
        return None
    old = span[0]
    found = edited.matches([key])[key]
    evidence.update(phrase=' '.join(key), original=old.point(), original_hits=1, edited_hits=len(found))
    if len(found) != 1:
        evidence['status'] = 'ambiguous_edited' if found else 'missing_edited'
        return None
    b = found[0]
    target = edited.words[b:b + len(key)]
    new = target[0]
    evidence.update(edited=new.point(), page_delta=new.page - old.page,
                    dx_pt=round(new.x - old.x, 4), dy_pt=round(new.y - old.y, 4))
    if not pdf._one_line(target) or any(x.before != y.before for x, y in zip(span[1:], target[1:])):
        evidence['status'] = 'inconsistent_span'
        return None
    left, right = original.pages[old.page - 1], edited.pages[new.page - 1]
    if left.size != right.size or left.paper != right.paper:
        evidence['status'] = 'different_page_geometry'
        return None
    evidence['status'] = 'matched'
    return a, b


def _matches_side(passage, words, page, step):
    """Match outwards from an anchor. Only a page seam may interrupt prose."""
    if not passage:
        return True
    # Limit the check to two pages. Allow a bounded footer / note / header
    # at their boundary, never a loose subsequence match within a page.
    border = 512
    text = ['', '']
    for word in words:
        n = (word.page - page) * step
        if n not in (0, 1) or len(text[n]) > len(passage) + border:
            break
        text[n] += word.text[::step]
    first, second = text
    pos = 0
    for i, char in enumerate(passage):
        if char == '\0':
            pos += len(re.match(r'\d{0,3}', first[pos:])[0])
        elif first.startswith(char, pos):
            pos += 1
        else:
            if not second or len(first) - pos > border:
                return False
            # A footer can share the first few letters with the continuation.
            for split in range(i, max(-1, i - 9), -1):
                pattern = r'\d{0,3}'.join(map(re.escape, passage[split:].split('\0')))
                match = re.search(pattern, second)
                if match and match.start() <= border:
                    return True
            return False
    return True


def _complete(passage, export, index, phrase):
    needle = ''.join(phrase.split())
    if passage.count(needle) != 1:
        return False
    prefix, suffix = passage.split(needle)
    page = export.words[index].page
    end = index + len(phrase.split())
    return (_matches_side(prefix[::-1], reversed(export.words[:index]), page, -1)
            and _matches_side(suffix, export.words[end:], page, 1))


def _next_column(geometry, old, new, original):
    if not geometry:
        return False
    page = original.pages[old['page'] - 1]
    left, right = geometry['starts_pt']
    return (abs(page.size[0] - geometry['width_pt']) < 1 and abs(page.size[1] - geometry['height_pt']) < 1
            and abs(old['x_pt'] - left) <= MIN_SHIFT_PT and abs(new['x_pt'] - right) <= MIN_SHIFT_PT)


def _insertion(markers, original, edited, evidence):
    before, after = Counter(original.tokens), Counter(edited.tokens)
    evidence.update(already_present=[m for m in markers if before[m]],
                    missing=[m for m in markers if not after[m]],
                    repeated=[m for m in markers if after[m] > 1])
    if any(evidence.values()):
        return None
    positions = [edited.tokens.index(m) for m in markers]
    start, end = positions[0], positions[-1]
    evidence.update(first=edited.words[start].point(), last=edited.words[end].point(),
                    ordered=positions == sorted(positions))
    # Running heads and folios may interrupt the inserted prose at a page break.
    sentence = tuple(pdf._WORD.findall(SENTENCE.casefold()))
    complete = 0
    for i, j in pairwise(positions):
        a, b = edited.words[i].page, edited.words[j].page
        block = edited.tokens[i + 1:j]
        if a == b:
            complete += block == sentence
        elif b == a + 1 and len(block) <= len(sentence) + 128:
            boundary = sum(w.page == a for w in edited.words[i + 1:j])
            complete += any(block[:k] + block[len(block) - len(sentence) + k:] == sentence
                            for k in range(len(sentence) + 1)
                            if k <= boundary <= len(block) - len(sentence) + k)
    evidence['complete_blocks'] = complete
    if evidence['ordered'] and complete == len(markers) - 1:
        return start, end
    return None


def compare(source, edited, original_pdf, edited_pdf):
    """Recheck the DOCX pair and test the same two passages in both exports."""
    parts, report, control, downstream = _plan(source)
    _verify(parts, report, Path(edited).read_bytes(), edited)
    old, new = _Export(original_pdf), _Export(edited_pdf)
    report.update(original_pdf=old.info, edited_pdf=new.info, control={}, downstream={}, insertion={},
                  min_shift_pt=MIN_SHIFT_PT, control_tolerance_pt=CONTROL_TOLERANCE_PT)
    report['page_delta'] = len(new.pages) - len(old.pages)
    c, d = report['control'], report['downstream']
    upstream = _anchor(control[0], old, new, c)
    later = _anchor(downstream[0], old, new, d)
    for passage, pair, evidence in ((control[1], upstream, c), (downstream[1], later, d)):
        evidence['complete_prose'] = bool(pair and all(
            _complete(passage, export, index, evidence['phrase'])
            for export, index in zip((old, new), pair)))
    inserted = _insertion(report['markers'], old, new, report['insertion'])
    checks = dict(
        insertion_verified=bool(inserted),
        original_prose_preserved=c['complete_prose'] and d['complete_prose'],
        control_stable=bool(upstream and not c['page_delta'] and
                            max(abs(c['dx_pt']), abs(c['dy_pt'])) <= CONTROL_TOLERANCE_PT),
        original_and_edited_order=bool(upstream and later and inserted
                                      and old.in_order(upstream[0], later[0])
                                      and new.in_order(upstream[1], *inserted, later[1])),
        downstream_moved=bool(later and (d['page_delta'] > 0 or
                              (not d['page_delta'] and (d['dy_pt'] >= MIN_SHIFT_PT or
                               _next_column(report['column_geometry'], d['original'], d['edited'], old))))),
    )
    report.update(checks=checks, passed=all(checks.values()))
    return report


def readback(source, edited, original_tex, edited_tex):
    """Check the deterministic reflow edit separately from visual pagination."""
    parts, report, _, _ = _plan(source)
    _verify(parts, report, Path(edited).read_bytes(), edited)
    before, after = Path(original_tex).read_bytes(), Path(edited_tex).read_bytes()
    markers = [marker.encode() for marker in report['markers']]
    expected = _insertion_text(report['markers']).encode()
    count = after.count(expected)
    checks = dict(
        clean_baseline=bool(before.strip()) and all(m not in before for m in markers),
        unique_markers=all(after.count(m) == 1 for m in markers),
        exact_insertion=count == 1,
        remainder_unchanged=count == 1 and after.replace(expected, b'', 1) == before,
    )
    report.update(original_tex_sha256=sha256(before).hexdigest(),
                  edited_tex_sha256=sha256(after).hexdigest(),
                  checks=checks, passed=all(checks.values()))
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name in ('prepare', 'compare', 'readback'):
        command = commands.add_parser(name)
        command.add_argument('source')
        command.add_argument('edited')
        if name == 'compare':
            command.add_argument('original_pdf')
            command.add_argument('edited_pdf')
        elif name == 'readback':
            command.add_argument('original_tex')
            command.add_argument('edited_tex')
    args = parser.parse_args(argv)
    try:
        if args.command == 'prepare':
            result = prepare(args.source, args.edited)
        elif args.command == 'readback':
            result = readback(args.source, args.edited, args.original_tex, args.edited_tex)
        else:
            result = compare(args.source, args.edited, args.original_pdf, args.edited_pdf)
    except (ValueError, OSError, BadZipFile, etree.XMLSyntaxError, PdfiumError) as error:
        parser.error(str(error))
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))
    return 0 if result.get('passed', True) else 1


if __name__ == '__main__':
    raise SystemExit(main())
