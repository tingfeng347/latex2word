"""PDF evidence must describe a single, editable native heading or caption."""
from io import BytesIO
import json
import unittest

from lxml import etree as ET
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_headings import apply

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
NUM = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr>'


def paragraph(style, text, properties=''):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{properties}</w:pPr>'
            f'<w:r><w:t>{text}</w:t></w:r></w:p>')


def document(content, columns=1):
    return ET.fromstring(
        f'<w:document xmlns:w="{W[1:-1]}"><w:body>{content}<w:sectPr>'
        '<w:pgSz w:w="12240"/><w:pgMar w:left="1440" w:right="1440"/>'
        f'<w:cols w:num="{columns}" w:space="480"/></w:sectPr></w:body></w:document>')


def reference(*lines, drawing=''):
    # Every item is (left, baseline from top, size, face, text), in PDF points.
    writer = PdfWriter()
    page = writer.add_blank_page(width=612, height=792)
    fonts = DictionaryObject()
    for name, face in [('R', 'Helvetica'), ('B', 'Helvetica-Bold'), ('I', 'Helvetica-Oblique')]:
        font = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                                 NameObject('/Subtype'): NameObject('/Type1'),
                                 NameObject('/BaseFont'): NameObject('/' + face)})
        fonts[NameObject('/' + name)] = writer._add_object(font)
    page[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): fonts})
    stream = DecodedStreamObject()
    stream.set_data((drawing + '\n' + '\n'.join(f'BT /{face} {size} Tf {x} {792 - y} Td ({text}) Tj ET'
                                                for x, y, size, face, text in lines)).encode('ascii'))
    page[NameObject('/Contents')] = writer._add_object(stream)
    buf = BytesIO()
    writer.write(buf)
    buf.seek(0)
    return pdfplumber.open(buf)


class NativeHeadingsTests(unittest.TestCase):
    def setUp(self):
        self.styles = ET.fromstring(
            f'<w:styles xmlns:w="{W[1:-1]}"><w:docDefaults>'
            '<w:rPrDefault><w:rPr><w:rFonts w:ascii="Chosen Font"/><w:sz w:val="20"/>'
            '</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>'
            '<w:spacing w:line="240" w:lineRule="atLeast"/>'
            '</w:pPr></w:pPrDefault></w:docDefaults>'
            '<w:style w:styleId="Heading1"><w:pPr><w:spacing w:line="280" w:lineRule="atLeast" '
            'w:before="240" w:after="120"/></w:pPr></w:style>'
            '<w:style w:styleId="Caption"><w:pPr><w:jc w:val="center"/></w:pPr></w:style>'
            '</w:styles>')

    def calibrate(self, doc, *lines, **kwargs):
        before = ET.tostring(self.styles)
        with reference(*lines, **kwargs) as pdf:
            report = apply(doc, self.styles, pdf.pages)
            json.dumps(report, allow_nan=False)
            self.assertFalse(pdf.stream.closed)
            self.assertEqual(before, ET.tostring(self.styles))
            once = ET.tostring(doc)
            apply(doc, self.styles, pdf.pages)
            self.assertEqual(once, ET.tostring(doc))
        return report

    def test_measures_matching_neighbors_in_same_column_only(self):
        doc = document(paragraph('Normal', 'Final previous words')
                       + paragraph('Heading1', 'Coastal currents', NUM)
                       + paragraph('Normal', 'Begin another account')
                       + paragraph('UnnumberedHeading2', 'Research notes'), columns=2)
        before, heading, after, other = doc.find(W + 'body')[:4]
        saved = [ET.tostring(e) for e in (before, after)]
        record = self.calibrate(doc, (72, 100, 10, 'R', 'Final previous words'),
                                (72, 122, 12, 'B', '2 Coastal currents'),
                                (72, 137, 10, 'R', 'Begin another account'),
                                (318, 120, 10, 'R', 'Opposite column prose'),
                                (318, 122, 11, 'I', 'Research notes'))
        self.assertEqual(record['matched'], 2)
        self.assertEqual(saved, [ET.tostring(e) for e in (before, after)])
        self.assertEqual(heading.find(f'{W}r/{W}rPr/{W}sz').get(W + 'val'), '24')
        self.assertEqual(heading.find(f'{W}r/{W}rPr/{W}b').get(W + 'val'), '1')
        self.assertEqual(other.find(f'{W}r/{W}rPr/{W}i').get(W + 'val'), '1')
        spacing = heading.find(f'{W}pPr/{W}spacing')
        self.assertEqual((spacing.get(W + 'before'), spacing.get(W + 'after')), ('160', '60'))
        self.assertEqual(heading.find(f'{W}pPr/{W}jc').get(W + 'val'), 'left')
        self.assertIsNotNone(heading.find(f'{W}pPr/{W}numPr'))

    def test_multiline_caption_matches_text_not_number_and_preserves_field(self):
        field = ('<w:bookmarkStart w:id="3" w:name="tab"/>'
                 '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                 '<w:r><w:instrText>SEQ Table</w:instrText></w:r>'
                 '<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2</w:t></w:r>'
                 '<w:r><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkEnd w:id="3"/>')
        doc = document('<w:sdt><w:sdtPr><w:tag w:val="tex2word:page-break:clearpage"/></w:sdtPr>'
                       '<w:sdtContent><w:p><w:pPr><w:pStyle w:val="Caption"/><w:keepLines/></w:pPr>'
                       f'<w:r><w:t>Table </w:t></w:r>{field}'
                       '<w:r><w:t>: Rainfall in northern regions</w:t></w:r></w:p></w:sdtContent></w:sdt>')
        self.calibrate(doc, (72, 92, 9, 'B', 'TABLE IV. Rainfall in north-'),
                       (72, 102.5, 9, 'B', 'ern regions'))
        caption = doc.find('.//' + W + 'p')
        self.assertIn(field, ET.tostring(caption, encoding='unicode'))
        self.assertIsNotNone(caption.find(f'{W}pPr/{W}keepLines'))
        self.assertEqual(caption.find(f'{W}pPr/{W}spacing').get(W + 'line'), '210')
        self.assertEqual(caption.find(f'{W}r/{W}rPr/{W}sz').get(W + 'val'), '18')
        self.assertEqual(caption.find(f'{W}r/{W}rPr/{W}b').get(W + 'val'), '1')
        self.assertEqual(caption.find(f'{W}pPr/{W}jc').get(W + 'val'), 'left')

    def test_run_in_requires_next_prose_and_keeps_both_paragraphs(self):
        prose = paragraph('Normal', 'We examine tides over a month.')
        doc = document(paragraph('Heading4', 'Tidal shifts') + prose)
        heading, body = doc.find(W + 'body')[:2]
        original = ET.tostring(body)
        record = self.calibrate(doc, (82, 180, 10, 'I', 'a. Tidal shifts'),
                                (150, 180, 10, 'R', 'We examine tides'))
        self.assertEqual(record['matched'], 1)
        self.assertIsNotNone(heading.find(f'{W}pPr/{W}rPr/{W}specVanish'))
        self.assertEqual(heading.find(f'{W}pPr/{W}spacing').get(W + 'after'), '0')
        self.assertEqual(heading.find(f'{W}pPr/{W}ind').get(W + 'firstLine'), '200')
        self.assertEqual(heading.find(f'{W}r/{W}rPr/{W}i').get(W + 'val'), '1')
        gap = heading.find(W + 'sdt')
        self.assertEqual(gap.find(f'{W}sdtPr/{W}tag').get(W + 'val'), 'tex2word:run-in-gap')
        self.assertTrue(''.join(gap.itertext()).isspace())
        self.assertEqual(heading.find(f'{W}r/{W}t').text, 'Tidal shifts')
        self.assertEqual(ET.tostring(body), original)
        self.assertEqual(len(doc.findall(f'{W}body/{W}p')), 2)

    def test_two_consecutive_headings_share_one_gap_and_keep_inherited_bold(self):
        style = self.styles.find(W + 'style')
        style.append(ET.fromstring(f'<w:rPr xmlns:w="{W[1:-1]}"><w:b/><w:sz w:val="24"/>'
                                   '<w:szCs w:val="24"/></w:rPr>'))
        doc = document(paragraph('Heading1', 'Field reports', NUM)
                       + paragraph('Heading2', 'Regional surveys', NUM))
        self.calibrate(doc, (72, 150, 12, 'B', '3 Field reports'),
                       (72, 165, 10, 'B', '3.1 Regional surveys'))
        first, second = doc.find(W + 'body')[:2]
        self.assertIsNone(first.find(f'{W}r/{W}rPr'))
        self.assertEqual(first.find(f'{W}pPr/{W}spacing').get(W + 'after'), '60')
        self.assertEqual(second.find(f'{W}pPr/{W}spacing').get(W + 'before'), '0')

    def test_broken_page_after_a_hit_prevents_partial_updates(self):
        class Unavailable:
            @property
            def chars(self):
                raise ValueError('unreadable page')

        doc = document(paragraph('Heading1', 'Coastal currents'))
        snapshot = ET.tostring(doc)
        with reference((72, 130, 12, 'B', 'Coastal currents')) as pdf:
            report = apply(doc, self.styles, [pdf.pages[0], Unavailable()])
        self.assertEqual(report['status'], 'skipped')
        self.assertEqual(ET.tostring(doc), snapshot)

    def test_starred_figure_caption_needs_a_float_owner(self):
        caption = paragraph('Caption', 'Polar twilight at the research station')
        doc = document('<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure"/></w:sdtPr>'
                       f'<w:sdtContent>{caption}</w:sdtContent></w:sdt>' + caption)
        snapshot = ET.tostring(doc.find(f'{W}body/{W}p'))
        report = self.calibrate(doc, (72, 180, 9, 'I', 'Polar twilight at the research station'))
        self.assertEqual(report['matched'], 1)
        self.assertEqual(ET.tostring(doc.find(f'{W}body/{W}p')), snapshot)

    def test_only_cached_ref_numbers_can_differ_in_a_long_caption(self):
        field = ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                 '<w:r><w:instrText> REF tab_rain </w:instrText></w:r>'
                 '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                 '<w:r><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>')
        caption = ('<w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr>'
                   '<w:r><w:t>Figure 7: Comparisons with observations from Table </w:t></w:r>'
                   f'{field}<w:r><w:t> for 2022.</w:t></w:r></w:p>')
        for year, matched in [('2022', 1), ('2023', 0)]:
            doc = document(caption)
            report = self.calibrate(doc, (72, 200, 9, 'R', 'Fig. 8: Comparisons with observations'),
                                    (72, 211, 9, 'R', 'from Table 3 for ' + year))
            self.assertEqual(report['matched'], matched)
            self.assertIn(field, ET.tostring(doc, encoding='unicode'))

    def test_caption_space_needs_the_correct_adjacent_table_and_bottom_rule(self):
        table = ('<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Windward</w:t></w:r></w:p></w:tc>'
                 '<w:tc><w:p><w:r><w:t>3521</w:t></w:r></w:p></w:tc></w:tr></w:tbl>')
        caption = paragraph('Caption', 'Table 2: Seasonal measurements in the north')
        for value, expected in [('3521', '100'), ('4129', None)]:
            doc = document(table + caption)
            original = ET.tostring(doc.find('.//' + W + 'tbl'))
            self.calibrate(doc, (120, 100, 10, 'R', 'Windward'), (350, 100, 10, 'R', value),
                           (72, 123, 10, 'R', 'Table 2: Seasonal measurements in the north'),
                           drawing='72 686 m 540 686 l S')
            self.assertEqual(ET.tostring(doc.find('.//' + W + 'tbl')), original)
            spacing = doc.find(f'{W}body/{W}p/{W}pPr/{W}spacing')
            self.assertEqual(None if spacing is None else spacing.get(W + 'before'), expected)

    def test_existing_separator_and_gap_are_not_duplicated(self):
        mark = '<w:spacing w:after="0"/><w:rPr><w:vanish/><w:specVanish/></w:rPr>'
        doc = document(paragraph('Heading4', 'Tidal shifts', mark)
                       + paragraph('Normal', '\u2003We examine tides over a month.'))
        original = list(doc.itertext())
        self.calibrate(doc, (82, 180, 10, 'I', 'Tidal shifts'), (140, 180, 10, 'R', 'We examine tides'))
        self.assertEqual(list(doc.itertext()), original)
        self.assertEqual(len(list(doc.iter(W + 'specVanish'))), 1)

    def test_explicit_local_after_spacing_prevents_new_style_separator(self):
        doc = document(paragraph('Heading4', 'Tidal shifts', '<w:spacing w:after="90"/>')
                       + paragraph('Normal', 'We examine tides over a month.'))
        self.calibrate(doc, (82, 180, 10, 'I', 'Tidal shifts'), (140, 180, 10, 'R', 'We examine tides'))
        self.assertIsNone(doc.find('.//' + W + 'specVanish'))
        self.assertEqual(doc.find('.//' + W + 'spacing').get(W + 'after'), '90')

    def test_same_line_cannot_identify_two_different_titles(self):
        doc = document(paragraph('Heading1', 'Methods and materials')
                       + paragraph('Heading2', 'materials'))
        snapshot = ET.tostring(doc)
        self.calibrate(doc, (72, 100, 11, 'B', 'Methods and'), (72, 113, 11, 'B', 'materials'))
        self.assertEqual(ET.tostring(doc), snapshot)

    def test_centered_multiline_heading_preserves_break_and_bookmarks(self):
        heading = ('<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>'
                   '<w:bookmarkStart w:id="7" w:name="title"/><w:r><w:t>Ocean</w:t></w:r>'
                   '<w:r><w:br/></w:r><w:r><w:t>currents</w:t></w:r>'
                   '<w:bookmarkEnd w:id="7"/></w:p>')
        doc = document(heading)
        with reference((72, 100, 12, 'B', 'Ocean'), (72, 114, 12, 'B', 'currents')) as pdf:
            chars = pdf.pages[0].chars
            widths = [sum(c['width'] for c in chars if c['matrix'][5] == y) for y in (692, 678)]
        report = self.calibrate(doc, (306 - widths[0] / 2, 100, 12, 'B', 'Ocean'),
                                (306 - widths[1] / 2, 114, 12, 'B', 'currents'))
        self.assertEqual(report['matched'], 1)
        self.assertEqual(doc.find('.//' + W + 'jc').get(W + 'val'), 'center')
        self.assertEqual(doc.find('.//' + W + 'spacing').get(W + 'line'), '280')
        self.assertIn('<w:r><w:br/></w:r>', ET.tostring(doc, encoding='unicode'))
        self.assertEqual(doc.find('.//' + W + 'bookmarkStart').get(W + 'name'), 'title')
        self.assertEqual(doc.find('.//' + W + 'bookmarkEnd').get(W + 'id'), '7')

    def test_ambiguous_or_incomplete_evidence_does_nothing(self):
        heading = paragraph('Heading3', 'Shoreline maps')
        line = (72, 100, 12, 'B', 'Shoreline maps')
        for content, lines in [
            (heading * 2, [line]),
            (heading, [line, (72, 210, 9, 'R', 'Shoreline maps')]),
            (heading, [(72, 100, 12, 'B', 'Shoreline maps in the index')]),
            (heading + paragraph('Normal', 'Actual following text'),
             [(72, 100, 12, 'B', 'Shoreline maps with unrelated words')]),
            (heading, [(72, 100, 12, 'B', 'Shoreline'), (132, 100, 8, 'I', 'maps')]),
            (paragraph('Caption', 'Figure 1: Pacific shore features and rates'),
             [(72, 100, 10, 'B', 'Figure 1: Pacific shore features')]),
            (paragraph('Caption', 'Table 1: Pacific shore features'),
             [(72, 100, 10, 'B', 'Figure 1: Pacific shore features')]),
        ]:
            with self.subTest(content=content, lines=lines):
                doc = document(content)
                saved = ET.tostring(doc)
                self.assertEqual(self.calibrate(doc, *lines)['matched'], 0)
                self.assertEqual(ET.tostring(doc), saved)

    def test_front_matter_prose_table_and_local_properties_survive(self):
        local = ('<w:spacing w:before="41" w:after="42" w:line="312" w:lineRule="exact"/>'
                 '<w:ind w:left="120"/><w:jc w:val="right"/>')
        run = ('<w:r><w:rPr><w:rFonts w:ascii="Selected"/><w:b w:val="0"/><w:i/>'
               '<w:sz w:val="23"/></w:rPr><w:t>Special</w:t></w:r>')
        doc = document(paragraph('Title', 'Title words') + paragraph('Caption', 'Figure 1: Early view')
                       + paragraph('Abstract', 'Paper abstract') + paragraph('Normal', 'Ordinary prose')
                       + '<w:tbl><w:tr><w:tc>' + paragraph('Heading1', 'Inside cell') + '</w:tc></w:tr></w:tbl>'
                       + f'<w:p><w:pPr><w:pStyle w:val="Heading2"/>{local}</w:pPr>{run}'
                       '<w:r><w:t> details</w:t></w:r></w:p>')
        body = doc.find(W + 'body')
        original = [ET.tostring(n) for n in body[:5]]
        record = self.calibrate(doc, *((72, 90 + i * 25, 12, 'B', t) for i, t in enumerate(
            ['Title words', 'Figure 1: Early view', 'Paper abstract', 'Ordinary prose', 'Inside cell', 'Special details'])))
        self.assertEqual(record['matched'], 1)
        self.assertEqual(original, [ET.tostring(n) for n in body[:5]])
        xml = ET.tostring(body[5], encoding='unicode')
        self.assertIn(local, xml)
        self.assertIn(run, xml)
        self.assertIn('<w:sz w:val="24"/>', xml)
