"""Exercise natural reflow without launching a renderer or saving the source.

    python native_reflow.py prepare original.docx edited.docx
    # Export both documents with the same application and settings.
    python native_reflow.py compare original.docx edited.docx original.pdf edited.pdf

Both commands print JSON. Compare returns 1 for insufficient evidence. It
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
import unicodedata
from zipfile import BadZipFile, ZIP_DEFLATED, ZipFile

from lxml import etree
from pypdfium2 import PdfiumError

from pipeline import native_comparison as pdf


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


def _plan(source):
    data = Path(source).read_bytes()
    digest = sha256(data).hexdigest()
    parts = _unpack(data)
    root = _xml(parts[DOCUMENT])
    (index, paragraph, control), (later, _, downstream) = _sites(root)
    markers = [f'flow{digest[:8]}{i:02}' for i in range(25)]
    text = ' ' + f' {SENTENCE} '.join(markers) + '.'
    before = _objects(root)
    node = etree.SubElement(etree.SubElement(paragraph, W + 'r'), W + 't')
    node.set('{http://www.w3.org/XML/1998/namespace}space', 'preserve')
    node.text = text
    parts[DOCUMENT] = etree.tostring(root, encoding='UTF-8', xml_declaration=True, standalone=True)
    report = dict(source=str(source), source_sha256=digest, body_child=index,
                  downstream_body_child=later, inserted_words=len(text.split()),
                  markers=markers, objects_before=before)
    return parts, report, control, downstream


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
            archive.writestr(name, content)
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
                          and b.x < a.x + MIN_SHIFT_PT):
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
    sentence = pdf._WORD.findall(SENTENCE.casefold())
    complete = 0
    for i, j in pairwise(positions):
        block = iter(edited.tokens[i + 1:j])
        if all(word in block for word in sentence):
            complete += 1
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
    upstream = _anchor(control, old, new, c)
    later = _anchor(downstream, old, new, d)
    inserted = _insertion(report['markers'], old, new, report['insertion'])
    checks = dict(
        insertion_verified=bool(inserted),
        control_stable=bool(upstream and not c['page_delta'] and
                            max(abs(c['dx_pt']), abs(c['dy_pt'])) <= CONTROL_TOLERANCE_PT),
        original_and_edited_order=bool(upstream and later and inserted
                                      and old.in_order(upstream[0], later[0])
                                      and new.in_order(upstream[1], *inserted, later[1])),
        downstream_moved=bool(later and (d['page_delta'] > 0 or
                              (not d['page_delta'] and max(d['dy_pt'], d['dx_pt']) >= MIN_SHIFT_PT))),
    )
    report.update(checks=checks, passed=all(checks.values()))
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    for name in ('prepare', 'compare'):
        command = commands.add_parser(name)
        command.add_argument('source')
        command.add_argument('edited')
        if name == 'compare':
            command.add_argument('original_pdf')
            command.add_argument('edited_pdf')
    args = parser.parse_args(argv)
    try:
        if args.command == 'prepare':
            result = prepare(args.source, args.edited)
        else:
            result = compare(args.source, args.edited, args.original_pdf, args.edited_pdf)
    except (ValueError, OSError, BadZipFile, etree.XMLSyntaxError, PdfiumError) as error:
        parser.error(str(error))
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))
    return 0 if result.get('passed', True) else 1


if __name__ == '__main__':
    raise SystemExit(main())
