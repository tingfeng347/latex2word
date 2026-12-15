"""Real OOXML parts and searchable PDF text, with no renderer or external corpus."""
from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from textwrap import wrap
import unittest
from zipfile import ZipFile

from docx import Document
from lxml import etree

import native_reflow as reflow
from tests.test_native_comparison import document, line


CONTROL = ('Spring rainfall measurements across northern fields help local farmers '
           'plan the next round of planting.')
LATER = 'Coastal survey stations display seasonal runoff trends along the southern shore.'
OTHER = 'Evergreen trees grow near the quiet lake and shelter many migrating birds during the winter.'


def paragraph(text, props='', style='Normal'):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{props}</w:pPr>'
            f'<w:r><w:t>{text}</w:t></w:r></w:p>')


def docx(path, body, section='<w:sectPr/>'):
    xml = (f'<w:document xmlns:w="{reflow.W[1:-1]}" xmlns:m="{reflow.M[1:-1]}">'
           f'<w:body>{body}{section}</w:body></w:document>')
    with ZipFile(path, 'w') as archive:
        archive.writestr('word/document.xml', xml)
        archive.writestr('word/media/image.png', b'unchanged binary data')
        archive.writestr('word/_rels/document.xml.rels', b'<Relationships/>')


def body_of(path):
    with ZipFile(path) as archive:
        return etree.fromstring(archive.read('word/document.xml')).find(reflow.W + 'body')


class EditTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / 'source.docx'
        self.edited = Path(tmp.name) / 'edited.docx'

    def test_only_plain_body_gains_one_text_run_and_all_original_parts_survive(self):
        field = ('<w:p><w:r><w:fldChar w:fldCharType="begin"/>'
                 '<w:fldChar w:fldCharType="separate"/></w:r></w:p>'
                 + paragraph(OTHER) + '<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>')
        for unsafe in [paragraph(OTHER, style='Heading1'), paragraph(OTHER, style='Caption'),
                       paragraph(OTHER, '<w:numPr/>'), paragraph(OTHER, '<w:sectPr/>'),
                       paragraph(OTHER, '<w:framePr/>'), field,
                       f'<w:tbl><w:tr><w:tc>{paragraph(OTHER)}</w:tc></w:tr></w:tbl>',
                       f'<w:p><w:r><w:drawing><w:txbxContent>{paragraph(OTHER)}'
                       '</w:txbxContent></w:drawing></w:r></w:p>',
                       f'<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>{OTHER}</w:t></w:r></w:p>',
                       f'<w:p><w:hyperlink><w:r><w:t>{OTHER}</w:t></w:r></w:hyperlink></w:p>']:
            with self.subTest(unsafe=unsafe[:60]):
                formula = '<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>'
                docx(self.source, unsafe + paragraph(CONTROL) + paragraph(LATER) + formula)
                original = self.source.read_bytes()
                report = reflow.prepare(self.source, self.edited)
                self.assertEqual(self.source.read_bytes(), original)
                self.assertEqual(report['source_sha256'], sha256(original).hexdigest())
                self.assertEqual(report['objects_before']['oMath'], 1)
                self.assertEqual(report['objects_before'], report['objects_after'])
                self.assertTrue(report['native_objects_preserved'])
                self.assertGreater(report['inserted_words'], 400)
                body = body_of(self.edited)
                self.assertEqual(report['body_child'], len(body) - 3)
                run = body[-4][-1]
                self.assertEqual(run.tag, reflow.W + 'r')
                self.assertEqual([n.tag for n in run], [reflow.W + 't'])
                self.assertTrue(run[0].text.startswith(' ' + report['markers'][0]))
                body[-4].remove(run)
                self.assertEqual(etree.tostring(body), etree.tostring(body_of(self.source)))
                with ZipFile(self.source) as a, ZipFile(self.edited) as b:
                    self.assertEqual(a.namelist(), b.namelist())
                    for name in a.namelist():
                        if name != 'word/document.xml':
                            self.assertEqual(a.read(name), b.read(name))
                self.edited.unlink()

    def test_readback_requires_exactly_the_inserted_run_and_an_unchanged_remainder(self):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER))
        reflow.prepare(self.source, self.edited)
        inserted = body_of(self.edited)[0][-1][0].text.encode()
        before = self.source.with_suffix('.tex')
        after = self.edited.with_suffix('.tex')
        original = CONTROL.encode() + b'\n\n' + LATER.encode()
        changed = original.replace(b'\n', inserted + b'\n', 1)
        for src, dst, expected in (
            (original, changed, True),
            (original, original, False),
            (original, changed.replace(b'river', b'hill', 1), False),
            (original, changed + inserted, False),
            (original, changed + inserted.split()[0], False),
            (original, changed + b'!', False),
            (b'', inserted, False),
        ):
            with self.subTest(size=len(dst)):
                before.write_bytes(src)
                after.write_bytes(dst)
                with redirect_stdout(StringIO()) as out:
                    status = reflow.main(['readback', *map(str, [self.source, self.edited, before, after])])
                report = json.loads(out.getvalue())
                self.assertEqual(status, 0 if expected else 1)
                self.assertEqual(report['passed'], expected)
                self.assertEqual(report['edited_tex_sha256'], sha256(dst).hexdigest())

    def test_readback_validates_the_docx_copy(self):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER))
        with self.assertRaisesRegex(ValueError, 'expected single-run insertion'):
            reflow.readback(self.source, self.source, 'unused.tex', 'unused.tex')

    def test_edited_package_does_not_use_the_current_zip_clock(self):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER))
        reflow.prepare(self.source, self.edited)
        with ZipFile(self.edited) as z:
            self.assertEqual({item.date_time for item in z.infolist()}, {(1980, 1, 1, 0, 0, 0)})

    def test_refuse_overwrite_including_aliases_and_unrelated_output(self):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER))
        original = self.source.read_bytes()
        link = self.source.with_name('link.docx')
        link.symlink_to(self.source)
        alias = self.source.with_name('alias.docx')
        alias.hardlink_to(self.source)
        self.edited.write_bytes(b'existing')
        for path in (self.source, link, alias, self.edited):
            with self.assertRaises(FileExistsError):
                reflow.prepare(self.source, path)
            self.assertEqual(self.source.read_bytes(), original)
            self.assertEqual(self.edited.read_bytes(), b'existing')

    def test_default_style_in_a_word_package_with_a_table_and_cjk_text(self):
        original = Document()
        original.add_heading(OTHER)
        original.add_table(rows=1, cols=1).cell(0, 0).text = 'Table text'
        original.add_paragraph('这篇文章讨论了不同季节的河流水位与周边山地降雨量之间的关系。' + CONTROL)
        original.add_paragraph('第二段记录下游村庄的水位变化与河岸土壤湿度。')
        original.save(self.source)
        report = reflow.prepare(self.source, self.edited)
        result = Document(self.edited)
        self.assertEqual(report['objects_after']['tbl'], 1)
        self.assertEqual(result.tables[0].cell(0, 0).text, 'Table text')
        self.assertTrue(result.paragraphs[1].text.startswith(original.paragraphs[1].text))
        self.assertEqual(result.paragraphs[2].text, original.paragraphs[2].text)

    def test_refuse_missing_or_ambiguous_source_without_creating_output(self):
        for body in (paragraph(CONTROL), paragraph(CONTROL) + paragraph(LATER) * 2,
                     paragraph(CONTROL) + paragraph(LATER) + paragraph(LATER, style='Caption'),
                     f'<w:sdt><w:sdtContent>{paragraph(CONTROL)}</w:sdtContent></w:sdt>' + paragraph(LATER)):
            docx(self.source, body)
            with self.assertRaisesRegex(ValueError, 'ordinary body'):
                reflow.prepare(self.source, self.edited)
            self.assertFalse(self.edited.exists())

    def test_compare_rechecks_object_content_and_media_even_when_counts_match(self):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER) +
             '<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>')
        reflow.prepare(self.source, self.edited)
        with ZipFile(self.edited) as archive:
            parts = {k: archive.read(k) for k in archive.namelist()}
        for name, old, new in [('word/document.xml', b'>x<', b'>y<'),
                               ('word/media/image.png', b'binary', b'changed')]:
            with ZipFile(self.edited, 'w') as archive:
                for part, data in parts.items():
                    archive.writestr(part, data.replace(old, new) if name == part else data)
            with self.assertRaisesRegex(ValueError, 'single-run insertion'):
                reflow.compare(self.source, self.edited, 'unused.pdf', 'unused.pdf')


class ExportTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / 'source.docx'
        self.edited = Path(tmp.name) / 'edited.docx'
        self.before = Path(tmp.name) / 'original.pdf'
        self.after = Path(tmp.name) / 'edited.pdf'
        self.setup_docs()

    def setup_docs(self, section='<w:sectPr/>'):
        docx(self.source, paragraph(CONTROL) + paragraph(LATER), section)
        self.plan = reflow.prepare(self.source, self.edited)
        self.text = body_of(self.edited)[0][-1][0].text
        self.control = line(CONTROL, y=770)
        self.original = self.control + '\n' + line(LATER, y=290)
        document(self.before, self.original)
        self.probe = self.prose(self.text)
        self.moved = line(LATER, y=190)

    @staticmethod
    def prose(text, mode=0):
        return '\n'.join(line(s, y=740 - i * 10, size=8, mode=mode)
                         for i, s in enumerate(wrap(text, 105)))

    def check(self, *pages, **kwargs):
        document(self.after, *pages, **kwargs)
        return reflow.compare(self.source, self.edited, self.before, self.after)

    def test_same_page_shift_with_no_page_growth_and_cli_json(self):
        self.check('\n'.join([self.control, self.probe, self.moved]))
        output = StringIO()
        with redirect_stdout(output):
            code = reflow.main(['compare', *map(str, (self.source, self.edited, self.before, self.after))])
        report = json.loads(output.getvalue())
        self.assertEqual(code, 0, report)
        self.assertTrue(report['passed'])
        self.assertEqual(report['page_delta'], 0)
        self.assertEqual(report['insertion']['complete_blocks'], len(self.plan['markers']) - 1)
        self.assertEqual(report['downstream']['phrase'], 'coastal survey stations display seasonal')
        self.assertEqual(report['downstream']['original']['page'], 1)
        self.assertEqual(report['downstream']['dy_pt'], 100)
        self.assertEqual(report['downstream']['edited']['y_pt'], 610)
        self.assertEqual(report['edited_pdf']['sha256'], sha256(self.after.read_bytes()).hexdigest())

    def test_next_page_even_when_total_pages_unchanged_and_header_interrupts_probe(self):
        document(self.before, self.original, line(OTHER))
        words = self.text.split()
        report = self.check(self.control + '\n' + self.prose(' '.join(words[:220])),
                            line('Running header', y=775) + '\n' + self.prose(' '.join(words[220:]))
                            + '\n' + self.moved + '\n' + line(OTHER, y=100))
        self.assertTrue(report['passed'], report)
        self.assertEqual(report['page_delta'], 0)
        self.assertEqual(report['downstream']['page_delta'], 1)
        self.assertEqual(report['insertion']['last']['page'], 2)

    def test_next_column_and_out_of_order_painting(self):
        self.edited = self.edited.with_name('two-columns.docx')
        self.setup_docs('<w:sectPr><w:pgSz w:w="12000" w:h="16000"/>'
                        '<w:pgMar w:left="800" w:right="800"/>'
                        '<w:cols w:num="2" w:space="400"/></w:sectPr>')
        # The last marker is painted at the left edge of the final probe line.
        lines = self.prose(self.text.rsplit(' ', 1)[0]) + '\n' + line(self.plan['markers'][-1], y=325)
        report = self.check('\n'.join([self.control, lines, line(LATER, x=310, y=700, size=7)]))
        self.assertTrue(report['passed'], report)
        self.assertEqual(report['downstream']['dx_pt'], 270)
        document(self.before, self.control + '\n' + line(LATER, y=735))
        report = self.check('\n'.join([self.control, lines, line(LATER, y=700)]))
        self.assertTrue(report['checks']['downstream_moved'])
        self.assertFalse(report['checks']['original_and_edited_order'])
        self.assertFalse(report['passed'])

    def test_indenting_the_same_column_does_not_prove_flow(self):
        for x, y in [(52, 290), (52, 300), (320, 310)]:
            report = self.check('\n'.join([self.control, self.probe, line(LATER, x=x, y=y)]))
            self.assertFalse(report['passed'])

    def test_truncating_prose_after_the_landmark_invalidates_movement(self):
        for control, later in [(self.control, ' '.join(LATER.split()[:5])),
                               (line(' '.join(CONTROL.split()[:5]), y=770), LATER)]:
            self.assertFalse(self.check('\n'.join([control, self.probe, line(later, y=180)]))['passed'])

    def test_spurious_text_inside_a_probe_block_is_not_a_complete_insertion(self):
        extra = self.prose(self.text.replace(' ', ' stray ', 2))
        self.assertFalse(self.check('\n'.join([self.control, extra, self.moved]))['passed'])

    def test_page_growth_alone_or_tiny_rounding_does_not_pass(self):
        for y in (290, 289.5):
            report = self.check('\n'.join([self.control, self.probe, line(LATER, y=y)]), line(OTHER))
            self.assertEqual(report['page_delta'], 1)
            self.assertTrue(report['checks']['insertion_verified'])
            self.assertFalse(report['checks']['downstream_moved'])
            self.assertFalse(report['passed'])

    def test_missing_invisible_partial_or_repeated_insertions_fail_even_with_movement(self):
        markers = self.plan['markers']
        for probe in ('', self.prose(self.text, mode=3), self.prose(' '.join(markers)),
                      self.prose(self.text.replace('team', 'crew', 1)),
                      self.prose(self.text.replace(markers[4], markers[3])),
                      self.probe + '\n' + line(markers[0], y=310)):
            report = self.check('\n'.join([self.control, probe, self.moved]))
            self.assertTrue(report['checks']['downstream_moved'])
            self.assertFalse(report['checks']['insertion_verified'])
            self.assertFalse(report['passed'])

    def test_ambiguous_or_missing_anchor_on_either_side_is_inconclusive(self):
        full = '\n'.join([self.control, self.probe, self.moved])
        for duplicate in (line(LATER, y=100), line(CONTROL, y=100)):
            document(self.before, self.original, duplicate)
            self.assertFalse(self.check(full)['passed'])
            document(self.before, self.original)
            self.assertFalse(self.check(full, duplicate)['passed'])
        report = self.check(full + '\n' + line(LATER, y=60))
        self.assertEqual(report['downstream']['status'], 'ambiguous_edited')
        self.assertFalse(report['passed'])
        self.assertFalse(self.check(self.control + '\n' + self.probe, line(OTHER))['passed'])

    def test_reject_wrong_order_preexisting_marker_and_unstable_control(self):
        report = self.check(self.control + '\n' + line(LATER, y=750), self.probe)
        self.assertFalse(report['checks']['original_and_edited_order'])
        self.assertFalse(report['passed'])
        full = '\n'.join([self.control, self.probe, self.moved])
        self.assertFalse(self.check(full, sizes=[(600, 850)])['passed'])
        self.assertFalse(self.check('\n'.join([line(CONTROL, y=755), self.probe, self.moved]))['passed'])
        document(self.before, self.original + '\n' + line(self.plan['markers'][0], y=80))
        self.assertFalse(self.check(full)['passed'])
