"""Calibrate the native bibliography style from matching lines in the reference PDF."""
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
import unicodedata
import zipfile

from lxml import etree
from pdfminer.high_level import extract_pages
from pdfminer.layout import LAParams, LTChar, LTTextBoxHorizontal, LTTextLineHorizontal

from run_files import sha256

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
STYLE_PART = 'word/styles.xml'
ANCHOR = 24
DEFAULT_AFTER_TWIPS = 80  # Bundled style, retained when PDF gaps lack a global consensus.


def _key(text):
    return ''.join(c for c in unicodedata.normalize('NFKC', text).casefold() if c.isalnum())


def _anchors(entries):
    """Only a phrase unique to one entry can identify a line, even across columns."""
    index = {}
    for entry, text in enumerate(entries):
        for offset in range(len(text) - ANCHOR + 1):
            key = text[offset:offset + ANCHOR]
            if index.setdefault(key, entry) != entry:
                index[key] = None
    return index


@dataclass(frozen=True)
class _Line:
    entry: int
    size: float
    baseline: float


def _line_sample(line, index):
    text = _key(line.get_text())
    matches = {index.get(text[i:i + ANCHOR]) for i in range(len(text) - ANCHOR + 1)} - {None}
    if len(matches) != 1:
        return None
    chars = [item for item in line if isinstance(item, LTChar) and item.get_text().isalnum()]
    if not chars:
        return None
    return _Line(matches.pop(), median(c.size for c in chars),
                 median(c.matrix[5] for c in chars))


def _measure(pdf, entries):
    index = _anchors(entries)
    sizes, pitches, boundaries = {}, [], []
    paired = set()
    # PDFMiner's text-box grouping may depend on object identity. Disable
    # flow grouping and order lines ourselves, separately for each page.
    for page in extract_pages(pdf, laparams=LAParams(boxes_flow=None)):
        lines = [line for box in page if isinstance(box, LTTextBoxHorizontal)
                 for line in box if isinstance(line, LTTextLineHorizontal)]
        lines.sort(key=lambda line: (-line.y1, line.x0, -line.y0, line.x1, line.get_text()))
        # In two-column papers the adjacent line in reading order need not
        # be the next line by y. A hanging indent can shift x by up to 36pt.
        nearby = []
        for line in lines:
            current = _line_sample(line, index)
            nearby = [(x, top, sample) for x, top, sample in nearby if top - line.y1 <= 55]
            previous = next((sample for x, _, sample in reversed(nearby)
                             if abs(x - line.x0) <= 36), None)
            nearby.append((line.x0, line.y1, current))
            if current is None:
                continue
            sizes.setdefault(current.entry, []).append(current.size)
            if previous is None:
                continue
            distance = previous.baseline - current.baseline
            if previous.entry == current.entry:
                pitches.append(distance)
                paired.add(current.entry)
            elif current.entry == previous.entry + 1:
                boundaries.append(distance)
    result = {'entries': len(entries), 'matched_entries': len(sizes), 'line_pairs': len(pitches),
              'paired_entries': len(paired), 'adjacent_entries': len(boundaries)}
    if len(sizes) < max(5, len(entries) / 2) or len(pitches) < 5 or len(paired) < 3 or len(boundaries) < 3:
        return result
    # A phrase repeated elsewhere (e.g. the title in a literature review)
    # must not allow the body font to override the bibliography style.
    if any(max(group) - min(group) > 0.5 for group in sizes.values()):
        return result
    # One vote per entry prevents a single long citation dominating the font size.
    half_points, votes = Counter(round(2 * median(group)) for group in sizes.values()).most_common(1)[0]
    pitch = median(pitches)
    if (votes < 0.9 * len(sizes) or not 12 <= half_points <= 28
            or not half_points / 2 <= pitch <= 0.85 * half_points
            or sum(abs(n - pitch) <= 0.3 for n in pitches) < 0.8 * len(pitches)):
        return result
    result.update(half_points=half_points, line_twips=round(20 * pitch))
    if len(boundaries) >= 5:
        gap = median(boundaries) - pitch
        if -0.3 <= gap <= pitch and sum(abs(n - pitch - gap) <= 0.3 for n in boundaries) >= 0.8 * len(boundaries):
            result['after_twips'] = max(0, round(20 * gap))
    return result


def _style_update(archive, pdf):
    parser = etree.XMLParser(resolve_entities=False, no_network=True)
    document = etree.fromstring(archive.read('word/document.xml'), parser)
    entries = document.xpath('//w:sdt[w:sdtPr/w:tag/@w:val="tex2word:bibliography"]/w:sdtContent/'
                             'w:p[w:pPr/w:pStyle/@w:val="Bibliography"]', namespaces={'w': W[1:-1]})
    if len(entries) < 5 or STYLE_PART not in archive.namelist():
        return {'status': 'skipped', 'reason': 'insufficient native bibliography entries'}, None
    styles = etree.fromstring(archive.read(STYLE_PART), parser)
    style = styles.find(f'{W}style[@{W}styleId="Bibliography"]')
    spacing = style.find(f'{W}pPr/{W}spacing') if style is not None else None
    # Only the bundled Bibliography style may be adapted. Never replace
    # explicit run sizes or apply inferred spacing to unrelated paragraphs.
    uses = document.findall(f'.//{W}pPr/{W}pStyle[@{W}val="Bibliography"]')
    parent = style.find(W + 'basedOn') if style is not None else None
    normal = styles.find(f'{W}style[@{W}styleId="Normal"]')
    if (spacing is None or parent is None or parent.get(W + 'val') != 'Normal'
            or normal is None or any(normal.find(W + prop) is not None for prop in ('rPr', 'pPr', 'basedOn'))
            or style.find(W + 'rPr') is not None or spacing.attrib != {W + 'after': str(DEFAULT_AFTER_TWIPS)}
            or len(uses) != len(entries)
            or any(node.tag in (W + 'sz', W + 'szCs', W + 'spacing') for p in entries for node in p.iter())):
        return {'status': 'skipped', 'reason': 'custom bibliography formatting'}, None
    texts = [_key(''.join(t.text or '' for t in p.iter(W + 't'))) for p in entries]
    try:
        measured = _measure(pdf, texts)
    except Exception as error:
        # Malformed PDF resources may raise ordinary KeyError/TypeError too.
        # This optional measurement must never hide package or write failures.
        return {'status': 'skipped', 'reason': f'cannot measure PDF: {type(error).__name__}'}, None
    if 'line_twips' not in measured:
        return {'status': 'skipped', 'reason': 'insufficient uniform PDF evidence', **measured}, None
    spacing.set(W + 'line', str(measured['line_twips']))
    spacing.set(W + 'lineRule', 'atLeast')
    if 'after_twips' in measured:
        spacing.set(W + 'after', str(measured['after_twips']))
    properties = etree.SubElement(style, W + 'rPr')
    for size in ('sz', 'szCs'):
        etree.SubElement(properties, W + size, {W + 'val': str(measured['half_points'])})
    xml = etree.tostring(styles, encoding='UTF-8', xml_declaration=True, standalone=True)
    return {'status': 'applied', **measured}, xml


def calibrate_bibliography(docx: Path, pdf: Path):
    """Keep all story XML byte-for-byte. The staged native package is replaced atomically."""
    with TemporaryDirectory(dir=docx.parent) as directory:
        candidate = Path(directory) / docx.name
        with zipfile.ZipFile(docx) as original:
            record, styles = _style_update(original, pdf)
            if styles is None:
                return record
            record['unadjusted_docx_sha256'] = sha256(docx)
            with zipfile.ZipFile(candidate, 'w') as output:
                for part in original.infolist():
                    output.writestr(part, styles if part.filename == STYLE_PART else original.read(part))
        candidate.replace(docx)
    return record
