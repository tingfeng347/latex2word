"""Recover one shared, editable decimal PAGE story from PDF margin glyphs.

The PDF supplies evidence, never static copies of the displayed numbers. Keep
section carriers, margins and column state intact. A successful edit does not
imply that an export matches the PDF or qualifies for dynamic text deductions.
"""
from dataclasses import dataclass
from math import isfinite
import posixpath
import re
from statistics import median
from urllib.parse import unquote

from lxml import etree

from docx_page_fields import R, W, _field_codes

M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
PKG = '{http://schemas.openxmlformats.org/package/2006/relationships}'
CT = '{http://schemas.openxmlformats.org/package/2006/content-types}'
DOCUMENT = 'word/document.xml'
RELS = 'word/_rels/document.xml.rels'
TYPES = '[Content_Types].xml'
_SIDES = ('header', 'footer')
_PAGE = re.compile(r'^\s*(?:PAGE|NUMPAGES|SECTIONPAGES)\b', re.I)
_MANUAL = re.compile(r'[-–—(\[]?\s*(?:page\s*|第\s*)?\d+(?:\s*(?:of|/)\s*\d+)?\s*页?\s*[-–—)\]]?', re.I)


def _root(data, tag):
    parser = etree.XMLParser(resolve_entities=False, load_dtd=False, no_network=True)
    root = etree.fromstring(data, parser)
    if root.tag != tag or root.getroottree().docinfo.doctype:
        raise ValueError('unsupported Word part')
    return root


def _check_story(root):
    # Use the verifier's field stack: PAGE may span runs. PAGEREF and REF PAGE
    # are references and must not be treated as manual page numbering.
    codes = _field_codes(root)
    if not codes:  # Also guard an orphan instruction in an incomplete document.
        codes = [node.text or '' for node in root.iter(W + 'instrText')]
    if any(_PAGE.match(code) for code in codes) or root.find('.//' + W + 'pgNum') is not None:
        raise ValueError('existing page number field')


def _check_package(parts, doc, rels, types):
    if any(re.match(r'word/(header|footer)[^/]*\.xml$', n, re.I) for n in parts):
        raise ValueError('existing header or footer part')
    for item in types:
        if (item.get('ContentType', '').endswith(('.header+xml', '.footer+xml'))
                or re.match(r'/word/(header|footer)[^/]*\.xml$', item.get('PartName', ''), re.I)):
            raise ValueError('reserved header or footer content type')
    stories = {f'word/{kind}.xml': kind for kind in ('settings', 'footnotes', 'endnotes')
               if f'word/{kind}.xml' in parts}
    ids = set()
    for rel in rels:
        if not rel.get('Id') or rel.get('Id') in ids:
            raise ValueError('invalid or ambiguous document relationship')
        ids.add(rel.get('Id'))
        kind = rel.get('Type', '').rsplit('/', 1)[-1]
        target = posixpath.normpath(posixpath.join('/word', unquote(rel.get('Target', '')))).lstrip('/')
        if kind in _SIDES or re.match(r'word/(header|footer)[^/]*\.xml$', target, re.I):
            raise ValueError('existing header or footer relationship')
        if kind in ('settings', 'footnotes', 'endnotes'):
            if rel.get('TargetMode') == 'External' or target not in parts:
                raise ValueError('missing or external settings or notes')
            stories[target] = kind
    for name, kind in stories.items():
        root = _root(parts[name], W + kind)
        if kind == 'settings':
            for node in root.iter(W + 'evenAndOddHeaders', W + 'mirrorMargins'):
                if node.get(W + 'val', '1').lower() not in ('false', 'off', '0'):
                    raise ValueError('mirrored or even/odd layout')
        else:
            _check_story(root)
    _check_story(doc)
    guarded = ('headerReference', 'footerReference', 'pgNumType', 'titlePg', 'sectPrChange')
    if next(doc.iter(*(W + t for t in guarded)), None) is not None:
        raise ValueError('existing or tracked section numbering or running matter')
    for p in doc.iter(W + 'p'):
        if next(p.iterancestors(W + 'tc'), None) is not None:
            continue
        text = ''.join(t.text or '' for t in p.iter(W + 't')).strip()
        # Formula numbers, reference caches and numeric table cells are not
        # manual folios. In particular, w:t excludes the adjacent OMML.
        if _MANUAL.fullmatch(text) and next(p.iter(M + 'oMath', W + 'instrText', W + 'fldSimple'), None) is None:
            raise ValueError('possible manual page number in body')
    # Avoid accidentally resolving a pre-existing dangling reference.
    return ids | {node.get(R + 'id') for node in doc.iter() if R + 'id' in node.attrib}


@dataclass(frozen=True)
class _Geometry:
    width: float
    height: float
    left: float
    right: float
    top: float
    bottom: float
    header: float
    footer: float


def _sections(doc):
    body = doc.find(W + 'body')
    sections = doc.findall('.//' + W + 'sectPr')
    if (body is None or not len(body) or body[-1].tag != W + 'sectPr'
            or sections != body.findall(f'{W}p/{W}pPr/{W}sectPr') + [body[-1]]):
        raise ValueError('expected main-flow sections and one final section')
    layouts = set()
    for section in sections:
        start = section.find(W + 'type')
        if (len(section.findall(W + 'pgSz')) != 1 or len(section.findall(W + 'pgMar')) != 1
                or (start is not None and start.get(W + 'val') not in ('continuous', 'nextPage'))
                or section.find(W + 'bidi') is not None):
            raise ValueError('unsupported section geometry or start')
        paper, margin = section.find(W + 'pgSz'), section.find(W + 'pgMar')
        layout = _Geometry(*(int(paper.attrib[W + k]) / 20 for k in ('w', 'h')),
                           *(int(margin.attrib[W + k]) / 20 for k in ('left', 'right', 'top', 'bottom')),
                           *(int(margin.get(W + k, '720')) / 20 for k in _SIDES))
        if (int(margin.get(W + 'gutter', '0')) or min(layout.left, layout.right, layout.top, layout.bottom) < 0
                or layout.left + layout.right >= layout.width or layout.top + layout.bottom >= layout.height):
            raise ValueError('unsupported margins')
        layouts.add(layout)
    if len(layouts) != 1:
        raise ValueError('different section geometries')
    return sections, layouts.pop()


def _family(face):
    # PDF subset / PostScript names are not necessarily usable Word families.
    # Termes, Nimbus Roman and Times have compatible tabular decimal advances.
    if re.fullmatch(r'CMR\d+|CMUSerif-Roman', face):
        return 'CMU Serif'
    if re.fullmatch(r'LMRoman\d+-Regular', face):
        return 'Latin Modern Roman'
    if re.fullmatch(r'TeXGyreTermesX?-Regular|NimbusRom(?:an-Regular|No9L-Regu)|Times-Roman|TimesNewRomanPSMT', face):
        return 'Times New Roman'
    return {'ArialMT': 'Arial', 'Helvetica': 'Helvetica', 'Calibri': 'Calibri',
            'LinLibertineT': 'Linux Libertine O', 'LibertinusSerif-Regular': 'Libertinus Serif'}.get(face)


def _candidate(chars, side, geo):
    # Take the whole outer band, not just numeric tokens. This excludes page
    # counts, dates, running text, and equation numbers inside the body.
    header = side == 'header'
    if header:
        limit = min(geo.top - 2, geo.height * .12)
        row = [c for c in chars if c['bottom'] < limit]
    else:
        limit = geo.height - min(geo.bottom - 2, geo.height * .12)
        row = [c for c in chars if c['top'] > limit]
    if not row:
        return None
    row.sort(key=lambda c: c['x0'])
    text = ''.join(c['text'] for c in row)
    if not text.isdecimal():
        return None
    if not re.fullmatch('[1-9][0-9]{0,4}', text) or len(text) != len(row):
        raise ValueError('unsupported numeric label in the margin')
    size = float(row[0]['size'])
    faces = {re.sub(r'^[A-Z]{6}\+', '', c['fontname']) for c in row}
    if (not 4 <= size <= 24 or len(faces) != 1
            or any(not c.get('upright', True) or not abs(c['size'] - size) <= .1
                   or not .2 * size <= c['x1'] - c['x0'] <= size
                   or not abs(c['bottom'] - c['top'] - size) <= .5 for c in row)
            or any(abs(b['x0'] - a['x1']) > .15 * size for a, b in zip(row, row[1:]))):
        raise ValueError('unsupported or disjoint numeric glyphs')
    x0, x1 = float(row[0]['x0']), float(row[-1]['x1'])
    top, bottom = min(float(c['top']) for c in row), max(float(c['bottom']) for c in row)
    if header:
        gap = min((c['top'] for c in chars if c['bottom'] >= limit), default=geo.height) - bottom
    else:
        gap = top - max((c['bottom'] for c in chars if c['top'] <= limit), default=0)
    if gap < size / 2 or bottom - top > size + .6:
        raise ValueError('numeric row is not isolated')
    offsets = dict(center=(x0 + x1 - geo.left - geo.width + geo.right) / 2,
                   left=x0 - geo.left, right=geo.width - geo.right - x1)
    align = min(offsets, key=lambda a: abs(offsets[a]))
    if abs(offsets[align]) > 1:
        raise ValueError('number not aligned to the section')
    return dict(value=int(text), story=side, align=align, face=faces.pop(), size_pt=size,
                distance_pt=top if header else geo.height - bottom, bbox_pt=[x0, top, x1, bottom])


def _measure(pages, geo, report):
    evidence = report['evidence'] = []
    first = []
    for index, page in enumerate(pages, 1):
        if (getattr(page, 'rotation', 0) or getattr(page, 'page_number', index) != index
                or not abs(page.width - geo.width) <= .05 or not abs(page.height - geo.height) <= .05
                or tuple(getattr(page, 'bbox', (0, 0))[:2]) != (0, 0)):
            raise ValueError(f'page {index}: unexpected paper, rotation or page order')
        chars = [c for c in page.chars if c['text'].strip()]
        if any(not isfinite(c['top']) or not isfinite(c['bottom']) or c['top'] > c['bottom'] for c in chars):
            raise ValueError('invalid PDF coordinates')
        candidates = [item for side in _SIDES if (item := _candidate(chars, side, geo))]
        if index == 1 and not candidates:
            first = chars
            continue
        if len(candidates) != 1:
            raise ValueError(f'page {index}: no unique standalone decimal folio')
        evidence.append(dict(page=index, **candidates[0]))
    if len(evidence) < 2:
        raise ValueError('need at least two consecutive visible page numbers')
    base = evidence[0]
    hidden = base['page'] == 2
    start = base['value'] - int(hidden)
    if start < 1 or any(e['value'] != start + e['page'] - 1 for e in evidence):
        raise ValueError('nonconsecutive or unsupported page numbering')
    if (any(e[k] != base[k] for k in ('story', 'align', 'face') for e in evidence)
            or any(abs(e['size_pt'] - base['size_pt']) > .2
                   or abs(e['distance_pt'] - base['distance_pt']) > 1 for e in evidence)):
        raise ValueError('inconsistent page number position or font')
    # A distinct first-page notice is fine, but do not infer omission from
    # mixed, roman, or otherwise unrecognized text on the expected line.
    y = sum(base['bbox_pt'][1::2]) / 2
    if any(abs((c['top'] + c['bottom']) / 2 - y) < base['size_pt'] * .8 for c in first):
        raise ValueError('ambiguous first-page text at expected folio position')
    story = base['story']
    family = _family(base['face'])
    if not family:
        raise ValueError('unknown page number font family')
    half = round(median(e['size_pt'] for e in evidence) * 2)
    distance = median(e['distance_pt'] for e in evidence)
    current = getattr(geo, story)
    available = geo.top if story == 'header' else geo.bottom
    if (min(current, distance) < 0 or max(current, distance) + 1.25 * half / 2 > available
            or (story == 'footer' and current - distance > half / 4)):
        raise ValueError('insufficient room within the unchanged margin')
    report.update(story=story, alignment=base['align'], first_page_hidden=hidden, start=start,
                  cache=base['value'], font=family, reference_font=base['face'], half_points=half,
                  distance_pt=distance, margin_distance_pt=current)


def _story(report, geo):
    header = report['story'] == 'header'
    root = etree.Element(W + ('hdr' if header else 'ftr'), nsmap={'w': W[1:-1]})
    paragraph = etree.SubElement(root, W + 'p')
    props = etree.SubElement(paragraph, W + 'pPr')
    delta = report['distance_pt'] - report['margin_distance_pt']
    # Preserve the verifier's plain centered footer where the native distance
    # already fits. For other layouts adjust just this paragraph/run, never pgMar.
    plain = (not header and report['alignment'] == 'center' and not report['first_page_hidden']
             and abs(delta) <= report['half_points'] / 4)
    if header and delta < -1:
        # A negative paragraph space cannot reach above the existing header.
        # Position the editable header paragraph itself relative to the page.
        # A trailing empty anchor keeps importers from flattening its frame.
        width = round((geo.width - geo.left - geo.right) * 20)
        etree.SubElement(props, W + 'framePr', {
            W + 'w': str(width), W + 'wrap': 'none', W + 'hAnchor': 'margin', W + 'x': '0',
            W + 'vAnchor': 'page', W + 'y': str(round(report['distance_pt'] * 20))})
        etree.SubElement(props, W + 'spacing', {W + 'line': str(report['half_points'] * 10),
                         W + 'lineRule': 'exact', W + 'before': '0', W + 'after': '0'})
        anchor = etree.SubElement(etree.SubElement(root, W + 'p'), W + 'pPr')
        etree.SubElement(anchor, W + 'spacing', {W + 'line': '20', W + 'lineRule': 'exact',
                                                 W + 'before': '0', W + 'after': '0'})
    elif not plain:
        spacing = etree.SubElement(props, W + 'spacing', {W + 'before': '0', W + 'after': '0'})
        if delta > 0:
            spacing.set(W + ('before' if header else 'after'), str(round(delta * 20)))
    etree.SubElement(props, W + 'jc', {W + 'val': report['alignment']})
    for tag, value in [('fldChar', 'begin'), ('instrText', ' PAGE '), ('fldChar', 'separate'),
                       ('t', str(report['cache'])), ('fldChar', 'end')]:
        run = etree.SubElement(paragraph, W + 'r')
        style = etree.SubElement(run, W + 'rPr')
        etree.SubElement(style, W + 'rFonts', {W + 'ascii': report['font'], W + 'hAnsi': report['font']})
        for size in ('sz', 'szCs'):
            etree.SubElement(style, W + size, {W + 'val': str(report['half_points'])})
        node = etree.SubElement(run, W + tag)
        if tag == 'fldChar':
            node.set(W + 'fldCharType', value)
        else:
            node.text = value
            if tag == 'instrText':
                node.set('{http://www.w3.org/XML/1998/namespace}space', 'preserve')
    return root


def _insert(section, node, following):
    later = {W + tag for tag in following}
    section.insert(next((i for i, n in enumerate(section) if n.tag in later), len(section)), node)


def _wire(sections, rels, types, ids, report):
    side = report['story']
    target = f'{side}1.xml'
    rid = 'rIdFolio'
    while rid in ids:
        rid += '_'
    etree.SubElement(rels, PKG + 'Relationship', Id=rid, Type=R[1:-1] + '/' + side, Target=target)
    etree.SubElement(types, CT + 'Override', PartName='/word/' + target,
                     ContentType=f'application/vnd.openxmlformats-officedocument.wordprocessingml.{side}+xml')
    for section in sections:
        section.insert(0, etree.Element(W + side + 'Reference', {W + 'type': 'default', R + 'id': rid}))
    tail = ('textDirection', 'bidi', 'rtlGutter', 'docGrid', 'printerSettings', 'sectPrChange')
    if report['start'] != 1:
        pgnum = etree.Element(W + 'pgNumType', {W + 'fmt': 'decimal', W + 'start': str(report['start'])})
        _insert(sections[0], pgnum, ('cols', 'formProt', 'vAlign', 'noEndnote', 'titlePg') + tail)
    if report['first_page_hidden']:
        # No previous first story can be inherited in section one. Later
        # continuous sections must not each suppress their own first page.
        _insert(sections[0], etree.Element(W + 'titlePg'), tail)
    report.update(part='word/' + target, relationship_id=rid, section_count=len(sections))


def apply(parts: dict[str, bytes], pages) -> dict:
    """Modify only a supported package, leave the caller's PDF open on every path."""
    report = dict(status='skipped', layout_verified=False)
    try:
        doc = _root(parts[DOCUMENT], W + 'document')
        types = _root(parts[TYPES], CT + 'Types')
        rels = (_root(parts[RELS], PKG + 'Relationships') if RELS in parts
                else etree.Element(PKG + 'Relationships', nsmap={None: PKG[1:-1]}))
        ids = _check_package(parts, doc, rels, types)
        sections, geo = _sections(doc)
        _measure(pages, geo, report)
        _wire(sections, rels, types, ids, report)
        updates = {DOCUMENT: doc, RELS: rels, TYPES: types, report['part']: _story(report, geo)}
        encoded = {name: etree.tostring(root, encoding='UTF-8', xml_declaration=True, standalone=True)
                   for name, root in updates.items()}
    except (ValueError, TypeError, KeyError, OverflowError, etree.XMLSyntaxError) as exc:
        report['reason'] = str(exc)
        return report
    parts.update(encoded)
    report.update(status='applied', changed_parts=sorted(encoded))
    return report
