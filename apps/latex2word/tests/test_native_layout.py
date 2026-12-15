"""Native reference layout must never lose content or leak partial changes."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from lxml import etree
from pypdf import PdfWriter

from pipeline.native_layout import calibrate_layout, DOCUMENT, STYLES, W, M
from run_files import sha256
from .pipeline_support import PipelineTestCase


def edit(doc, styles, pages):
    node = doc.find(f'{W}body/{W}p/{W}pPr')
    etree.SubElement(node, W + 'spacing', {W + 'line': str(round(pages[0].height / 3))})
    return {'status': 'applied'}


class LayoutTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.source = Path(temporary.name) / 'converted.docx'
        self.pdf = self.source.with_suffix('.pdf')
        writer = PdfWriter()
        writer.add_blank_page(width=612, height=792)
        writer.write(self.pdf)
        with ZipFile(self.source, 'w') as archive:
            archive.comment = b'keep'
            archive.writestr(DOCUMENT, (
                f'<w:document xmlns:w="{W[1:-1]}" xmlns:m="{M[1:-1]}"><w:body>'
                '<w:p><w:pPr/><w:r><w:t>12</w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>'
                '<w:bookmarkStart w:id="1" w:name="item"/><w:bookmarkEnd w:id="1"/></w:p>'
                '<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr/></w:body></w:document>'))
            archive.writestr(STYLES, f'<w:styles xmlns:w="{W[1:-1]}"/>')
            archive.writestr('word/media/sample.png', b'media')
        self.digest = sha256(self.source)
        self.original = self.source.with_name('native-before-layout.docx')

    def run_steps(self, *steps, **kwargs):
        with patch('pipeline.native_layout.PASSES', steps):
            return calibrate_layout(self.source, self.pdf, **kwargs)

    def test_only_changed_parts_are_rewritten_and_original_can_be_compared(self):
        def partial(doc, styles, pages):
            doc.find('.//' + W + 't').text = 'not to be published'
            return {'status': 'skipped'}
        result = self.run_steps(('body', edit), ('front', partial))
        self.assertEqual(sha256(self.original), self.digest)
        self.assertEqual(result['baseline']['sha256'], self.digest)
        self.assertEqual(result['changed_parts'], [DOCUMENT])
        self.assertEqual(result['reference_sha256'], sha256(self.pdf))
        self.assertFalse(result['layout_verified'])
        with ZipFile(self.source) as new, ZipFile(self.original) as old:
            self.assertEqual(old.comment, new.comment)
            self.assertEqual(old.namelist(), new.namelist())
            for item in old.namelist():
                if item != DOCUMENT:
                    self.assertEqual(old.read(item), new.read(item))
            self.assertIn(b'w:line="264"', new.read(DOCUMENT))
            self.assertIn(b'<w:t>12</w:t>', new.read(DOCUMENT))

    def test_explicit_font_precedes_reference_and_skip_is_byte_exact(self):
        result = self.run_steps(*((k, edit) for k in ('fonts', 'faces', 'blocks', 'references')),
                                font_overrides={'main_font': 'Example'})
        self.assertEqual(result['status'], 'skipped')
        self.assertEqual(sha256(self.source), self.digest)
        self.assertFalse(self.original.exists())

    def test_page_story_composes_with_prior_edits_and_preserves_media(self):
        from .test_native_folios import package, pages, zipped, RELS, TYPES
        from types import SimpleNamespace
        from contextlib import nullcontext
        parts = package(2)
        parts[STYLES] = f'<w:styles xmlns:w="{W[1:-1]}"/>'.encode()
        parts['word/media/image.png'] = b'untouched'
        self.source.write_bytes(zipped(parts).getvalue())

        def earlier(doc, styles, pdf):
            etree.SubElement(doc.find('.//' + W + 'pPr'), W + 'spacing', {W + 'after': '100'})
            return {'status': 'applied'}

        with patch('pipeline.native_layout.pdfplumber.open',
                   return_value=nullcontext(SimpleNamespace(pages=pages()))):
            result = self.run_steps(('body', earlier))
        self.assertEqual(set(result['changed_parts']), {DOCUMENT, RELS, TYPES, 'word/footer1.xml'})
        with ZipFile(self.source) as changed:
            self.assertEqual(changed.read('word/media/image.png'), b'untouched')
            self.assertIn(b'w:after="100"', changed.read(DOCUMENT))
            self.assertIn(b' PAGE ', changed.read('word/footer1.xml'))
            self.assertEqual(changed.read(DOCUMENT).count(b'<w:footerReference'), 2)

    def test_interrupt_escapes_measurement_fallbacks(self):
        from project_pipeline import PipelineInterrupted
        def interrupted(doc, styles, pages):
            try:
                raise PipelineInterrupted(15)
            except Exception:
                return {'status': 'skipped'}
        with self.assertRaises(PipelineInterrupted):
            self.run_steps(('body', edit), ('front', interrupted))
        self.assertEqual(sha256(self.source), self.digest)
        self.assertFalse(self.original.exists())

    def test_invalid_change_is_never_published(self):
        for tag in (W + 't', M + 't', W + 'bookmarkStart', W + 'tc'):
            def corrupt(doc, styles, pages):
                doc.find('.//' + tag).text = '24'
                return {'status': 'applied'}
            with self.subTest(tag), self.assertRaises(ValueError):
                self.run_steps(('body', edit), ('floats', corrupt))
            self.assertEqual(sha256(self.source), self.digest)
            self.assertFalse(self.original.exists())

    def test_late_failure_rolls_back_entire_layout(self):
        def fail(*args):
            raise RuntimeError('measurement failed')
        with self.assertRaisesRegex(RuntimeError, 'measurement failed'):
            self.run_steps(('body', edit), ('front', fail))
        self.assertEqual(sha256(self.source), self.digest)
        self.assertFalse(self.original.exists())

    def test_no_matching_content_skips_blank_reference(self):
        result = calibrate_layout(self.source, self.pdf)
        self.assertEqual(result['status'], 'skipped')
        self.assertEqual(sha256(self.source), self.digest)

    def test_colliding_baseline_is_preserved(self):
        self.original.write_bytes(b'preexisting')
        with self.assertRaises(FileExistsError):
            self.run_steps(('body', edit))
        self.assertEqual(self.original.read_bytes(), b'preexisting')
        self.assertEqual(sha256(self.source), self.digest)


class LayoutPipelineTests(PipelineTestCase):
    def test_measurement_is_pre_render_and_comparison_is_post_render(self):
        result, _ = self.simulated_run()
        self.assertEqual(result['conversion_input']['native_layout']['status'], 'skipped')
        report = result['metrics']['native_comparison']['report']
        self.assertEqual(sha256(report['path']), report['sha256'])
        detail = json.loads(Path(report['path']).read_text())
        self.assertEqual(detail['inputs']['docx']['sha256'],
                         result['stages']['convert']['result']['docx']['sha256'])
        self.assertIsNone(detail['anchors']['same_page_rate'])

    def test_source_option_does_not_run_new_calibrations(self):
        self.args.native_layout = 'source'
        with patch('project_pipeline.calibrate_layout') as run:
            result, _ = self.simulated_run()
        run.assert_not_called()
        self.assertEqual(result['conversion_input']['native_layout']['reason'], 'source layout requested')

    def test_failed_reference_remains_diagnostic_only(self):
        result, _ = self.simulated_run(reference_failed=True)
        self.assertNotIn('native_layout', result['conversion_input'])
        self.assertNotIn('native_comparison', result['metrics'])
        self.assertFalse(result['acceptance']['machine_passed'])
