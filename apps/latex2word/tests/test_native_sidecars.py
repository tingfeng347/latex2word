"""Right-side native floats, with editable content and an independent caption."""
from io import BytesIO
import json
import unittest

from lxml import etree as ET
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import (ArrayObject, DecodedStreamObject, DictionaryObject,
                           NameObject, NumberObject)

from pipeline.native_sidecars import W, WP, apply

TITLE = 'Seasonal changes along the coast'
PREV = 'The first survey ended in July.'
LINES = ('Three surveys estimate the change', 'Temperatures varied across sites',
         'The team compared annual counts', 'Our survey tested all three sites')
FULL = 'A paragraph continues with biodiversity estimates nearby'
HEADING = 'Sample design'


def reference(*pages):
    writer, stream = PdfWriter(), BytesIO()
    font = writer._add_object(DictionaryObject({NameObject(k): NameObject(v) for k, v in (
        ('/Type', '/Font'), ('/Subtype', '/Type1'), ('/BaseFont', '/Courier'))}))
    form = DecodedStreamObject()
    form[NameObject('/Type')] = NameObject('/XObject')
    form[NameObject('/Subtype')] = NameObject('/Form')
    form[NameObject('/BBox')] = ArrayObject(map(NumberObject, (0, 0, 150, 60)))
    form.set_data(b'0 0 150 60 re f')
    plot = writer._add_object(form)
    for commands in pages:
        page = writer.add_blank_page(width=450, height=620)
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F'): font}),
            NameObject('/XObject'): DictionaryObject({NameObject('/Plot'): plot})})
        contents = DecodedStreamObject()
        contents.set_data('\n'.join(commands).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(contents)
    writer.write(stream)
    return pdfplumber.open(stream)


def page(figure=False, heading='', title=TITLE, offset=0):
    def line(text, y, x=45, size=10):
        return f'BT /F {size} Tf {x} {620 - y - offset} Td ({text}) Tj ET'

    commands = [line(PREV, 103)]
    if heading in ('before', 'after'):
        commands.append(line('2 ' + HEADING, 116))
    lines = list(LINES)
    if heading == 'run-in':
        lines[0] = HEADING + ' ' + lines[0]
    commands.extend(line(text, 147 + 14 * i, size=7 if len(text) > 34 else 10)
                    for i, text in enumerate(lines))
    if figure:
        commands.append(f'q 1 0 0 1 255 {420 - offset} cm /Plot Do Q')
    else:
        commands.extend(f'255 {620 - y - offset} m 405 {620 - y - offset} l S' for y in (140, 200))
        for y, left, right in ((153, 'Station', 'Reading'), (172, 'Coast', '12'), (191, 'Bay', '34')):
            commands.extend((line(left, y, 260), line(right, y, 358)))
    kind = 'Figure' if figure else 'Table'
    return commands + [line(f'{kind} 17: {title}', 215, 255, 5), line(FULL, 239)]


def paragraph(text, style='Normal'):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>'
            f'<w:r><w:t>{text}</w:t></w:r></w:p>')


def block(figure=False, heading='', title=TITLE):
    kind = 'Figure' if figure else 'Table'
    caption = (f'<w:p><w:pPr><w:pStyle w:val="Caption"/><w:keepLines/></w:pPr><w:r><w:t>{kind} </w:t></w:r>'
               '<w:bookmarkStart w:id="20" w:name="coast"/><w:r><w:fldChar w:fldCharType="begin"/></w:r>'
               f'<w:r><w:instrText>SEQ {kind}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>'
               '<w:r><w:t>8</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkEnd w:id="20"/>'
               f'<w:r><w:t>: {title}</w:t></w:r></w:p>')
    if figure:
        size = 'cx="1905000" cy="762000"'
        obj = ('<w:sdt><w:sdtPr><w:tag w:val="tex2word:figure"/></w:sdtPr><w:sdtContent>'
               f'<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:drawing><wp:inline><wp:extent {size}/>'
               f'<pic:pic><a:blip/><pic:spPr><a:xfrm><a:ext {size}/></a:xfrm></pic:spPr></pic:pic>'
               f'</wp:inline></w:drawing></w:r></w:p>{caption}</w:sdtContent></w:sdt>')
    else:
        rows = [('Station', 'Reading'), ('Coast', '12'), ('Bay', '34')]
        obj = ('<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
               '<w:tblGrid><w:gridCol w:w="1500"/><w:gridCol w:w="1500"/></w:tblGrid>' +
               ''.join('<w:tr>' + ''.join('<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="1500"/></w:tcPr>'
                       + paragraph(c) + '</w:tc>' for c in row) + '</w:tr>' for row in rows) + '</w:tbl>' + caption)
    head = paragraph(HEADING, 'Heading2')
    return (paragraph(PREV) + (head if heading in ('before', 'run-in') else '') + obj
            + (head if heading == 'after' else '') + paragraph(' '.join((*LINES, FULL))))


def document(content):
    return ET.fromstring(f'<w:document xmlns:w="{W[1:-1]}" xmlns:wp="{WP[1:-1]}" '
                         'xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" '
                         'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                         f'<w:body>{content}<w:sectPr><w:pgSz w:w="9000" w:h="12400"/>'
                         '<w:pgMar w:left="900" w:right="900" w:top="900" w:bottom="900"/>'
                         '</w:sectPr></w:body></w:document>')


def continued_table(note=True):
    """A complete paragraph, then an inline heading and more text beside the caption."""
    heading = paragraph('Trend', 'Heading2').replace(
        '</w:pPr>', '<w:rPr><w:vanish/><w:specVanish/></w:rPr></w:pPr>')
    marker = ('<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr>'
              '<w:footnoteReference w:id="6"/></w:r>' if note else '')
    rest = 'Later estimates were higher'
    second = paragraph(' A new survey began ' + rest + ' A paragraph').replace(
        '</w:p>', marker + '<w:r><w:t> continues with biodiversity estimates nearby</w:t></w:r></w:p>')
    xml = block(heading='before').replace(paragraph(' '.join((*LINES, FULL))),
                                          paragraph(' '.join(LINES[:3])) + heading + second)
    commands = [cmd.replace(LINES[3], 'Trend A new survey began') for cmd in page(heading='before')]
    full = FULL.replace('paragraph', 'paragraph6') if note else FULL
    commands[-1:] = [f'BT /F 10 Tf 45 405 Td ({rest}) Tj ET', f'BT /F 10 Tf 45 381 Td ({full}) Tj ET']
    return document(xml), commands


class SidecarsTests(unittest.TestCase):
    def setUp(self):
        self.styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Heading2">'
                                   '<w:pPr><w:keepNext/></w:pPr></w:style></w:styles>')

    def check(self, doc, *pages, expected=0):
        before, sty = ET.tostring(doc), ET.tostring(self.styles)
        original = {c: ET.tostring(c) for c in doc[0]}
        with reference(*pages) as pdf:
            report = apply(doc, self.styles, pdf.pages)
            json.dumps(report, allow_nan=False)
            self.assertEqual(report['added_tables'], expected, report)
            self.assertEqual(report['status'], 'applied' if expected else 'skipped')
            self.assertFalse(report['layout_verified'])
            if expected:
                flat = []
                for node in doc[0]:
                    if node in original:
                        flat.append(node)
                        continue
                    self.assertEqual(node.find(f'{W}tblPr/{W}tblCaption').get(W + 'val'), 'tex2word:sidecar')
                    position = node.find(f'{W}tblPr/{W}tblpPr')
                    self.assertEqual([position.get(W + k) for k in ('horzAnchor', 'tblpXSpec', 'vertAnchor',
                                      'tblpY', 'leftFromText')], ['margin', 'right', 'text', '0', '240'])
                    self.assertEqual(node.find(f'{W}tblGrid/{W}gridCol').get(W + 'w'), '3000')
                    self.assertIsNotNone(node.find(f'{W}tr/{W}trPr/{W}cantSplit'))
                    cell = node.find(f'{W}tr/{W}tc')
                    self.assertEqual(cell[0].tag, W + 'tcPr')
                    self.assertIn([n.tag for n in cell[1:]], ([W + 'tbl', W + 'p'], [W + 'sdt']))
                    flat.extend(cell[1:])
                self.assertEqual(flat, list(original))
                self.assertEqual(original, {c: ET.tostring(c) for c in flat})
                after = ET.tostring(doc)
                self.assertEqual(apply(doc, self.styles, pdf.pages)['added_tables'], 0)
                self.assertEqual(ET.tostring(doc), after)
            else:
                self.assertEqual(before, ET.tostring(doc))
            self.assertFalse(pdf.stream.closed)
        self.assertEqual(sty, ET.tostring(self.styles))
        return report

    def test_matches_both_shapes_with_and_without_adjacent_headings(self):
        for figure, heading in ((False, ''), (False, 'before'), (False, 'run-in'), (True, 'after'), (True, '')):
            with self.subTest(figure=figure, heading=heading):
                doc = document(block(figure, heading))
                result = self.check(doc, [], page(figure, heading, offset=61), expected=1)
                item, = result['items']
                self.assertEqual((item['reference_page'], item['number'], item['reference_number']), (2, '8', '17'))

    def test_unrelated_content_despite_same_table_header_and_geometry(self):
        self.check(document(block().replace('>34<', '>35<')), page())
        self.check(document(block().replace('>34<', '>3,415<')),
                   [s.replace('(34)', '(3415)') for s in page()])
        self.check(document(block().replace('>34<', '>314<')),
                   [s.replace('(Bay)', '(Bay3)').replace('(34)', '(14)') for s in page()])

    def test_short_paragraph_would_wrap_into_kept_heading_and_footnote(self):
        # The left column extends beyond a good 80+ character prefix. Its
        # final line belongs to a run-in heading kept with a footnoted paragraph.
        doc = document(block(heading='before'))
        body = doc[0]
        p = body[-2]
        p.find('.//' + W + 't').text = ' '.join(LINES[:3])
        heading, following = document(paragraph(LINES[-1], 'Heading2') + paragraph(FULL))[0][:2]
        props = ET.SubElement(heading[0], W + 'rPr')
        ET.SubElement(props, W + 'specVanish')
        ET.SubElement(following[1], W + 'footnoteReference', {W + 'id': '7'})
        body[-1].addprevious(heading)
        body[-1].addprevious(following)
        self.check(doc, page(heading='before'))

    def test_run_in_and_its_prose_share_a_narrow_line_before_full_width_resumes(self):
        for note in (False, True):
            with self.subTest(note=note):
                doc, commands = continued_table(note)
                result = self.check(doc, commands, expected=1)
                item, = result['items']
                self.assertEqual(item['continuation_index'], item['anchor_index'] + 2)

    def test_continuation_needs_exact_boundary_heading_body_and_note(self):
        for old, new in [('Trend', 'Trends'), ('survey began', 'survey ended'), ('higher', 'lower'),
                         ('paragraph6', 'paragraph9'), ('nearby', 'elsewhere')]:
            with self.subTest(old=old):
                doc, commands = continued_table()
                self.check(doc, [cmd.replace(old, new) for cmd in commands])
        doc, commands = continued_table()
        self.check(doc, [cmd.replace(LINES[2], LINES[2][:-6]).replace('Trend', 'counts Trend')
                         for cmd in commands])  # Same stream, paragraph ends mid-line.
        doc, commands = continued_table()
        self.check(doc, [cmd.replace('Trend A new survey began', 'Trend')
                         .replace('Later estimates', 'A new survey began Later estimates')
                         for cmd in commands])  # Heading alone, not a run-in.
        doc, commands = continued_table()
        self.check(doc, [cmd.replace('survey began', 'survey6 began').replace('paragraph6', 'paragraph')
                         for cmd in commands])
        # Even an exact match cannot put a note beside the table.
        doc, commands = continued_table()
        body = doc[0][-2]
        body[1][0].text = ' A new survey'
        body[3][0].text = ' began Later estimates were higher ' + FULL
        self.check(doc, [cmd.replace('survey began', 'survey6 began').replace('paragraph6', 'paragraph')
                         for cmd in commands])

    def test_continuation_cannot_cross_a_barrier_or_rely_on_a_hidden_heading_alone(self):
        for tag in ('keepNext', 'keepLines', 'numPr', 'pageBreakBefore', 'ins', 'framePr'):
            with self.subTest(tag=tag):
                doc, commands = continued_table()
                ET.SubElement(doc[0][-2][0], W + tag)
                self.check(doc, commands)
        for tag in ('br', 'tab', 'endnoteReference', 'footnoteReference'):
            with self.subTest(tag=tag):
                doc, commands = continued_table()
                ET.SubElement(doc[0][-2][1], W + tag)
                self.check(doc, commands)
        doc, commands = continued_table()
        doc[0][-3].find('.//' + W + 'specVanish').set(W + 'val', '0')
        self.check(doc, commands)
        doc, commands = continued_table()
        ET.SubElement(doc[0][-3][0], W + 'keepNext', {W + 'val': '0'})
        self.check(doc, commands)

    def test_left_text_must_continue_past_the_caption_in_the_same_paragraph(self):
        doc = document(block())
        doc[0][-2].find('.//' + W + 't').text = ' '.join(LINES)
        doc[0][-1].addprevious(document(paragraph(FULL))[0][0])
        self.check(doc, page())
        self.check(document(block().replace(FULL, 'Unrelated prose ' * 12)), page())
        self.check(document(block().replace(FULL, 'Intervening words ' + FULL)), page())

    def test_interference_with_the_anchor_or_existing_floating_objects(self):
        for tag in ('keepLines', 'keepNext', 'numPr', 'pageBreakBefore', 'framePr', 'sectPr', 'ins'):
            with self.subTest(tag=tag):
                doc = document(block())
                ET.SubElement(doc[0][-2][0], W + tag)
                self.check(doc, page())
        for tag in ('br', 'tab', 'footnoteReference', 'endnoteReference', 'lastRenderedPageBreak'):
            with self.subTest(tag=tag):
                doc = document(block())
                ET.SubElement(doc[0][-2][1], W + tag)
                self.check(doc, page())
        doc = document(block())
        ET.SubElement(doc[0][0], W + 'bookmarkStart', {W + 'id': '3'})
        ET.SubElement(doc[0][-2], W + 'bookmarkEnd', {W + 'id': '3'})
        self.check(doc, page())
        doc = document(block())
        ET.SubElement(doc[0][0], W + 'tblpPr')
        self.check(doc, page())
        doc = document(block())
        ET.SubElement(doc[0][0], W + 'tblCaption', {W + 'val': 'tex2word:sidecar'})
        self.check(doc, page())

    def test_missing_or_ambiguous_evidence(self):
        self.check(document(block()))
        self.check(document(block()), page(), page())
        self.check(document(block() + block()), page())
        self.check(document(block()), page(title='Unrelated estimates of soil loss'))
        self.check(document(block()), page()[1:])  # prior paragraph absent
        self.check(document(block()), page()[:-1])  # persistent columns
        self.check(document(block(heading='before')), page())
        self.check(document(block(heading='after')), page(heading='after')[1:])
        self.check(document(block()), page(offset=290))  # near bottom of page
        self.check(document(block()), [s for s in page() if ' l S' not in s])

    def test_unsupported_geometry_and_ownership(self):
        for before, after in (('type="dxa"', 'type="pct"'), ('w:w="3000"', 'w:w="2980"'),
                              ('w:w="1500"', 'w:w="1400"'), ('w:type="fixed"', 'w:type="autofit"'),
                              ('<w:tcPr>', '<w:tcPr><w:gridSpan w:val="2"/>'),
                              ('<w:tcW', '<w:tcMar/><w:tcW'), ('<w:tr>', '<w:tr><w:trPr><w:trHeight/></w:trPr>')):
            with self.subTest(after=after):
                self.check(document(block().replace(before, after, 1)), page())
        for before, after in (('cx="1905000"', 'cx="1800000"'), ('cy="762000"', 'cy="950000"'),
                              ('<a:xfrm>', '<a:xfrm rot="1">'), ('<wp:inline>', '<wp:inline><a:srcRect/>'),
                              ('tex2word:figure', 'tex2word:figure:1:spanning'),
                              ('<w:sdtPr>', '<w:sdtPr><w:lock/>')):
            with self.subTest(after=after):
                self.check(document(block(True).replace(before, after)), page(True))
        for name, val in (('w', '9200'), ('h', '12500'), ('left', '0'), ('right', '1400'), ('gutter', '200')):
            with self.subTest(name=name):
                doc = document(block())
                doc[0][-1][int(name not in ('w', 'h'))].set(W + name, val)
                self.check(doc, page())
        doc = document(block())
        ET.SubElement(doc[0][-1], W + 'cols', {W + 'num': '2'})
        self.check(doc, page())

    def test_valid_pairs_on_different_pages_and_a_local_rejection(self):
        title = 'Ocean levels at high tide'
        figure = block(True, 'after', title).replace('w:id="20"', 'w:id="21"').replace('"coast"', '"tide"')
        self.check(document(block() + figure), page(), page(True, 'after', title), expected=2)
        self.check(document(block().replace('>12<', '>15<') + figure), page(), page(True, 'after', title), expected=1)
        self.check(document(block() + figure), page() + page(True, 'after', title, 200))

    def test_a_late_pdf_error_cannot_leak_partial_edits(self):
        doc = document(block())
        before = ET.tostring(doc)
        with reference(page()) as pdf:
            report = apply(doc, self.styles, [*pdf.pages, object()])
        self.assertEqual((report['added_tables'], report['status']), (0, 'skipped'))
        self.assertEqual(ET.tostring(doc), before)
