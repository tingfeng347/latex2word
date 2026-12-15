"""In-memory OOXML and PDF checks for native wrap and column transitions."""
from io import BytesIO
import json
import unittest

from lxml import etree as ET
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import (ArrayObject, DecodedStreamObject, DictionaryObject,
                           NameObject, NumberObject)

from pipeline.native_wrap import W, WP, M, apply

TITLE = 'Estimated yearly output by region'
INTRO = 'A practical test of two column placement'
EARLY = 'This paragraph belongs on the earlier page'
LATE = 'New information appears on the next page'
PROSE = ['These results describe the change', 'The largest region is in the west',
         'Further work explains this result', 'Another example follows the table']
FIGURE = 'Annual totals across the districts'


def reference(*pages):
    writer, stream = PdfWriter(), BytesIO()
    font = writer._add_object(DictionaryObject({NameObject(k): NameObject(v) for k, v in (
        ('/Type', '/Font'), ('/Subtype', '/Type1'), ('/BaseFont', '/Courier'))}))
    shape = DecodedStreamObject()
    shape[NameObject('/Type')] = NameObject('/XObject')
    shape[NameObject('/Subtype')] = NameObject('/Form')
    shape[NameObject('/BBox')] = ArrayObject(map(NumberObject, (0, 0, 130, 50)))
    shape.set_data(b'0 0 130 50 re S')
    graphic = writer._add_object(shape)
    for commands in pages:
        page = writer.add_blank_page(width=400, height=600)
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F'): font}),
            NameObject('/XObject'): DictionaryObject({NameObject('/Plot'): graphic})})
        contents = DecodedStreamObject()
        contents.set_data('\n'.join(commands).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(contents)
    writer.write(stream)
    return pdfplumber.open(stream)


def line(x, y, text, size=6):
    return f'BT /F {size} Tf {x} {600-y} Td ({text}) Tj ET'


def rules(x, y):
    return [f'{x} {600-y} m {x+130} {600-y} l S', line(x, y+13, 'Category Reading'),
            line(x, y+27, 'North 15'), line(x, y+40, 'South 31'),
            f'{x} {550-y} m {x+130} {550-y} l S']


def para(text, style='Normal', flags=''):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{flags}</w:pPr>'
            f'<w:r><w:t>{text}</w:t></w:r></w:p>')


def caption(figure=False, above=False):
    kind, text = ('Figure', FIGURE) if figure else ('Table', TITLE)
    return para(f'{kind} 82: {text}', 'Caption', '<w:keepNext/>' if above else '')


def section(columns=1, carrier=False):
    cols = f'<w:cols w:num="{columns}" w:space="400"/>' if columns > 1 else ''
    xml = ('<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="8000" w:h="12000"/>'
           f'<w:pgMar w:left="600" w:right="600" w:top="600" w:bottom="600"/>{cols}</w:sectPr>')
    return f'<w:p><w:pPr>{xml}</w:pPr></w:p>' if carrier else xml


def table_start(widths):
    grid = ''.join(f'<w:gridCol w:w="{width}"/>' for width in widths)
    return (f'<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="{sum(widths)}"/>'
            '<w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/>'
            f'<w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>{grid}</w:tblGrid>')


def table():
    rows = [('Category', 'Reading'), ('North', '15'), ('South', '31')]
    return (table_start([1300, 1300]) + ''.join('<w:tr>' + ''.join(
        f'<w:tc>{para(value)}</w:tc>' for value in row) + '</w:tr>' for row in rows) + '</w:tbl>')


def picture(width=130, height=50):
    size = f'cx="{width * 12700}" cy="{height * 12700}"'
    return (f'<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:drawing><wp:inline><wp:extent {size}/>'
            f'<pic:pic><a:blip/><pic:spPr><a:xfrm><a:ext {size}/></a:xfrm></pic:spPr></pic:pic>'
            '</wp:inline></w:drawing></w:r></w:p>')


def document(xml):
    return ET.fromstring(f'''<w:document xmlns:w="{W[1:-1]}" xmlns:wp="{WP[1:-1]}" xmlns:m="{M[1:-1]}"
      xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
      xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body>{xml}</w:body></w:document>''')


def wrap_source(figure=False, contained=True):
    obj = (picture() if figure else table()) + caption(figure)
    if contained:
        obj = (table_start([2600]) + '<w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr>'
               '<w:tcW w:w="2600" w:type="dxa"/></w:tcPr>' + obj + '</w:tc></w:tr></w:tbl>')
    return document(para(INTRO) + obj + para(' '.join(PROSE) + ' ' + LATE) + section())


def wrap_reference(figure=False):
    obj = ['q 1 0 0 1 240 450 cm /Plot Do Q'] if figure else rules(240, 100)
    label = f'Figure 3: {FIGURE}' if figure else f'Table 3: {TITLE}'
    return (obj + [line(240, 163, label, 5)] +
            [line(30, 110 + 14*i, value, 10) for i, value in enumerate(PROSE)] + [line(30, 181, LATE, 10)])


def span_source(middle=None):
    return document(para(INTRO) + section(2, True) + caption(above=True) + table() + section(1, True)
                    + (middle if middle is not None else para(EARLY) + para(LATE)) + section(2))


def span_reference():
    return ([line(211, 480, INTRO), line(211, 493, EARLY)],
            [line(135, 48, f'Table 3: {TITLE}', 5)] + rules(135, 59) + [line(30, 126, LATE)])


class WrapTests(unittest.TestCase):
    def setUp(self):
        self.styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"/>')

    def check(self, doc, *pages, expected='skipped'):
        original = ET.tostring(doc)
        styles = ET.tostring(self.styles)
        with reference(*pages) as pdf:
            result = apply(doc, self.styles, pdf.pages)
            json.dumps(result, allow_nan=False)
            self.assertEqual(result['status'], expected, result)
            self.assertFalse(result['layout_verified'])
            if expected == 'skipped':
                self.assertEqual(ET.tostring(doc), original)
            else:
                changed = ET.tostring(doc)
                self.assertNotEqual(changed, original)
                self.assertEqual(apply(doc, self.styles, pdf.pages)['status'], 'skipped')
                self.assertEqual(ET.tostring(doc), changed)
            self.assertFalse(pdf.stream.closed)
        self.assertEqual(ET.tostring(self.styles), styles)
        return result

    def test_only_the_properties_of_the_existing_container_change(self):
        for figure in (False, True):
            with self.subTest(figure=figure):
                doc = wrap_source(figure)
                original = ET.tostring(doc)
                report = self.check(doc, wrap_reference(figure), expected='applied')
                self.assertEqual(report['wrapped'], 1)
                properties = doc[0][1][0]
                self.assertEqual(properties[0].tag, W + 'tblpPr')
                self.assertEqual(properties[0].get(W + 'vertAnchor'), 'text')
                self.assertEqual(properties[0].get(W + 'tblpXSpec'), 'right')
                self.assertEqual(properties[0].get(W + 'leftFromText'), '240')
                self.assertEqual(properties[1].get(W + 'val'), 'never')
                del properties[:2]
                self.assertEqual(ET.tostring(doc), original)

    def test_never_detach_a_caption_even_with_keep_next(self):
        for figure in (False, True):
            doc = wrap_source(figure, contained=False)
            result = self.check(doc, wrap_reference(figure))
            info, = result['items']
            self.assertEqual((info['number'], info['reference_number']), ('82', '3'))
            self.assertEqual(info['reason'], 'caption outside table')

    def test_small_lowered_word_in_a_line_gap_keeps_its_reading_order(self):
        # The smaller type starts on a separate PDF extraction row.
        commands = wrap_reference()
        commands[6:7] = [line(30, 110, 'These', 10), line(60, 112, '12', 7),
                         line(70, 110, 'results describe the change', 10)]
        doc = wrap_source()
        self.check(doc, commands)  # The number cannot simply be discarded.
        doc[0][2][1][0].text = doc[0][2][1][0].text.replace('These', 'These 12')
        self.check(doc, commands, expected='applied')

    def test_not_a_sidebar_or_wrong_anchor(self):
        page = wrap_reference()
        self.check(wrap_source(), page[:6])
        self.check(wrap_source(), page[:-1])
        self.check(wrap_source(), page, page)
        self.check(wrap_source(), page + [line(30, 119, 'A line of text spilling well across this table', 10)])
        doc = wrap_source()
        doc[0][2][1][0].text = 'Unrelated material ' * 10
        self.check(doc, page)

    def test_skip_existing_positioning_splittable_row_and_bad_geometry(self):
        for mode in ('positioned', 'row', 'grid', 'columns', 'oversized', 'break', 'other_float'):
            with self.subTest(mode=mode):
                doc = wrap_source(figure=mode == 'oversized')
                table_node = doc[0][1]
                if mode == 'positioned':
                    ET.SubElement(table_node[0], W + 'tblpPr')
                elif mode == 'row':
                    table_node[2][0].clear()
                elif mode == 'grid':
                    table_node[1][0].set(W + 'w', '2800')
                elif mode == 'columns':
                    ET.SubElement(doc[0][-1], W + 'cols', {W + 'num': '2'})
                elif mode == 'oversized':
                    for element in table_node.iter():
                        if 'cy' in element.attrib:
                            element.set('cy', '8000000')
                elif mode == 'break':
                    ET.SubElement(doc[0][2][0], W + 'pageBreakBefore')
                else:
                    ET.SubElement(doc[0][0][0], W + 'framePr')
                self.check(doc, wrap_reference(mode == 'oversized'))

    def test_inconsistent_inner_grid_or_padded_carrier_will_not_fit(self):
        for mode in ('width', 'padding', 'autofit'):
            with self.subTest(mode=mode):
                doc = wrap_source()
                outer = doc[0][1]
                inner = outer.find('.//' + W + 'tbl')
                if mode == 'width':
                    inner[1][0].set(W + 'w', '3000')
                elif mode == 'padding':
                    outer[0][2][0].set(W + 'w', '150')
                else:
                    inner[0][1].set(W + 'type', 'autofit')
                self.check(doc, wrap_reference())

    def test_moves_intact_span_including_both_carriers(self):
        doc = span_source()
        nodes = list(doc[0])
        original = {n: ET.tostring(n) for n in nodes}
        result = self.check(doc, *span_reference(), expected='applied')
        self.assertEqual(result['moved_spans'], 1)
        self.assertEqual(list(doc[0]), [nodes[0], nodes[5], *nodes[1:5], *nodes[6:]])
        self.assertEqual(original, {n: ET.tostring(n) for n in doc[0]})

    def test_bracketed_display_stays_with_its_heading(self):
        middle = (para(EARLY) + para('Methods', 'Heading2') + para('Among the following alternatives ' + LATE)
                  + '<w:p><w:pPr><w:tabs/></w:pPr><m:oMath/></w:p>')
        first, second = span_reference()
        first.extend([line(211, 508, 'Methods'), line(211, 521, 'Among the following alternatives')])
        doc = span_source(middle)
        heading = doc[0][6]
        self.check(doc, first, second, expected='applied')
        self.assertIs(doc[0][6], heading)
        self.assertEqual(doc[0][2][0][0].tag, W + 'sectPr')

    def test_calibrating_the_preceding_graphic_disables_rebalancing_a_pair(self):
        first, second = span_reference()
        first[:0] = ['q 1 0 0 1 212 200 cm /Plot Do Q', line(212, 413, 'Figure 7: ' + FIGURE)]
        second = ['q 2.615385 0 0 1 30 518 cm /Plot Do Q',
                  line(111, 95, 'Figure 8: Actual costs over a decade'),
                  line(135, 112, 'Table 9: ' + TITLE, 5), *rules(135, 124), line(30, 190, LATE)]
        for height, expected in [(50, 'skipped'), (85, 'applied')]:
            with self.subTest(height=height):
                span = ('<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure:1:spanning"/></w:sdtPr>'
                        '<w:sdtContent>' + picture(340, 50) +
                        para('Figure 4: Actual costs over a decade', 'Caption') + '</w:sdtContent></w:sdt>')
                doc = document(picture(130, height) + caption(True) + para(INTRO) + section(2, True)
                               + span + caption(above=True) + table() + section(1, True)
                               + para(EARLY) + para(LATE) + section(2))
                originals = [ET.tostring(n) for n in doc.iter(W + 'drawing', W + 'tbl', W + 'sectPr')]
                report = self.check(doc, first, second, expected=expected)
                if expected == 'skipped':
                    self.assertEqual(report['items'][0]['reason'], 'no oversized preceding graphic')
                self.assertEqual(originals, [ET.tostring(n) for n in doc.iter(W + 'drawing', W + 'tbl', W + 'sectPr')])

    def test_two_full_width_objects_can_follow_the_last_previous_page_paragraph(self):
        for mode in ('wide', 'narrow_grid', 'no_lower_rule', 'no_transition', 'off_center'):
            with self.subTest(mode=mode):
                first, _ = span_reference()
                x = 40 if mode == 'off_center' else 30
                second = ['q 2.615385 0 0 1 30 518 cm /Plot Do Q',
                          line(111, 95, 'Figure 8: Actual costs over a decade'),
                          line(30, 112, 'Table 9: ' + TITLE, 5),
                          f'{x} 476 m 370 476 l S', *rules(135, 124)[1:-1],
                          line(30, 190, LATE if mode != 'no_transition' else 'Unrelated text')]
                if mode != 'no_lower_rule':
                    second.append('30 426 m 370 426 l S')
                span = ('<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure:1:spanning"/></w:sdtPr>'
                        '<w:sdtContent>' + picture(340, 50) + para('Figure 4: Actual costs over a decade',
                        'Caption') + '</w:sdtContent></w:sdt>')
                grid = table() if mode == 'narrow_grid' else table().replace('1300', '3400').replace('2600', '6800')
                doc = document(para(INTRO) + section(2, True) + span + caption(above=True) + grid
                               + section(1, True) + para(EARLY) + para(LATE) + section(2))
                nodes = list(doc[0])
                originals = {n: ET.tostring(n) for n in nodes}
                report = self.check(doc, first, second, expected='applied' if mode == 'wide' else 'skipped')
                if mode == 'wide':
                    self.assertEqual(report['moved_spans'], 1)
                    self.assertEqual(list(doc[0]), nodes[:1] + nodes[6:7] + nodes[1:6] + nodes[7:])
                    self.assertEqual(originals, {n: ET.tostring(n) for n in doc[0]})

    def test_blocked_or_unmatched_span_never_changes(self):
        for mode in ('text', 'types', 'keep', 'locked', 'note', 'bookmark', 'field', 'geometry', 'empty'):
            with self.subTest(mode=mode):
                doc = span_source()
                body = doc[0]
                if mode == 'text':
                    ET.SubElement(body[1], W + 'r')
                elif mode == 'types':
                    body[4][0][0][0].set(W + 'val', 'nextPage')
                elif mode == 'keep':
                    ET.SubElement(body[5][0], W + 'keepNext')
                elif mode == 'locked':
                    ET.SubElement(body[5], W + 'ins')
                elif mode == 'note':
                    ET.SubElement(body[5][1], W + 'footnoteReference')
                elif mode == 'bookmark':
                    ET.SubElement(body[0], W + 'bookmarkStart', {W+'id': '42'})
                    ET.SubElement(body[6], W + 'bookmarkEnd', {W+'id': '42'})
                elif mode == 'field':
                    ET.SubElement(body[5][1], W + 'instrText').text = 'SEQ Figure'
                elif mode == 'geometry':
                    body[-1][2].set(W + 'left', '1200')
                else:
                    body[2][0].clear()
                self.check(doc, *span_reference())

    def test_no_guess_if_either_column_anchor_or_unique_label_missing(self):
        first, second = span_reference()
        self.check(span_source(), first[:-1], second)
        self.check(span_source(), first, second[:-1])
        self.check(span_source(), first, second, second)
        self.check(span_source(), first + first, second)
        self.check(span_source())

    def test_late_lazy_page_failure_is_atomic(self):
        doc = span_source()
        before = ET.tostring(doc)
        with reference(*span_reference()) as pdf:
            result = apply(doc, self.styles, [*pdf.pages, object()])
            self.assertFalse(pdf.stream.closed)
        self.assertEqual(result['status'], 'skipped')
        self.assertEqual(ET.tostring(doc), before)
