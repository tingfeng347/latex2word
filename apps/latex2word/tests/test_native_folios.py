"""Regression tests for binding a single, evidence-backed native PAGE story."""
from io import BytesIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from zipfile import ZipFile

from lxml import etree
import pdfplumber

from docx_page_fields import page_footer_binding, verify_page_fields
from pipeline.native_folios import apply
from verify_pdf_replica import docx_structure

from .test_docx_page_fields import searchable_pdf

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
R = '{http://schemas.openxmlformats.org/officeDocument/2006/relationships}'
PKG = '{http://schemas.openxmlformats.org/package/2006/relationships}'
CT = '{http://schemas.openxmlformats.org/package/2006/content-types}'
DOC = 'word/document.xml'
RELS = 'word/_rels/document.xml.rels'
TYPES = '[Content_Types].xml'


def package(count=1, *, extra='', content='', rels='', settings=''):
    sect = ('<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>'
            f'{extra}<w:cols w:num="2" w:space="360"/><w:docGrid w:linePitch="200"/></w:sectPr>')
    sections = f'<w:p><w:pPr>{sect}</w:pPr></w:p>' * (count - 1) + sect
    return {
        DOC: (f'<w:document xmlns:w="{W[1:-1]}" xmlns:r="{R[1:-1]}"><w:body>'
              f'<w:p><w:r><w:t>A</w:t></w:r></w:p>{content}{sections}</w:body></w:document>').encode(),
        RELS: (f'<Relationships xmlns="{PKG[1:-1]}">{rels}</Relationships>').encode(),
        TYPES: (f'<Types xmlns="{CT[1:-1]}"><Default Extension="xml" ContentType="application/xml"/>'
                '</Types>').encode(),
        'word/tex2word/manifest.json': b'{"generated":{}}',
        'word/settings.xml': f'<w:settings xmlns:w="{W[1:-1]}">{settings}</w:settings>'.encode(),
    }


def glyphs(value, edge='footer', align='center', face='ABCDEF+CMR10', size=9.96):
    width = len(value) * size / 2
    x = {'left': 72, 'center': 306 - width / 2, 'right': 540 - width}[align]
    top = 28 if edge == 'header' else 753 - size
    return [dict(text=t, x0=x + i * size / 2, x1=x + (i + 1) * size / 2, top=top,
                 bottom=top + size, size=size, upright=True, fontname=face) for i, t in enumerate(value)]


def pages(values=('1', '2', '3'), **kwargs):
    body = dict(text='A', x0=72, x1=78, top=100, bottom=110, size=10, fontname='Helvetica')
    return [SimpleNamespace(page_number=i, width=612, height=792, chars=[body.copy(), *glyphs(t, **kwargs)])
            for i, t in enumerate(values, 1)]


def zipped(parts):
    stream = BytesIO()
    with ZipFile(stream, 'w') as archive:
        for name, value in parts.items():
            archive.writestr(name, value)
    return stream


class NativeFoliosTests(unittest.TestCase):
    def skipped(self, parts, pdf):
        before = parts.copy()
        report = apply(parts, pdf)
        self.assertEqual(report['status'], 'skipped', report)
        self.assertTrue(report['reason'])
        json.dumps(report, allow_nan=False)
        self.assertEqual(parts, before)

    def check_story(self, parts, pdf, story, align, cache, *, hidden=False, start=1):
        before = parts.copy()
        report = apply(parts, pdf)
        self.assertEqual(report['status'], 'applied', report)
        self.assertFalse(report['layout_verified'])
        json.dumps(report, allow_nan=False)
        refs = etree.fromstring(parts[DOC])
        sections = refs.findall('.//' + W + 'sectPr')
        ids = set()
        for i, section in enumerate(sections):
            self.assertEqual(section[0].tag, W + story + 'Reference')
            self.assertEqual(section[0].get(W + 'type'), 'default')
            ids.add(section[0].get(R + 'id'))
            section.remove(section[0])
            title = section.find(W + 'titlePg')
            self.assertEqual(title is not None, hidden and i == 0)
            if title is not None:
                self.assertLess(section.index(section.find(W + 'cols')), section.index(title))
                if section.find(W + 'docGrid') is not None:
                    self.assertLess(section.index(title), section.index(section.find(W + 'docGrid')))
                section.remove(title)
            number = section.find(W + 'pgNumType')
            self.assertEqual(number is not None, start != 1 and i == 0)
            if number is not None:
                self.assertEqual(number.get(W + 'start'), str(start))
                self.assertLess(section.index(number), section.index(section.find(W + 'cols')))
                section.remove(number)
        # Even pre-existing header/footer distances, column carriers and body fields survive.
        self.assertEqual(etree.tostring(refs), etree.tostring(etree.fromstring(before[DOC])))
        self.assertEqual(len(ids), 1)
        rid = ids.pop()
        rel = etree.fromstring(parts[RELS]).findall(f'{PKG}Relationship[@Id="{rid}"]')
        self.assertEqual(len(rel), 1)
        self.assertEqual(rel[0].get('Type'), R[1:-1] + '/' + story)
        part = 'word/' + rel[0].get('Target')
        self.assertEqual({n for n in parts if parts[n] != before.get(n)}, {part, DOC, RELS, TYPES})
        override = etree.fromstring(parts[TYPES]).find(f'{CT}Override[@PartName="/{part}"]')
        self.assertEqual(override.get('ContentType'),
                         f'application/vnd.openxmlformats-officedocument.wordprocessingml.{story}+xml')
        field = etree.fromstring(parts[part])
        self.assertEqual(field.tag, W + ('hdr' if story == 'header' else 'ftr'))
        self.assertEqual(field.find('.//' + W + 'jc').get(W + 'val'), align)
        self.assertEqual([n.text.strip() for n in field.iter(W + 'instrText')], ['PAGE'])
        self.assertEqual([n.get(W + 'fldCharType') for n in field.iter(W + 'fldChar')],
                         ['begin', 'separate', 'end'])
        self.assertEqual([n.text for n in field.iter(W + 't')], [cache])
        self.skipped(parts, pdf)
        return field

    def test_first_page_notice_then_decimal_footer_across_ten(self):
        pdf = pages([''] + list(map(str, range(2, 13))), face='WYABCD+TeXGyreTermesX-Regular')
        pdf[0].chars += glyphs('38th Conference 2024', align='left', size=9)
        for c in pdf[0].chars[1:]:
            c['top'] -= 11
            c['bottom'] -= 11
        field = self.check_story(package(), pdf, 'footer', 'center', '2', hidden=True)
        self.assertEqual(field.find('.//' + W + 'sz').get(W + 'val'), '20')
        self.assertEqual(field.find('.//' + W + 'rFonts').get(W + 'ascii'), 'Times New Roman')
        self.assertEqual(field.find('.//' + W + 'spacing').get(W + 'after'), '60')

    def test_right_header_first_page_blank_and_continuous_sections(self):
        pdf = pages(['', '2', '3', '4'], edge='header', align='right')
        pdf[2].chars[-1]['fontname'] = 'ZYXWVU+CMR10'
        parts = package(6, content='<w:p><w:fldSimple w:instr=" PAGEREF target "/></w:p>'
                        '<w:tbl><w:tr><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>')
        field = self.check_story(parts, pdf, 'header', 'right', '2', hidden=True)
        self.assertEqual(field.find('.//' + W + 'rFonts').get(W + 'hAnsi'), 'CMU Serif')
        frame = field.find('.//' + W + 'framePr')
        self.assertEqual(frame.get(W + 'y'), '560')
        self.assertEqual(frame.get(W + 'vAnchor'), 'page')
        self.assertEqual(len(list(field.iter(W + 't'))), 1)
        self.assertNotIn(b'framePr', parts[DOC])

    def test_ordinary_header_uses_only_paragraph_space(self):
        parts = package()
        parts[DOC] = parts[DOC].replace(b'<w:pgMar ', b'<w:pgMar w:header="480" ')
        field = self.check_story(parts, pages(edge='header'), 'header', 'center', '1')
        self.assertIsNone(field.find('.//' + W + 'framePr'))
        self.assertEqual(field.find('.//' + W + 'spacing').get(W + 'before'), '80')

    def test_omml_equation_labels_and_reference_caches_are_not_manual_numbers(self):
        parts = package(content=(
            '<w:p xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">'
            '<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t>(1)</w:t></w:r></w:p>'
            '<w:p><w:fldSimple w:instr=" REF PAGE "><w:r><w:t>5</w:t></w:r></w:fldSimple></w:p>'))
        self.check_story(parts, pages(), 'footer', 'center', '1')

    def test_nondefault_start_only_on_first_section_and_existing_ids(self):
        parts = package(2, rels='<Relationship Id="rIdFolio" Type="unrelated" Target="media/a.png"/>')
        pdf = pages(['', '10', '11'], align='left', size=11.5)
        field = self.check_story(parts, pdf, 'footer', 'left', '10', start=9, hidden=True)
        self.assertEqual(field.find('.//' + W + 'sz').get(W + 'val'), '23')
        self.assertEqual(etree.fromstring(parts[RELS])[0].get('Target'), 'media/a.png')

    def test_real_pdf_and_supported_verifier_path(self):
        parts = package(2)
        del parts[RELS]
        parts[DOC] = parts[DOC].replace(b'<w:docGrid w:linePitch="200"/>', b'')
        with TemporaryDirectory() as directory:
            source, target = Path(directory) / 'ref.pdf', Path(directory) / 'target.pdf'
            searchable_pdf(source, ['9', '10', '11'])
            searchable_pdf(target, ['9', '10', '11'])
            with pdfplumber.open(source) as pdf:
                self.check_story(parts, pdf.pages, 'footer', 'center', '9', start=9)
                self.assertFalse(pdf.stream.closed)
                self.assertEqual(pdf.pages[2].chars[-1]['text'], '1')
            data = zipped(parts)
            binding = page_footer_binding(data)
            self.assertEqual(binding['section_count'], 2)
            self.assertEqual(binding['start'], 9)
            report, digits, cache = verify_page_fields(data, source, target)
            self.assertTrue(report['passed'] and report['deductions_applied'], report)
            self.assertEqual(sum(digits.values()), 5)
            self.assertEqual(dict(cache), {'9': 1})
            structure = docx_structure(data, [[612, 792]] * 3, native_semantic_text=True)
            self.assertTrue(structure['cross_references']['passed'])
            self.assertEqual(structure['native_text_counts'], {'A': 1, '9': 1})

    def test_unsupported_proof_stays_visible_without_text_deductions(self):
        for story in ('header', 'footer'):
            parts = package()
            parts[DOC] = parts[DOC].replace(b'<w:docGrid w:linePitch="200"/>', b'')
            self.check_story(parts, pages(['', '2', '3'], edge=story), story, 'center', '2', hidden=True)
            report, digits, cache = verify_page_fields(zipped(parts), None, None)
            self.assertTrue(report['applicable'])
            self.assertFalse(report['passed'] or report['deductions_applied'] or digits or cache)

    def test_missing_mixed_or_discontinuous_evidence_is_not_repaired(self):
        for values in [[], ['1'], ['', '2'], ['1', '', '3'], ['1', '2', ''], ['1', '2', '4'],
                       ['9', '2', '3'], ['1', '1', '1'], ['01', '02', '03'], ['I', 'II', 'III'],
                       ['Page 1', 'Page 2', 'Page 3'], ['i', '2', '3'], ['Page 1', '2', '3'],
                       ['', 'Conference 2024', 'Conference 2025']]:
            with self.subTest(values=values):
                self.skipped(package(), pages(values))

    def test_reject_ambiguous_glyphs_or_geometry_on_any_page(self):
        for change in [dict(top=680, bottom=690), dict(top=736), dict(size=12), dict(upright=False),
                       dict(x0=100, x1=105), dict(fontname='Other'), dict(top=float('nan'))]:
            pdf = pages()
            pdf[-1].chars[-1].update(change)
            self.skipped(package(), pdf)
        pdf = pages(['10', '11', '12'])
        for p in pdf:
            p.chars[-1]['x0'] += 20
            p.chars[-1]['x1'] += 20
        self.skipped(package(), pdf)
        pdf = pages()
        pdf[1].chars += glyphs('2', edge='header')
        self.skipped(package(), pdf)
        for key, value in [('rotation', 90), ('width', 611), ('page_number', 4)]:
            pdf = pages()
            setattr(pdf[1], key, value)
            self.skipped(package(), pdf)

    def test_preserve_manual_numbering_and_existing_stories(self):
        for extra in ['<w:pgNumType w:start="1"/>', '<w:pgNumType w:fmt="lowerRoman"/>',
                      '<w:headerReference w:type="first" r:id="a"/>', '<w:footerReference/>', '<w:titlePg/>']:
            self.skipped(package(extra=extra), pages())
        for text in ['17', 'Page 5 of 8', '– 2 –']:
            self.skipped(package(content=f'<w:p><w:r><w:t>{text}</w:t></w:r></w:p>'), pages())
        for code in ['<w:fldSimple w:instr=" page \\* Roman "/>', '<w:r><w:pgNum/></w:r>',
                     '<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PA</w:instrText></w:r>'
                     '<w:r><w:instrText>GE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>']:
            self.skipped(package(content=f'<w:p>{code}</w:p>'), pages())
        for side in ['header', 'footer']:
            parts = package()
            parts[f'word/{side}_rh.xml'] = b'preserve'
            self.skipped(parts, pages())
            self.skipped(package(rels=f'<Relationship Id="h" Type="{R[1:-1]}/{side}" Target="custom.xml"/>'), pages())
        parts = package()
        parts['word/footnotes.xml'] = f'<w:footnotes xmlns:w="{W[1:-1]}"><w:fldSimple w:instr="PAGE"/></w:footnotes>'.encode()
        self.skipped(parts, pages())

    def test_settings_and_invalid_packages_are_atomic(self):
        for setting in ['<w:evenAndOddHeaders/>', '<w:mirrorMargins/>']:
            self.skipped(package(settings=setting), pages())
        for key in (DOC, RELS, TYPES):
            parts = package()
            parts[key] = b'<invalid'
            self.skipped(parts, pages())
        for source, target in [(b'w:top="1440"', b'w:top="220"'), (b'<w:sectPr>', b'<w:sectPr><w:pgSz/>'),
                               (b'<w:sectPr>', b'<w:sectPr><w:sectPrChange/>')]:
            parts = package(2)
            parts[DOC] = parts[DOC].replace(source, target, 1)
            self.skipped(parts, pages())
