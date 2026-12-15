"""Exercise PDF measurement and OOXML style updates with real packages."""
from pathlib import Path
import tempfile
import unittest
import zipfile
from unittest.mock import patch

from lxml import etree
from pypdf import PdfWriter
from pypdf.generic import DictionaryObject, NameObject, DecodedStreamObject

from pipeline.native_bibliography import calibrate_bibliography, W, STYLE_PART
from run_files import sha256
from .pipeline_support import PipelineTestCase


class NativeBibliographyTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.pdf = Path(temporary.name) / 'paper.pdf'
        self.docx = self.pdf.with_suffix('.docx')
        self.lines = [(f'Author{n} sustained coastal observations by station {n}',
                       f'Volume{n} seasonal fluctuations of water levels {n}') for n in range(7)]
        self.package()

    def package(self, run_properties='', parent='Normal'):
        entries = ''.join(
            '<w:p><w:pPr><w:pStyle w:val="Bibliography"/></w:pPr>'
            f'<w:r>{run_properties}<w:t>{first} {second}</w:t></w:r></w:p>'
            for first, second in self.lines)
        with zipfile.ZipFile(self.docx, 'w') as archive:
            archive.writestr('word/document.xml', (
                f'<w:document xmlns:w="{W[1:-1]}" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">'
                '<w:body><w:p><w:r><w:t>Reflowable text</w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>'
                '<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sdt><w:sdtPr>'
                '<w:tag w:val="tex2word:bibliography"/></w:sdtPr>'
                f'<w:sdtContent>{entries}</w:sdtContent></w:sdt></w:body></w:document>'))
            archive.writestr(STYLE_PART, (
                f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Normal"/>'
                f'<w:style w:styleId="Bibliography"><w:basedOn w:val="{parent}"/>'
                '<w:pPr><w:spacing w:after="80"/></w:pPr></w:style></w:styles>'))
            archive.writestr('word/media/image.png', b'unchanged bytes')

    def reference(self, sizes, *, first=0, gap=0):
        writer = PdfWriter()
        page = writer.add_blank_page(width=612, height=792)
        font = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                                 NameObject('/Subtype'): NameObject('/Type1'),
                                 NameObject('/BaseFont'): NameObject('/Helvetica')})
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F1'): writer._add_object(font)})})
        lines = [f'BT /F1 {size} Tf 72 {720 - i * (20 + gap) - j * 10} Td ({text}) Tj ET'
                 for i, size in enumerate(sizes) for j, text in enumerate(self.lines[first + i])]
        stream = DecodedStreamObject()
        stream.set_data('\n'.join(lines).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(stream)
        writer.write(self.pdf)

    def test_uniform_matches_change_only_the_bibliography_style(self):
        self.reference([8] * 7, gap=2)
        original = self.docx.read_bytes()
        with zipfile.ZipFile(self.docx) as before:
            parts = {p: before.read(p) for p in before.namelist() if p != STYLE_PART}
        record = calibrate_bibliography(self.docx, self.pdf)
        self.assertEqual(record['status'], 'applied', record)
        self.assertEqual(record['matched_entries'], 7)
        with zipfile.ZipFile(self.docx) as after:
            self.assertEqual({p: after.read(p) for p in after.namelist() if p != STYLE_PART}, parts)
            styles = etree.fromstring(after.read(STYLE_PART))
            self.assertEqual(styles.find('.//' + W + 'sz').get(W + 'val'), '16')
            spacing = styles.find('.//' + W + 'spacing')
            self.assertEqual([spacing.get(W + key) for key in ('line', 'lineRule', 'after')], ['200', 'atLeast', '40'])
        digest = sha256(self.docx)
        self.docx.write_bytes(original)
        calibrate_bibliography(self.docx, self.pdf)
        self.assertEqual(sha256(self.docx), digest)

    def test_mixed_sizes_and_sparse_matches_leave_package_unchanged(self):
        for sizes in ([8, 8, 9, 9, 8, 9, 8], [8] * 4):
            self.reference(sizes)
            self.assert_skipped()

    def test_repeated_text_cannot_identify_an_entry(self):
        self.lines = [self.lines[0]] * 7
        self.package()
        self.reference([8] * 7)
        self.assert_skipped()

    def test_source_font_sizes_win(self):
        self.package('<w:rPr><w:sz w:val="23"/></w:rPr>')
        self.reference([8] * 7)
        self.assert_skipped()

    def test_custom_parent_is_not_overridden(self):
        self.package(parent='LargerReferences')
        self.reference([8] * 7)
        self.assert_skipped()

    def test_invalid_pdf_font_keeps_original_package(self):
        with patch('pipeline.native_bibliography.extract_pages', side_effect=KeyError('FontBBox')):
            result = self.assert_skipped()
        self.assertIn('KeyError', result['reason'])

    def test_repeated_titles_in_prose_do_not_change_bibliography_size(self):
        from pdfminer.high_level import extract_pages
        self.reference([8] * 7)
        reference = list(extract_pages(self.pdf))
        self.reference([12] * 7)
        with patch('pipeline.native_bibliography.extract_pages', return_value=list(extract_pages(self.pdf)) + reference):
            self.assert_skipped()

    def test_reversed_textbox_order_keeps_spacing(self):
        from pdfminer.high_level import extract_pages
        self.reference([8] * 7, gap=3)
        pages = [list(reversed(list(page))) for page in extract_pages(self.pdf)]
        with patch('pipeline.native_bibliography.extract_pages', return_value=pages):
            result = calibrate_bibliography(self.docx, self.pdf)
        self.assertEqual(result['after_twips'], 60)

    def test_different_page_gaps_leave_the_bundled_spacing_for_the_entry_pass(self):
        from pdfminer.high_level import extract_pages
        pages = []
        for first, count, gap in ((0, 3, 7), (3, 4, 9)):
            self.reference([8] * count, first=first, gap=gap)
            pages.extend(extract_pages(self.pdf))
        with patch('pipeline.native_bibliography.extract_pages', return_value=pages):
            result = calibrate_bibliography(self.docx, self.pdf)
        self.assertEqual(result['status'], 'applied', result)
        self.assertEqual(result['adjacent_entries'], 5)
        self.assertNotIn('after_twips', result)
        with zipfile.ZipFile(self.docx) as archive:
            styles = etree.fromstring(archive.read(STYLE_PART))
        self.assertEqual(styles.find('.//' + W + 'spacing').get(W + 'after'), '80')

    def assert_skipped(self):
        digest = sha256(self.docx)
        result = calibrate_bibliography(self.docx, self.pdf)
        self.assertEqual(result['status'], 'skipped')
        self.assertEqual(sha256(self.docx), digest)
        return result


class NativeBibliographyPipelineTests(PipelineTestCase):
    def test_no_bibliography_records_skip_before_export(self):
        result, _ = self.simulated_run()
        self.assertEqual(result['conversion_input']['bibliography_layout']['status'], 'skipped')
        self.assertTrue(result['stages']['render']['result']['target_evidence']['verified'])
