"""Calibrate native data tables against actual PDF glyphs and rules, in memory."""
from copy import deepcopy
from io import BytesIO
import json
import unittest

from lxml import etree
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_tables import apply

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
M = '{http://schemas.openxmlformats.org/officeDocument/2006/math}'
ROWS = [('Sample', 'Score', 'Delta'), ('Baseline', '7.15', '-3.1'), ('Trial', '6.82', '+4.5')]


def reference(rows=ROWS, *, copies=1, rules=True, offset=0, shaded=False):
    stream = BytesIO()
    writer = PdfWriter()
    for _ in range(copies):
        page = writer.add_blank_page(width=400, height=600)
        font = DictionaryObject({NameObject(k): NameObject(v) for k, v in (
            ('/Type', '/Font'), ('/Subtype', '/Type1'), ('/BaseFont', '/Helvetica'))})
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F'): writer._add_object(font)})})
        commands = []
        if shaded:
            commands.append('0.9 0.6 0.4 rg')
            for y in (476, 464):
                commands.extend([f'181.2 {y} 71.5 12 re f', f'252.7 {y} 47.3 12 re f'])
            commands.append('0 g')
        if rules:
            for y in (500, 488, 500 - 12 * len(rows)):
                commands.append(f'0.75 w 100 {y} m 300 {y} l S')
        for i, row in enumerate(rows):
            # Body text in the other column shares the baseline of the table.
            for x, value in zip((10, 110, 218 + offset, 264), ('Prose', *row)):
                commands.append(f'BT /F 9 Tf {x} {491 - i * 12} Td ({value}) Tj ET')
        contents = DecodedStreamObject()
        contents.set_data('\n'.join(commands).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(contents)
    writer.write(stream)
    return pdfplumber.open(stream)


def source(rows=ROWS):
    doc = etree.fromstring(f'''<w:document xmlns:w="{W[1:-1]}" xmlns:m="{M[1:-1]}">
        <w:body><w:p><w:r><w:t>Table 23: a caption</w:t></w:r></w:p>
        <w:tbl><w:tblPr><w:tblW w:type="auto" w:w="0"/></w:tblPr>
        <w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid></w:tbl>
        <w:sectPr><w:pgSz w:w="8000"/><w:pgMar w:left="1000" w:right="1000"/></w:sectPr>
        </w:body></w:document>''')
    table = doc.find('.//' + W + 'tbl')
    for row in rows:
        tr = etree.SubElement(table, W + 'tr')
        for value in row:
            cell = etree.SubElement(tr, W + 'tc')
            etree.SubElement(cell, W + 'tcPr')
            para = etree.SubElement(cell, W + 'p')
            run = etree.SubElement(para, W + 'r')
            etree.SubElement(run, W + 't').text = value
    return doc, table


class NativeTablesTests(unittest.TestCase):
    def setUp(self):
        self.styles = etree.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Normal"/></w:styles>')

    def calibrate(self, doc, *args, **kwargs):
        styles = etree.tostring(self.styles)
        with reference(*args, **kwargs) as pdf:
            result = apply(doc, self.styles, pdf.pages)
            self.assertFalse(pdf.stream.closed)
            json.dumps(result, allow_nan=False)
        self.assertEqual(etree.tostring(self.styles), styles)
        return result

    def assert_skipped(self, doc, *args, **kwargs):
        before = etree.tostring(doc)
        result = self.calibrate(doc, *args, **kwargs)
        self.assertEqual(result['applied_tables'], 0, result)
        self.assertEqual(etree.tostring(doc), before)

    def test_matches_exact_cells_and_baselines_not_caption_or_column_prose(self):
        doc, table = source()
        caption = etree.tostring(table.getprevious())
        report = self.calibrate(doc)
        self.assertEqual(report['applied_tables'], 1, report)
        self.assertEqual(etree.tostring(table.getprevious()), caption)
        self.assertEqual(table.find('.//' + W + 'tblLayout').get(W + 'type'), 'fixed')
        self.assertEqual(table.find('.//' + W + 'tblW').get(W + 'w'), '4000')
        widths = [int(c.get(W + 'w')) for c in table.iter(W + 'gridCol')]
        self.assertEqual(sum(widths), 4000)
        self.assertGreater(widths[0], widths[1])
        self.assertEqual([int(c.get(W + 'w')) for c in table.iter(W + 'tcW')], widths * 3)
        self.assertEqual({sz.get(W + 'val') for sz in table.iter(W + 'sz')}, {'18'})
        # The .75 pt rule uses 15 twips of the second row's 12 pt pitch.
        self.assertEqual([s.get(W + 'line') for s in table.iter(W + 'spacing')],
                         ['205'] * 3 + ['225'] * 3 + ['240'] * 3)
        self.assertTrue(all(s.get(W + 'lineRule') == 'atLeast' for s in table.iter(W + 'spacing')))
        second = etree.tostring(doc)
        self.calibrate(doc)
        self.assertEqual(etree.tostring(doc), second)

    def test_duplicate_source_or_duplicate_pdf_never_wins_by_order(self):
        doc, table = source()
        self.assert_skipped(doc, copies=2)
        table.addnext(deepcopy(table))
        self.assert_skipped(doc)

    def test_rejects_missing_rules_small_samples_wrong_sign_and_misaligned_columns(self):
        doc, _ = source()
        self.assert_skipped(doc, rules=False)
        self.assert_skipped(doc, [ROWS[0], ('Baseline', '7.15', '+3.1'), ROWS[2]])
        self.assert_skipped(doc, [ROWS[0], ROWS[2], ROWS[1]])
        self.assert_skipped(doc, offset=45)
        self.assert_skipped(source(ROWS[:2])[0], ROWS[:2])

    def test_merged_header_and_non_text_payload_are_preserved(self):
        rows = [('', 'Measurements', ''), *ROWS]
        doc, table = source(rows)
        header = table.find(W + 'tr')
        header.remove(header[-1])
        span = etree.SubElement(header[-1][0], W + 'gridSpan', {W + 'val': '2'})
        cells = list(table.iter(W + 'tc'))
        etree.SubElement(cells[0][0], W + 'vMerge', {W + 'val': 'restart'})
        para = cells[6].find(W + 'p')
        para.remove(para[0])
        math = etree.SubElement(para, M + 'oMath')
        etree.SubElement(etree.SubElement(math, M + 'r'), M + 't').text = '7.15'
        para = cells[-1].find(W + 'p')
        bookmark = etree.SubElement(para, W + 'bookmarkStart', {W + 'id': '17', W + 'name': 'v'})
        field = etree.SubElement(para, W + 'fldSimple', {W + 'instr': 'REF result'})
        field.append(para[0])
        end = etree.SubElement(para, W + 'bookmarkEnd', {W + 'id': '17'})
        nodes = [math, span, bookmark, field, end, next(table.iter(W + 'vMerge'))]
        before = [etree.tostring(n) for n in nodes]
        result = self.calibrate(doc, rows)
        self.assertEqual(result['applied_tables'], 1, result)
        self.assertEqual([etree.tostring(n) for n in nodes], before)
        self.assertEqual(result['details'][0]['math_cells_to_verify'][0]['column'], 2)
        self.assertEqual(len(list(table.iter(W + 'tc'))), len(cells))
        widths = [int(n.get(W + 'w')) for n in table.iter(W + 'gridCol')]
        self.assertEqual(int(header[-1][0].find(W + 'tcW').get(W + 'w')), sum(widths[1:]))

    def test_explicit_formatting_wins_and_complex_fields_stay_intact(self):
        doc, table = source()
        paras = list(table.iter(W + 'p'))
        props = etree.Element(W + 'rPr')
        etree.SubElement(props, W + 'b')
        etree.SubElement(props, W + 'sz', {W + 'val': '23'})
        paras[0][0].insert(0, props)
        ppr = etree.Element(W + 'pPr')
        spacing = etree.SubElement(ppr, W + 'spacing', {W + 'after': '37'})
        paras[0].insert(0, ppr)
        p = paras[-1]
        for index, kind in enumerate(('begin', 'separate', 'end')):
            run = etree.Element(W + 'r')
            etree.SubElement(run, W + 'fldChar', {W + 'fldCharType': kind})
            p.insert(index if index < 2 else len(p), run)
        original = [etree.tostring(n) for n in (props, spacing, *p)]
        result = self.calibrate(doc)
        self.assertEqual(result['applied_tables'], 1, result)
        self.assertEqual([etree.tostring(n) for n in (props, spacing, *p.findall(W + 'r'))], original)

    def test_ignores_layout_grids_even_if_their_text_matches_exactly(self):
        for tag in ('drawing', 'pict', 'object', 'tbl', 'br'):
            doc, table = source()
            etree.SubElement(next(table.iter(W + 'tc')), W + tag)
            self.assert_skipped(doc)
        for style in ('SourceCode', 'Author', 'Caption', 'CustomData'):
            doc, table = source()
            pp = etree.Element(W + 'pPr')
            etree.SubElement(pp, W + 'pStyle', {W + 'val': style})
            next(table.iter(W + 'p')).insert(0, pp)
            self.assert_skipped(doc)
        doc, table = source()
        etree.SubElement(table.find(W + 'tblPr'), W + 'tblStyle', {W + 'val': 'Custom'})
        self.assert_skipped(doc)

    def test_rejects_an_overwide_table_in_a_two_column_section(self):
        doc, table = source()
        etree.SubElement(table.getnext(), W + 'cols', {W + 'num': '2', W + 'space': '200'})
        self.assert_skipped(doc)

    def test_preexisting_layout_and_custom_normal_are_not_overridden(self):
        doc, table = source()
        etree.SubElement(table.find(W + 'tblPr'), W + 'tblLayout', {W + 'type': 'fixed'})
        self.assert_skipped(doc)
        etree.SubElement(self.styles[0], W + 'pPr')
        self.assert_skipped(source()[0])

    def test_only_default_grid_is_replaced_by_measured_horizontal_rules(self):
        for custom in (False, True):
            doc, table = source()
            grid = etree.SubElement(table.find(W + 'tblPr'), W + 'tblBorders')
            for edge in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'):
                etree.SubElement(grid, W + edge, {W + 'val': 'single', W + 'sz': '4',
                                                 W + 'color': '123456' if custom else 'auto'})
            before = etree.tostring(grid)
            result = self.calibrate(doc)
            self.assertEqual(result['applied_tables'], 1, result)
            if custom:
                self.assertEqual(etree.tostring(grid), before)
            else:
                self.assertTrue(all(edge.get(W + 'val') == 'nil' for edge in grid))
                rules = [edge for borders in table.iter(W + 'tcBorders') for edge in borders]
                self.assertEqual(len(rules), 9)
                self.assertTrue(all(edge.get(W + 'sz') == '6' for edge in rules))

    def test_ragged_grid_and_invalid_span_are_left_intact(self):
        doc, table = source()
        row = next(table.iter(W + 'tr'))
        row.remove(row[-1])
        self.assert_skipped(doc)
        for bad in ('0', '3', 'bad'):
            doc, table = source()
            etree.SubElement(next(table.iter(W + 'tcPr')), W + 'gridSpan', {W + 'val': bad})
            self.assert_skipped(doc)

    def test_decimal_commas_are_not_treated_as_digit_grouping(self):
        doc, _ = source([ROWS[0], ('Baseline', '7,150', '-3.1'), ROWS[2]])
        self.assert_skipped(doc, [ROWS[0], ('Baseline', '7150', '-3.1'), ROWS[2]])
        doc, _ = source([ROWS[0], ('Baseline', ',150', '-3.1'), ROWS[2]])
        self.assert_skipped(doc, [ROWS[0], ('Baseline', '150', '-3.1'), ROWS[2]])
        doc, _ = source([ROWS[0], ('Baseline', ',150', '-3.1'), ('Trial', '8,000', '+4.5')])
        report = self.calibrate(doc, [ROWS[0], ('Baseline', '150', '-3.1'), ('Trial', '8 000', '+4.5')])
        self.assertEqual(report['applied_tables'], 1, report)

    def test_character_style_and_single_size_do_not_change_other_cells(self):
        doc, table = source()
        r1, r2, r3 = list(table.iter(W + 'r'))[:3]
        for run, tag, val in ((r1, 'sz', '17'), (r2, 'rStyle', 'Strong')):
            props = etree.Element(W + 'rPr')
            etree.SubElement(props, W + tag, {W + 'val': val})
            run.insert(0, props)
        self.calibrate(doc)
        self.assertEqual(r1[0][0].get(W + 'val'), '17')
        self.assertIsNone(r2[0].find(W + 'sz'))
        self.assertEqual(r3[0][0].get(W + 'val'), '18')

    def test_unreadable_later_page_prevents_partial_application(self):
        doc, _ = source()
        before = etree.tostring(doc)
        with reference() as pdf:
            result = apply(doc, self.styles, [pdf.pages[0], object()])
        self.assertEqual(result['reason'], 'pdf_unavailable')
        self.assertEqual(etree.tostring(doc), before)

    def test_native_shading_requires_corresponding_cell_rectangles(self):
        doc, table = source()
        result = self.calibrate(doc, shaded=True)
        self.assertEqual(result['details'][0]['shaded_cells'], 4, result)
        self.assertEqual(len(list(table.iter(W + 'shd'))), 4)
        self.assertFalse(list(doc.iter(W + 'drawing')))
        doc, table = source()
        etree.SubElement(next(table.iter(W + 'tcPr')), W + 'shd', {W + 'fill': 'EEEEEE'})
        self.calibrate(doc, shaded=True)
        self.assertEqual([n.get(W + 'fill') for n in table.iter(W + 'shd')], ['EEEEEE'])
