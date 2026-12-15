"""Integrate PDF measurements without converting native content into a PDF overlay."""
from collections import Counter
from copy import copy, deepcopy
import json
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import zipfile

from lxml import etree
import pdfplumber

from run_files import file_info, sha256
from . import (native_blocks, native_body, native_columns, native_exhibits, native_faces, native_floats,
               native_folios, native_fonts, native_footnotes, native_front, native_headings,
               native_references, native_sidecars, native_tables, native_wrap)

DOCUMENT = 'word/document.xml'
STYLES = 'word/styles.xml'
W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
A = '{http://schemas.openxmlformats.org/drawingml/2006/main}'
# Measure before reordering. Body and front matter read the selected face.
PASSES = (('fonts', native_fonts.apply), ('body', native_body.apply),
          ('front', native_front.apply), ('headings', native_headings.apply),
          ('blocks', native_blocks.apply), ('references', native_references.apply),
          ('tables', native_tables.apply), ('faces', native_faces.apply),
          ('columns', native_columns.apply), ('floats', native_floats.apply),
          ('exhibits', native_exhibits.apply), ('wrap', native_wrap.apply),
          ('sidecars', native_sidecars.apply))


def _invariants(document):
    """Keep source objects and text, permitting only verified field cache changes.

    Keep the nodes themselves as keys so equal-looking numeric cells or repeated
    words cannot be substituted for each other when whole floats change order.
    """
    fixed = (M + 'oMath', M + 't', A + 'blip', *(W + tag for tag in (
        'p', 'tbl', 'tr', 'tc', 'drawing', 'hyperlink', 'instrText', 'fldChar',
        'bookmarkStart', 'bookmarkEnd', 'footnoteReference', 'endnoteReference',
        'sectPr', 'txbxContent', 'framePr', 'br', 'fldSimple')))
    nodes = {n: (n.text, tuple(n.items())) for n in document.iter(*fixed)}
    texts = {n: n.text for n in document.iter(W + 't')}
    return nodes, texts


def _check_sidecars(original, candidate, report):
    """Unpacking each new one-cell layout table must recover the same story."""
    plain = deepcopy(candidate)
    body = plain.find(W + 'body')
    carriers = body.findall(f'{W}tbl/{W}tblPr/{W}tblCaption[@{W}val="tex2word:sidecar"]/../..')
    if not carriers or len(carriers) != report.get('added_tables'):
        raise ValueError('missing or ambiguous layout table')
    for table in carriers:
        rows = table.findall(W + 'tr')
        cells = table.findall(f'{W}tr/{W}tc')
        if (len(rows) != 1 or len(cells) != 1 or table.find(f'{W}tblPr/{W}tblpPr') is None):
            raise ValueError('invalid layout table')
        payload = [node for node in cells[0] if node.tag != W + 'tcPr']
        if [node.tag for node in payload] not in ([W + 'tbl', W + 'p'], [W + 'sdt']):
            raise ValueError('invalid layout payload')
        for node in payload:
            table.addprevious(node)
        body.remove(table)
    if _xml(plain) != _xml(original):
        raise ValueError('sidecar changed source content or order')


def _check(before, document, name, report):
    objects, texts = before
    after, current = _invariants(document)
    if name == 'sidecars':
        added = after.keys() - objects.keys()
        if Counter(n.tag for n in added) != Counter({W + tag: report['added_tables'] for tag in ('tbl', 'tr', 'tc')}):
            raise ValueError('unexpected objects inside layout table')
        for node in added:
            del after[node]
    if objects != after or not texts.keys() <= current.keys():
        raise ValueError('native objects removed, added or rewritten')
    updates = Counter()
    for node, value in current.items():
        if node not in texts:
            # A run-in heading can acquire a tagged layout space outside its bookmark.
            control = next(node.iterancestors(W + 'sdt'), None)
            tag = control.find(f'{W}sdtPr/{W}tag') if control is not None else None
            if (name == 'headings' and tag is not None and tag.get(W + 'val') == 'tex2word:run-in-gap'
                    and value in (' ', '\u2002', '\u2003')):
                continue
            raise ValueError('unexpected inserted text')
        if texts[node] == value:
            continue
        if name == 'floats' and (value or '').isdecimal() and (texts[node] or '').isdecimal():
            run = node.getparent().getprevious()
            code_run = run.getprevious() if run is not None else None
            code = code_run.find(W + 'instrText') if code_run is not None else None
            if (code is not None and (code.text or '').strip()
                    and native_floats._cache(code, value) is node):
                updates[code.text.split()[0].lower()] += 1
                continue
        raise ValueError('unexpected text change')
    if updates != Counter({k: report.get(k + '_updated', 0) for k in ('seq', 'ref')}):
        raise ValueError('mismatched field updates')


def _xml(root):
    return etree.tostring(root, encoding='UTF-8', xml_declaration=True, standalone=True)


def _measure(document, styles, pages, font_overrides):
    steps = {}
    for name, apply in PASSES:
        if font_overrides and name in ('fonts', 'blocks', 'references', 'faces'):
            steps[name] = {'status': 'skipped', 'reason': 'explicit font override'}
            continue
        # A skipped measurement, including a late mismatch, must leak no edits.
        doc, sty = deepcopy(document), deepcopy(styles)
        before = _invariants(doc)
        if apply is native_body.apply:
            result = apply(doc, sty, pages, fonts=steps.get('fonts'))
        else:
            result = apply(doc, sty, pages)
        json.dumps(result, allow_nan=False)
        if result['status'] == 'applied':
            _check(before, doc, name, result)
            if name == 'sidecars':
                _check_sidecars(document, doc, result)
            document, styles = doc, sty
        elif result['status'] != 'skipped':
            raise ValueError(f'unexpected outcome from native {name}')
        steps[name] = result
    return document, styles, steps


def _compatibility(settings, steps):
    """Prefer modern floating-table layout only on the writer's default settings.

    Leaving the native compatibility mode implicit can make WPS paginate a
    measured document differently for the editor and PDF export. Never replace
    a document's explicit compatibility policy or other custom settings.
    """
    if not settings or not (steps.get('sidecars', {}).get('added_tables')
                            or steps.get('references', {}).get('line_rule') == 'exact'):
        return None
    root = etree.fromstring(settings, etree.XMLParser(resolve_entities=False, no_network=True))
    compat = root.find(W + 'compat')
    if (root.tag != W + 'settings' or len(root.findall(W + 'compat')) != 1 or compat.attrib
            or len(compat) != 1 or compat[0].tag != W + 'doNotExpandShiftReturn'
            or compat[0].attrib or len(compat[0])):
        steps['compatibility'] = {'status': 'skipped', 'reason': 'custom compatibility settings'}
        return None
    etree.SubElement(compat, W + 'compatSetting', {
        W + 'name': 'compatibilityMode', W + 'uri': 'http://schemas.microsoft.com/office/word', W + 'val': '15'})
    steps['compatibility'] = {'status': 'applied', 'compatibility_mode': 15}
    return _xml(root)


def _part_edits(archive, roots, document, styles, pages, steps):
    changed = {part: _xml(new) for part, old, new in zip((DOCUMENT, STYLES), roots, (document, styles))
               if _xml(old) != _xml(new)}
    # Bind a single PAGE story last. Load XML only, retaining all other names
    # for collision checks without duplicating the media in memory.
    parts = {name: archive.read(name) if name.endswith(('.xml', '.rels')) else b''
             for name in archive.namelist()}
    if 'word/footnotes.xml' in parts:
        parser = etree.XMLParser(resolve_entities=False, no_network=True)
        notes = etree.fromstring(parts['word/footnotes.xml'], parser)
        steps['footnotes'] = native_footnotes.apply(notes, document, styles, pages)
        if steps['footnotes']['status'] == 'applied':
            changed['word/footnotes.xml'] = _xml(notes)
    settings = _compatibility(parts.get('word/settings.xml'), steps)
    if settings is not None:
        changed['word/settings.xml'] = settings
    parts.update(changed)
    folios = steps['folios'] = native_folios.apply(parts, pages)
    if folios['status'] == 'applied':
        expected = {DOCUMENT, native_folios.TYPES, native_folios.RELS, folios['part']}
        if (folios['part'] not in ('word/header1.xml', 'word/footer1.xml')
                or folios['part'] in archive.namelist() or set(folios['changed_parts']) != expected):
            raise ValueError('unexpected page number package changes')
        changed.update({name: parts[name] for name in expected})
    return changed


def calibrate_layout(docx: Path, pdf: Path, *, font_overrides=None):
    """Publish a checked candidate atomically and retain the pre-layout package."""
    digest = sha256(pdf)
    record = {'status': 'skipped', 'reference_sha256': digest, 'layout_verified': False}
    parser = etree.XMLParser(resolve_entities=False, load_dtd=False, no_network=True)
    with TemporaryDirectory(dir=docx.parent) as directory:
        candidate = Path(directory) / docx.name
        with zipfile.ZipFile(docx) as archive:
            if STYLES not in archive.namelist():
                return {**record, 'reason': 'no native styles part'}
            if len(set(archive.namelist())) != len(archive.namelist()):
                raise ValueError('duplicate native package part')
            roots = [etree.fromstring(archive.read(name), parser) for name in (DOCUMENT, STYLES)]
            try:
                with pdfplumber.open(pdf) as reference:
                    document, styles, steps = _measure(*roots, reference.pages, font_overrides)
                    changed = _part_edits(archive, roots, document, styles, reference.pages, steps)
            except pdfplumber.utils.exceptions.PdfminerException as exc:
                return {**record, 'reason': f'unavailable reference layout: {type(exc).__name__}'}
            record['steps'] = steps
            if sha256(pdf) != digest:
                raise ValueError('reference changed while measuring native layout')
            if not changed:
                return {**record, 'reason': 'no supported layout changes'}
            with zipfile.ZipFile(candidate, 'w') as output:
                output.comment = archive.comment
                for part in archive.infolist():
                    data = changed[part.filename] if part.filename in changed else archive.read(part)
                    output.writestr(copy(part), data)
                for name in sorted(changed.keys() - set(archive.namelist())):
                    output.writestr(zipfile.ZipInfo(name), changed[name], compress_type=zipfile.ZIP_DEFLATED)
        original = docx.with_name('native-before-layout.docx')
        with original.open('xb') as target, docx.open('rb') as source:
            shutil.copyfileobj(source, target)
        record.update(status='applied', baseline=file_info(original), changed_parts=sorted(changed))
        candidate.replace(docx)
    return record
