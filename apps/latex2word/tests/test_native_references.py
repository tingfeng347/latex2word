"""Regression tests for the second, entry-local bibliography pass."""
from copy import deepcopy
from io import BytesIO
import json
import unittest
from unittest.mock import patch

from lxml import etree
import pdfplumber
from pdfminer.fontmetrics import FONT_METRICS
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline import native_references as refs

W = refs.W


class NativeReferencesTests(unittest.TestCase):
    def setUp(self):
        self.document = etree.fromstring(f'''<w:document xmlns:w="{W[1:-1]}"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Bibliography"/></w:pPr><w:r><w:t>Outside</w:t></w:r></w:p>
            <w:sdt><w:sdtPr><w:tag w:val="tex2word:bibliography"/></w:sdtPr><w:sdtContent>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Sources</w:t></w:r></w:p>
            </w:sdtContent></w:sdt><w:sectPr><w:pgSz w:w="12240"/><w:pgMar w:left="1440" w:right="1440"/>
            <w:cols w:num="2" w:space="360"/></w:sectPr></w:body></w:document>''')
        self.styles = etree.fromstring(f'''<w:styles xmlns:w="{W[1:-1]}">
            <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/>
            <w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:styleId="Normal"/>
            <w:style w:styleId="Bibliography"><w:basedOn w:val="Normal"/><w:pPr>
            <w:spacing w:after="80" w:line="240" w:lineRule="atLeast"/><w:ind w:left="360" w:hanging="360"/>
            </w:pPr><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr></w:style></w:styles>''')
        self.lines = [(f'Station {i:03} studies tides of bay {i:03}',
                       f'Volume {i:03} reports storms at port {i:03}') for i in range(12)]
        self.content = self.document.find('.//' + W + 'sdtContent')
        for i, (a, b) in enumerate(self.lines):
            self.content.append(etree.fromstring(f'''<w:p xmlns:w="{W[1:-1]}">
                <w:pPr><w:pStyle w:val="Bibliography"/></w:pPr><w:bookmarkStart w:id="{i}" w:name="bib{i}"/>
                <w:r><w:t xml:space="preserve">{a} </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>{b}</w:t></w:r>
                <w:bookmarkEnd w:id="{i}"/></w:p>'''))
        self.registry = self.enterContext(patch.object(refs.fonts, '_installed', return_value=[]))

    def pages(self, *, first=0, count=12, size=10, pitch=12, gap=2, indent=10, font='Times-Roman'):
        writer = PdfWriter()
        page = writer.add_blank_page(width=612, height=792)
        face = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                                 NameObject('/Subtype'): NameObject('/Type1'),
                                 NameObject('/BaseFont'): NameObject('/' + font)})
        page[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): DictionaryObject({
            NameObject('/F1'): writer._add_object(face)})})
        rows = []
        for i, lines in enumerate(self.lines[first:first + count]):
            for j, line in enumerate(lines):
                x = 72 + (i // 6) * 243 + (indent if j else 0)
                y = 720 - (i % 6) * (2 * pitch + gap) - j * pitch
                rows.append(f'BT /F1 {size} Tf {x} {y} Td ({line}) Tj ET')
        stream = DecodedStreamObject()
        stream.set_data('\n'.join(rows).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(stream)
        buffer = BytesIO()
        writer.write(buffer)
        self.pdf = self.enterContext(pdfplumber.open(buffer))
        return self.pdf.pages

    def check_skipped(self, pages):
        before = etree.tostring(self.document), etree.tostring(self.styles)
        report = refs.apply(self.document, self.styles, pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'skipped', report)
        self.assertEqual(before, (etree.tostring(self.document), etree.tostring(self.styles)))

    def test_two_columns_safe_local_spacing_and_idempotence(self):
        pages = self.pages()
        chars = deepcopy(pages[0].chars)
        before = etree.tostring(self.styles), etree.tostring(self.document)
        report = refs.apply(self.document, self.styles, pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'applied', report)
        self.assertEqual((report['line_pairs'], report['adjacent_entries']), (12, 10))
        self.assertEqual(report['changed_paragraphs'], 12)
        self.assertFalse(self.pdf.stream.closed)
        self.assertEqual(chars, pages[0].chars)
        self.check_skipped(pages)
        for p in self.content[1:]:
            pp = p.find(W + 'pPr')
            self.assertEqual(pp[1].attrib, {W + 'after': '40'})
            self.assertEqual(pp[2].attrib, {W + 'left': '200', W + 'hanging': '200'})
            del pp[1:]
        self.assertEqual(before, (etree.tostring(self.styles), etree.tostring(self.document)))

    def test_custom_fields_links_and_code_survive(self):
        for p, markup in zip(self.content[1:], ('<w:hyperlink w:anchor="target"><w:r><w:t>URL</w:t></w:r></w:hyperlink>',
                                               '<w:fldSimple w:instr="REF target"/>',
                                               '<w:r><w:fldChar w:fldCharType="begin"/><w:instrText>REF x</w:instrText></w:r>',
                                               '<w:r><w:rPr><w:rFonts w:ascii="Custom"/></w:rPr><w:t>ID</w:t></w:r>',
                                               '<w:r><w:rPr><w:sz w:val="28"/></w:rPr><w:t>Title</w:t></w:r>')):
            p.append(etree.fromstring(f'<root xmlns:w="{W[1:-1]}">{markup}</root>')[0])
        originals = list(map(etree.tostring, self.content[1:6]))
        result = refs.apply(self.document, self.styles, self.pages())
        self.assertEqual(result['changed_paragraphs'], 7, result)
        self.assertEqual(originals, list(map(etree.tostring, self.content[1:6])))

    def missing_default(self, line_em=1.1, risks=()):
        default = self.styles.find('.//' + W + 'rFonts')
        for slot in ('ascii', 'hAnsi'):
            default.set(W + slot, 'Calibri')
        self.registry.return_value = [('Georgia', 'Synthetic', '/synthetic.ttf')]
        # Use the actual advances of the reference PDF's Type1 face, independently
        # of the fonts installed on the machine running the tests.
        widths = {ch: width / 1000 for ch, width in FONT_METRICS['Times-Roman'][1].items()}
        faces = {variant: {'line_em': line_em} for variant in refs.fonts._VARIANTS}
        record = dict(risks=risks, faces=faces)
        self.enterContext(patch.object(refs.fonts, '_family', return_value=(record, widths)))
        return record

    def test_missing_default_only_changes_entry_fonts_and_marks(self):
        self.missing_default()
        before = etree.tostring(self.styles), etree.tostring(self.document)
        pages = self.pages(indent=18, gap=4)
        report = refs.apply(self.document, self.styles, pages)
        self.assertEqual(report['status'], 'applied', report)
        self.assertEqual((report['family'], report['max_line_pt']), ('Georgia', 11))
        self.check_skipped(pages)
        for paragraph in self.content[1:]:
            props = paragraph.findall(f'{W}pPr/{W}rPr') + paragraph.findall(f'{W}r/{W}rPr')
            self.assertEqual(len(props), 3)
            for rp in props:
                self.assertEqual(rp[0].tag, W + 'rFonts')
                self.assertEqual(rp[0].attrib, {W + 'ascii': 'Georgia', W + 'hAnsi': 'Georgia'})
                del rp[0]
                if not len(rp):
                    rp.getparent().remove(rp)
        self.assertEqual(before, (etree.tostring(self.styles), etree.tostring(self.document)))

    def test_reject_tall_incomplete_or_unrelated_font(self):
        record = self.missing_default()
        pages = self.pages(indent=18, gap=4)
        record['faces']['italic']['line_em'] = 1.21
        self.check_skipped(pages)
        record['faces']['italic']['line_em'] = 1.1
        record['risks'] = ['missing_glyphs']
        self.check_skipped(pages)
        record['risks'] = []
        self.check_skipped(self.pages(indent=18, gap=4, font='Helvetica'))

    def test_compress_only_as_far_as_complete_entries_require(self):
        pages = self.pages()
        original = etree.tostring(self.document)
        for advance, tracking, scale in ((.54, 0, 100), (.585, -1, 100), (.590, -2, 100), (.600, -2, 98)):
            with self.subTest(advance=advance):
                doc = deepcopy(self.document)
                widths = dict.fromkeys(refs.fonts._ASCII, advance)
                proposed = dict(flow_ratio=.95, width_percent=94, tracking_twips=-2)
                with patch.object(refs, '_font', return_value=('Times New Roman', widths)), \
                        patch.object(refs.body, '_width', return_value=proposed):
                    report = refs.apply(doc, self.styles, pages)
                self.assertEqual((report['tracking_twips'], report['width_percent']), (tracking, scale), report)
                self.assertEqual(report['width_profile']['reference_lines'], 24)
                self.assertEqual(etree.tostring(self.document), original)
                for run in doc.findall(f'.//{W}sdtContent/{W}p/{W}r')[1:]:
                    self.assertEqual(refs._value(run, f'{W}rPr/{W}spacing'), str(tracking) if tracking else None)
                    self.assertEqual(refs._value(run, f'{W}rPr/{W}w'), str(scale) if scale < 100 else None)

    def times_font(self, widths=None):
        self.styles.find('.//' + W + 'spacing').set(W + 'line', '218')
        self.registry.return_value = [('Times New Roman', 'TimesNewRomanPSMT', '/synthetic.ttf')]
        record = dict(risks=[], faces={'regular': {'line_em': 1.15}})
        self.enterContext(patch.object(refs.fonts, '_family', return_value=(record, widths)))

    def times_reference(self):
        self.times_font()
        return self.pages(pitch=10.91, gap=4, indent=18)

    def paged_reference(self, gaps=(9, 10, 9.5), *, wide=False):
        section = self.document.find('.//' + W + 'sectPr')
        section.remove(section.find(W + 'cols'))
        section.find(W + 'pgMar').set(W + 'right', '6300')  # 225 pt, one column
        widths = {ch: width / 1000 for ch, width in FONT_METRICS['Times-Roman'][1].items()}
        self.times_font(dict.fromkeys(widths, .7) if wide else widths)
        self.enterContext(patch.object(refs, '_ink_bounds', return_value=dict(up_pt=6.95, down_pt=2.16)))
        return [self.pages(first=4 * i, count=4, pitch=10.91, gap=gap, indent=18)[0]
                for i, gap in enumerate(gaps)]

    def test_page_local_gaps_reserve_one_line_per_page_and_leave_last_entry_alone(self):
        pages = self.paged_reference()
        before = etree.tostring(self.document), etree.tostring(self.styles)
        report = refs.apply(self.document, self.styles, pages)
        # Three intervals share the spare line on the tightest page.
        spare = int((9 - 10.91 / 3) * 20) - 80
        self.assertEqual(report['gap_profile']['spare_twips'], spare)
        self.assertEqual(report['after_twips'], 80 + spare // 2, report)
        self.assertEqual(report['gap_profile']['reference_lines'], 24)
        self.assertEqual(report['gap_profile']['extra_lines'], 0)
        self.check_skipped(pages)
        for p in self.content[1:]:
            pp = p.find(W + 'pPr')
            self.assertEqual(pp[1].get(W + 'after'), None if p is self.content[-1] else '93')
            del pp[1]
        self.assertEqual(before, (etree.tostring(self.document), etree.tostring(self.styles)))

    def test_page_gaps_need_verified_leading_and_complete_text_in_order(self):
        pages = self.paged_reference()
        self.assertEqual(refs.apply(self.document, self.styles, pages, exact=False)['after_twips'], 80)
        self.content[3].findall(f'{W}r/{W}t')[-1].text += ' unmatched tail'
        self.assertEqual(refs.apply(self.document, self.styles, pages)['after_twips'], 80)

    def test_short_unanchored_tail_still_occupies_a_line(self):
        self.lines[-1] = (*self.lines[-1], 'Volume 7.')
        self.content[-1].findall(f'{W}r/{W}t')[-1].text += ' Volume 7.'
        report = refs.apply(self.document, self.styles, self.paged_reference())
        self.assertEqual(report['line_pairs'], 12)
        self.assertEqual(report['gap_profile']['reference_lines'], 25)
        self.assertEqual(report['after_twips'], 93)

    def test_a_second_copy_of_a_matched_line_prevents_expansion(self):
        pages = self.paged_reference()
        for char in deepcopy(pages[-1].chars):
            if char['matrix'][5] == 720:
                char['matrix'] = (*char['matrix'][:5], 520)
                pages[-1].chars.append(char)
        self.assertEqual(refs.apply(self.document, self.styles, pages)['after_twips'], 80)

    def test_nondefault_spacing_is_not_expanded(self):
        self.styles.find('.//' + W + 'spacing').set(W + 'after', '90')
        self.assertEqual(refs.apply(self.document, self.styles, self.paged_reference())['after_twips'], 90)

    def test_rewrap_can_use_up_the_apparent_spare_space(self):
        pages = self.paged_reference(wide=True)
        report = refs.apply(self.document, self.styles, pages)
        self.assertEqual(report['after_twips'], 80)
        self.assertGreater(report['gap_profile']['extra_lines'], 0)

    def test_mixed_gaps_within_a_page_are_not_page_stretch(self):
        pages = self.paged_reference()
        for char in pages[1].chars:
            matrix = char['matrix']
            if matrix[5] < 700:
                char['matrix'] = (*matrix[:5], matrix[5] + 2)
        self.assertEqual(refs.apply(self.document, self.styles, pages)['after_twips'], 80)

    def test_exact_matches_calibrated_pitch_with_verified_ink_and_can_be_disabled(self):
        pages = self.times_reference()
        original = etree.tostring(self.document), etree.tostring(self.styles)
        with patch.object(refs, '_ink_bounds', return_value=dict(up_pt=6.95, down_pt=2.16)) as bounds:
            self.assertEqual(refs.apply(self.document, self.styles, pages, exact=False)['status'], 'skipped')
            bounds.assert_not_called()
            report = refs.apply(self.document, self.styles, pages)
        self.assertEqual(report['status'], 'applied', report)
        self.assertEqual((report['line_updates'], report['ink_bounds']['clearance_pt']), (12, 1.79))
        self.check_skipped(pages)
        for paragraph in self.content[1:]:
            pp = paragraph.find(W + 'pPr')
            self.assertEqual(pp[1].tag, W + 'spacing')
            self.assertEqual(pp[1].attrib, {W + 'lineRule': 'exact', W + 'line': '218'})
            del pp[1]
        self.assertEqual(original, (etree.tostring(self.document), etree.tostring(self.styles)))

    def test_exact_rejects_tall_accents_descenders_and_unverified_outlines(self):
        pages = self.times_reference()
        for ink in (None, dict(up_pt=8.25, down_pt=2.1), dict(up_pt=6.9, down_pt=2.45)):
            with self.subTest(ink=ink), patch.object(refs, '_ink_bounds', return_value=ink):
                self.check_skipped(pages)
        with patch.object(refs, '_ink_bounds', side_effect=OSError):
            self.check_skipped(pages)
        entry = refs.body._Paragraph(self.content[1], '', [], None)
        entry.node.find(f'{W}r/{W}t').text = 'e\u0301'
        self.assertIsNone(refs._ink_bounds({0: entry}, {}, {}, 10))

    def test_sparse_mismatched_ambiguous_or_missing_reference(self):
        for params in ({'count': 4}, {'size': 9}, {'pitch': 10}, {'pitch': 7}):
            with self.subTest(params=params):
                self.check_skipped(self.pages(**params))
        pages = self.pages()
        self.check_skipped(pages + pages)
        self.check_skipped([object()])
        self.check_skipped([])

    def test_never_expand_indents_or_gap_to_fit_stretched_pages(self):
        self.check_skipped(self.pages(indent=20, gap=7))

    def test_uncalibrated_or_custom_style_is_ignored(self):
        spacing = self.styles.find('.//' + W + 'spacing')
        spacing.set(W + 'lineRule', 'exact')
        self.check_skipped(self.pages())
        spacing.set(W + 'lineRule', 'atLeast')
        self.styles.find('.//' + W + 'basedOn').set(W + 'val', 'Custom')
        self.check_skipped(self.pages())
