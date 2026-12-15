"""Reference-driven native exhibit fitting. No converter or GUI required."""
from io import BytesIO
import json
import unittest

from lxml import etree as ET
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import (ArrayObject, DecodedStreamObject, DictionaryObject,
                           NameObject, NumberObject)

from pipeline.native_exhibits import A, EMU, PIC, W, WP, apply

TITLE = 'Examples of reference panels and sketches'


def reference(*pages):
    """Place a reusable Form with an offset BBox, not a zero-origin image."""
    writer = PdfWriter()
    font = writer._add_object(DictionaryObject({
        NameObject('/Type'): NameObject('/Font'), NameObject('/Subtype'): NameObject('/Type1'),
        NameObject('/BaseFont'): NameObject('/Helvetica')}))
    form = DecodedStreamObject()
    form[NameObject('/Type')] = NameObject('/XObject')
    form[NameObject('/Subtype')] = NameObject('/Form')
    form[NameObject('/BBox')] = ArrayObject(map(NumberObject, (7, 9, 107, 89)))
    form.set_data(b'7 9 100 80 re f')
    frame = writer._add_object(form)
    for commands in pages:
        page = writer.add_blank_page(width=400, height=600)
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F'): font}),
            NameObject('/XObject'): DictionaryObject({NameObject('/Panel'): frame})})
        stream = DecodedStreamObject()
        stream.set_data(commands.encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(stream)
    pdf = BytesIO()
    writer.write(pdf)
    pdf.seek(0)
    return pdfplumber.open(pdf)


def frame(x=150, y=430):
    return f'q 1 0 0 1 {x - 7} {y - 9} cm /Panel Do Q\n'


def line(text, x=50, y=410, size=10):
    return f'BT /F {size} Tf {x} {y} Td ({text}) Tj ET\n'


def document(body, height=500, columns=1):
    return ET.fromstring(
        f'<w:document xmlns:w="{W[1:-1]}" xmlns:wp="{WP[1:-1]}" xmlns:a="{A[1:-1]}" '
        f'xmlns:pic="{PIC[1:-1]}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
        f'<w:body>{body}<w:sectPr><w:pgSz w:w="8000" w:h="{2000 + height * 20}"/>'
        '<w:pgMar w:left="1000" w:right="1000" w:top="1000" w:bottom="1000"/>'
        f'<w:cols w:num="{columns}"/></w:sectPr></w:body></w:document>')


def paragraph(value, style='Normal', props=''):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{props}</w:pPr>'
            f'<w:r><w:t>{value}</w:t></w:r></w:p>')


def drawing(rel=1, height=160):
    extent = f'cx="{200 * EMU}" cy="{height * EMU}"'
    return (f'<w:r><w:drawing><wp:inline><wp:extent {extent}/><wp:docPr id="{rel}" name="image"/>'
            '<a:graphic><a:graphicData><pic:pic><pic:blipFill>'
            f'<a:blip r:embed="rId{rel}"/></pic:blipFill><pic:spPr><a:xfrm><a:ext {extent}/>'
            '</a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>')


def control(xml):
    return ('<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure"/></w:sdtPr>'
            f'<w:sdtContent>{xml}</w:sdtContent></w:sdt>')


def table(*rows):
    content = ''.join('<w:tr>' + ''.join(f'<w:tc><w:tcPr/>{c}</w:tc>' for c in row)
                      + '</w:tr>' for row in rows)
    return ('<w:tbl><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/>'
            f'</w:tblGrid>{content}</w:tbl>')


def video():
    def linked(rel):
        return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                f'<w:r><w:instrText> HYPERLINK "frame{rel}" </w:instrText></w:r>'
                f'<w:r><w:fldChar w:fldCharType="separate"/></w:r>{drawing(rel)}'
                '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
    return ('<w:p><w:pPr><w:ind w:firstLine="200"/></w:pPr>' + linked(1)
            + '<w:r><w:t xml:space="preserve"> </w:t></w:r>' + linked(2)
            + r'<w:r><w:t>\caption{\label{pair}' + TITLE + '}</w:t></w:r></w:p>')


CAPTION = paragraph('Figure 3: ' + TITLE, 'Caption')
FIGURE = control(f'<w:p>{drawing()}</w:p>' + CAPTION)
LABEL = line('Fig. 8: ' + TITLE)
PAIR = frame(75) + frame(225) + line('Video 1. ' + TITLE)
HEADER = (paragraph('Original'), paragraph('Revised'))
CELLS = tuple(control(f'<w:p>{drawing(i)}</w:p>') + '<w:p/>' for i in (1, 2))
TABLE_CAP = paragraph('Table 9: ' + TITLE, 'Caption')
GRID = table(HEADER, CELLS) + TABLE_CAP
GRID_PDF = (''.join(f'50 {y} m 350 {y} l S\n' for y in (550, 530, 430))
            + line('Original', 90, 536) + line('Revised', 250, 536)
            + frame(225, 440) + frame(75, 440) + line('Table 2: ' + TITLE))


def ruled_grid():
    """Writer's booktabs layout with the shared edge on the upper cell only."""
    doc = document(GRID)
    grid = next(doc.iter(W + 'tbl'))
    props = ET.Element(W + 'tblPr')
    grid.insert(0, props)
    borders = ET.SubElement(props, W + 'tblBorders')
    for edge in ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'):
        ET.SubElement(borders, W + edge, {W + 'val': 'nil'})
    for i, row in enumerate(grid.findall(W + 'tr')):
        for props in row.iter(W + 'tcPr'):
            edges = ET.SubElement(props, W + 'tcBorders')
            for side, size in ([('top', 8), ('bottom', 6)] if i == 0 else [('bottom', 4)]):
                ET.SubElement(edges, W + side, {W + 'val': 'single', W + 'sz': str(size),
                                               W + 'space': '0', W + 'color': 'auto'})
    return doc


def listing():
    cells, pdf = [], ''
    for i, x in enumerate((50, 204)):
        pdf += f'{x} 430 146 115 re S\n'
        cell = ''
        for j, code in enumerate((f'Input = value_{i};', 'Output = Input + 1;')):
            cell += paragraph(code, 'SourceCode', '<w:rPr><w:sz w:val="12"/></w:rPr>')
            pdf += line(code, x + 4, 536 - 7 * j, 6)
        cells.append(cell + paragraph(f'Sample {i}', 'Caption'))
        pdf += line(f'Sample {i}', x + 4, 445)
    return control(table(cells) + CAPTION), pdf + LABEL


class NativeExhibits(unittest.TestCase):
    def run_apply(self, doc, *pages, status='applied', styles=None):
        if styles is None:
            styles = ET.Element(W + 'styles')
        original = ET.tostring(doc)
        tags = [W + t for t in ('t', 'sectPr', 'bookmarkStart', 'bookmarkEnd', 'fldChar', 'instrText',
                                 'sz', 'br', 'pageBreakBefore', 'sdtPr')] + [A + 'blip', WP + 'docPr']

        def snapshot():
            return (ET.tostring(styles), [(n, ET.tostring(n)) for n in doc.iter(*tags)],
                    list(doc.iter(*(W + t for t in ('tbl', 'p', 'drawing', 'tr', 'tc', 'sdt')))))

        before = snapshot()
        with reference(*pages) as pdf:
            report = apply(doc, styles, pdf.pages)
            json.dumps(report, allow_nan=False)
            self.assertEqual(report['status'], status, report)
            self.assertEqual(snapshot(), before)
            result = ET.tostring(doc)
            self.assertEqual(result == original, status == 'skipped')
            self.assertEqual(apply(doc, styles, pdf.pages)['status'], 'skipped')
            self.assertEqual(ET.tostring(doc), result)
            self.assertFalse(pdf.stream.closed)
        return report

    def test_offset_form_resizes_both_extents_and_keeps_caption(self):
        doc = document(FIGURE)
        report = self.run_apply(doc, frame() + LABEL)
        self.assertEqual(report['resized'], 1)
        self.assertTrue(report['items'][0]['caption_same_reference_page'])
        self.assertEqual(report['items'][0]['reference_height_pt'], 80)
        for tag in (WP + 'extent', A + 'ext'):
            self.assertEqual(next(doc.iter(tag)).attrib, {'cx': str(100 * EMU), 'cy': str(80 * EMU)})
        self.assertEqual(len(list(doc.iter(W + 'keepNext'))), 1)
        self.assertEqual(len(list(doc.iter(W + 'keepLines'))), 1)

    def test_caption_and_panel_need_unique_same_page_evidence(self):
        for pages in ((frame(), LABEL), (frame() + LABEL,) * 2, (frame() + frame() + LABEL,),
                      (frame(298) + LABEL,),
                      (frame() + line('Fig. 8: Examples of reference'), line('panels and sketches'))):
            with self.subTest(pages=pages):
                self.run_apply(document(FIGURE), *pages, status='skipped')
        self.run_apply(document(FIGURE * 2), frame() + LABEL, status='skipped')

    def test_long_caption_needs_its_suffix_even_after_a_unique_prefix(self):
        extra = ' using two tools on the same set of samples'
        figure = FIGURE.replace(TITLE, TITLE + extra)
        self.run_apply(document(figure), frame() + LABEL + line(extra, y=397))
        self.run_apply(document(FIGURE + figure), frame() + LABEL + line(extra, y=397), status='skipped')
        self.run_apply(document(figure), frame() + LABEL + line(extra[:-2], y=397),
                       line(extra[-2:]), status='skipped')

    def test_empty_or_unreadable_reference_is_a_noop(self):
        for pages in ([], [object()]):
            doc = document(FIGURE)
            before = ET.tostring(doc)
            self.assertEqual(apply(doc, ET.Element(W + 'styles'), pages)['status'], 'skipped')
            self.assertEqual(ET.tostring(doc), before)

    def test_unsupported_drawing_and_section_geometry(self):
        for xml in (FIGURE.replace(drawing(), drawing(height=200)),
                    FIGURE.replace('<a:xfrm>', '<a:xfrm rot="300">'),
                    FIGURE.replace('<a:xfrm>', '<a:xfrm flipV="1">'),
                    FIGURE.replace('<pic:blipFill>', '<pic:blipFill><a:srcRect l="10"/>'),
                    FIGURE.replace(f'cy="{160 * EMU}"', 'cy="1"', 1)):
            with self.subTest(xml=xml):
                self.run_apply(document(xml), frame() + LABEL, status='skipped')
        self.run_apply(document(FIGURE, height=96), frame() + LABEL, status='skipped')

    def test_explicit_or_inherited_pagination_is_respected(self):
        for flag in ('<w:keepNext w:val="0"/>', '<w:pageBreakBefore/>'):
            xml = FIGURE.replace('<w:p>', f'<w:p><w:pPr>{flag}</w:pPr>', 1)
            self.run_apply(document(xml), frame() + LABEL, status='skipped')
        styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Normal">'
                               '<w:pPr><w:pageBreakBefore/></w:pPr></w:style></w:styles>')
        self.run_apply(document(FIGURE), frame() + LABEL, status='skipped', styles=styles)

    def test_locked_or_bound_content_controls_are_preserved(self):
        for prop in ('<w:lock w:val="sdtContentLocked"/>', '<w:dataBinding w:xpath="/record"/>'):
            for xml, pdf in ((FIGURE, frame() + LABEL), (GRID, GRID_PDF)):
                protected = xml.replace('<w:sdtPr>', '<w:sdtPr>' + prop, 1)
                self.run_apply(document(protected), pdf, status='skipped')

    def test_video_only_when_both_complete_links_fit_one_line(self):
        doc = document(video())
        report = self.run_apply(doc, PAIR)
        self.assertEqual((report['videos'], report['resized']), (1, 2))
        self.assertEqual([e.get('cx') for e in doc.iter(WP + 'extent')], [str(100 * EMU)] * 2)
        self.run_apply(document(video(), columns=2), PAIR, status='skipped')
        self.run_apply(document(video().replace('200"/>', '2400"/>', 1)), PAIR, status='skipped')
        self.run_apply(document(video().replace('HYPERLINK', 'REF', 1)), PAIR, status='skipped')
        self.run_apply(document(video()), PAIR.replace(frame(225), frame(225, 440)), status='skipped')

    def test_grid_keeps_end_paragraphs_and_final_row_with_caption(self):
        doc = document(GRID)
        report = self.run_apply(doc, GRID_PDF)
        self.assertEqual((report['image_grids'], report['resized']), (1, 2))
        self.assertEqual(len(list(doc.iter(W + 'cantSplit'))), 2)
        heights = [(h.get(W + 'val'), h.get(W + 'hRule')) for h in doc.iter(W + 'trHeight')]
        self.assertEqual(heights, [('400', 'atLeast'), ('2000', 'atLeast')])
        grid = next(doc.iter(W + 'tbl'))
        for p in grid.iter(W + 'p'):
            self.assertIsNotNone(p.find(f'{W}pPr/{W}keepNext'))
            spacing = p.find(f'{W}pPr/{W}spacing')
            self.assertEqual(spacing.get(W + 'lineRule'), 'exact' if len(p) == 1 else 'atLeast')
        cap = grid.getnext()
        self.assertIsNotNone(cap.find(f'{W}pPr/{W}keepLines'))
        self.assertIsNone(cap.find(f'{W}pPr/{W}keepNext'))

    def test_grid_minima_exclude_half_of_each_bounding_rule(self):
        doc = ruled_grid()
        borders = [ET.tostring(n) for n in doc.iter(W + 'tcBorders')]
        item = self.run_apply(doc, GRID_PDF)['items'][0]
        # PDF centre distances are 20 and 100 pt. WPS adds half of each
        # adjacent single border (1, .75, .5 pt) to the native minimum.
        self.assertEqual(item['row_heights_pt'], [20, 100])
        self.assertEqual([(h.get(W + 'val'), h.get(W + 'hRule')) for h in doc.iter(W + 'trHeight')],
                         [('382', 'atLeast'), ('1988', 'atLeast')])
        self.assertEqual(item['row_minima_twips'], [382, 1988])
        self.assertEqual([ET.tostring(n) for n in doc.iter(W + 'tcBorders')], borders)

    def test_uncertain_grid_borders_keep_full_minima_for_the_whole_grid(self):
        for path, key, value in [('tcBorders/bottom', 'sz', '6'), ('tcBorders/bottom', 'val', 'double'),
                                 ('tcBorders/top', 'space', '1'), ('tcBorders/top', 'sz', 'bad'),
                                 ('tblBorders/insideH', 'val', 'single')]:
            with self.subTest(path=path, key=key, value=value):
                doc = ruled_grid()
                edges = doc.findall('.//' + '/'.join(W + part for part in path.split('/')))
                edges[-1].set(W + key, value)
                self.run_apply(doc, GRID_PDF)
                self.assertEqual([h.get(W + 'val') for h in doc.iter(W + 'trHeight')], ['400', '2000'])

    def test_ruled_grid_does_not_replace_an_explicit_full_height(self):
        doc = ruled_grid()
        props = ET.Element(W + 'trPr')
        next(doc.iter(W + 'tr')).insert(0, props)
        ET.SubElement(props, W + 'trHeight', {W + 'val': '400', W + 'hRule': 'atLeast'})
        self.run_apply(doc, GRID_PDF, status='skipped')

    def test_grid_failure_is_atomic_and_data_tables_unchanged(self):
        for xml, pdf in ((GRID, GRID_PDF.replace(frame(225, 440), '')),
                         (GRID, GRID_PDF.replace('Revised', 'Changed')),
                         (GRID.replace(drawing(2), drawing(2, 200)), GRID_PDF),
                         (GRID.replace(CELLS[1], paragraph('123')), GRID_PDF),
                         (table(HEADER, HEADER) + TABLE_CAP, GRID_PDF)):
            with self.subTest(xml=xml, pdf=pdf):
                self.run_apply(document(xml), pdf, status='skipped')

    def test_custom_grid_properties_and_merged_cells_are_not_replaced(self):
        for original, replacement in (
                ('<w:tr>', '<w:tr><w:trPr><w:trHeight w:val="900" w:hRule="atLeast"/></w:trPr>'),
                ('<w:tr>', '<w:tr><w:trPr><w:cantSplit w:val="0"/></w:trPr>'),
                ('<w:tbl>', '<w:tbl><w:tblPr><w:tblCellMar><w:top w:w="100"/></w:tblCellMar></w:tblPr>'),
                ('<w:tbl>', '<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="4200"/></w:tblPr>'),
                ('<w:pPr>', '<w:pPr><w:spacing w:after="100"/>'),
                ('<w:tcPr/>', '<w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'),
                ('<w:gridCol w:w="3000"/>', '<w:gridCol w:w="3500"/>')):
            with self.subTest(replacement=replacement):
                self.run_apply(document(GRID.replace(original, replacement, 1)), GRID_PDF, status='skipped')

    def test_data_table_and_bookmarks_unchanged_beside_a_valid_picture(self):
        data = table(HEADER, (paragraph('0.00'), paragraph('19.2'))) + TABLE_CAP
        bookmark = '<w:bookmarkStart w:name="f" w:id="8"/><w:bookmarkEnd w:id="8"/>'
        doc = document(data + FIGURE.replace('</w:p></w:sdtContent>', bookmark + '</w:p></w:sdtContent>'))
        body = doc.find(W + 'body')
        old = [ET.tostring(n) for n in body[:2]]
        self.run_apply(doc, frame() + LABEL)
        self.assertEqual([ET.tostring(n) for n in body[:2]], old)

    def test_code_matches_source_title_and_measures_pitch(self):
        xml, pdf = listing()
        doc = document(xml, height=145)
        report = self.run_apply(doc, pdf)
        self.assertEqual(report['code_grids'], 1)
        self.assertEqual(report['items'][0]['code_pitch_twips'], 140)
        self.assertEqual(len(list(doc.iter(W + 'keepNext'))), 6)
        self.assertEqual(len(list(doc.iter(W + 'cantSplit'))), 1)
        spacing = list(doc.iter(W + 'spacing'))
        self.assertEqual([e.get(W + 'lineRule') for e in spacing], ['atLeast'] * 4 + [None])
        self.assertEqual(spacing[-1].get(W + 'before'), '0')
        self.assertIsNone(doc.find('.//' + W + 'trHeight'))

    def test_code_rejects_incomplete_or_altered_panels(self):
        xml, pdf = listing()
        for altered in (pdf.replace('+', '-', 1), pdf.replace('Sample 1', 'Sample 2'),
                        pdf.replace('529 Td', '528 Td', 1),
                        pdf.replace('Input', 'input', 1), pdf.replace('204 430 146 115 re S', '')):
            with self.subTest(pdf=altered):
                self.run_apply(document(xml), altered, status='skipped')


if __name__ == '__main__':
    unittest.main()
