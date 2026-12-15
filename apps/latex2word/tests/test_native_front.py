"""Front matter must be identified by structure *and* first-page geometry."""
from io import BytesIO
import json
from types import SimpleNamespace
import unittest

from lxml import etree
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_front import apply, W


TITLE = 'Patterns in Coastal Birds'
SECTION = '''<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/>
    <w:pgMar w:left="1440" w:right="1440" w:top="1200"/><w:cols w:num="2"/></w:sectPr>'''


def run(text, properties=''):
    rp = f'<w:rPr>{properties}</w:rPr>' if properties else ''
    return f'<w:r>{rp}<w:t xml:space="preserve">{text}</w:t></w:r>'


def paragraph(style, text, *, props='', content=None):
    pstyle = f'<w:pStyle w:val="{style}"/>' if style else ''
    if content is None:
        content = '<w:r><w:br/></w:r>'.join(run(line) for line in text.split('\n'))
    return f'<w:p><w:pPr>{pstyle}{props}</w:pPr>{content}</w:p>'


def document(*elements):
    return etree.fromstring(f'''<w:document xmlns:w="{W[1:-1]}"
        xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
        <w:body>{''.join(elements)}{SECTION}</w:body></w:document>''')


def styles(family='Example Custom Face'):
    return etree.fromstring(f'''<w:styles xmlns:w="{W[1:-1]}"><w:docDefaults>
        <w:rPrDefault><w:rPr><w:rFonts w:ascii="{family}" w:hAnsi="{family}"/></w:rPr></w:rPrDefault>
        </w:docDefaults><w:style w:styleId="Normal"/><w:style w:styleId="Subtitle">
        <w:rPr><w:i/><w:sz w:val="34"/></w:rPr></w:style></w:styles>''')


def page(*rows, rules=()):
    chars = []
    for text, y, size, center, font in rows:
        left = center - len(text) * size / 4
        for i, letter in enumerate(text):
            x = left + i * size / 2
            chars.append(dict(matrix=(1, 0, 0, 1, x, 792 - y), text=letter, x0=x,
                              x1=x + size / 2, fontname='AAAAAA+' + font, size=size))
    return SimpleNamespace(chars=chars, width=612, height=792, lines=rules, rects=[])


def line(text, y, size=10, center=306, font='Times-Roman'):
    return text, y, size, center, font


def grid(*cells):
    borders = ''.join(f'<w:{side} w:val="nil"/>' for side in
                      ('top', 'left', 'bottom', 'right', 'insideH', 'insideV'))
    cols = '<w:gridCol w:w="3120"/>' * len(cells)
    rows = ''.join('<w:tc><w:tcPr><w:tcW w:type="dxa" w:w="3120"/></w:tcPr>'
                   + paragraph('', cell, props='<w:spacing w:after="100" w:line="205" w:lineRule="auto"/>'
                               '<w:ind w:firstLine="0"/><w:jc w:val="center"/>') + '</w:tc>'
                   for cell in cells)
    return f'''<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="{3120 * len(cells)}"/><w:jc w:val="center"/>
    <w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr>
    <w:tblGrid>{cols}</w:tblGrid><w:tr><w:trPr><w:cantSplit/></w:trPr>{rows}</w:tr></w:tbl>'''


def sdt(tag, content):
    return (f'<w:sdt><w:sdtPr><w:tag w:val="tex2word:{tag}"/></w:sdtPr>'
            f'<w:sdtContent>{content}</w:sdtContent></w:sdt>')


def immutable(doc):
    names = ('t', 'instrText', 'fldChar', 'bookmarkStart', 'bookmarkEnd', 'br', 'rFonts',
             'footnoteReference', 'vertAlign', 'sectPr', 'pStyle', 'rStyle', 'tag')
    return [etree.tostring(node) for node in doc.iter(*(W + name for name in names))]


def sizes(p):
    return [int(sz.get(W + 'val')) for run in p.iter(W + 'r') for sz in run.iter(W + 'sz')]


def spacing(p, prop):
    return int(p.find(W + 'pPr/' + W + 'spacing').get(W + prop))


class NativeFrontTests(unittest.TestCase):
    title = paragraph('Title', TITLE)
    first = line(TITLE, 78, 16, font='Times-Bold')

    def check(self, doc, reference, original_styles=None):
        style = styles() if original_styles is None else original_styles
        preserved = immutable(doc), etree.tostring(style)
        report = apply(doc, style, [reference, object()])
        self.assertEqual(report['status'], 'applied', report)
        self.assertFalse(report['layout_verified'])
        json.dumps(report, allow_nan=False)
        self.assertEqual((immutable(doc), etree.tostring(style)), preserved)
        snapshot = etree.tostring(doc)
        self.assertEqual(report, apply(doc, style, [reference]))
        self.assertEqual(etree.tostring(doc), snapshot)
        return report

    def skip(self, doc, *pages):
        original = etree.tostring(doc)
        report = apply(doc, styles(), pages)
        self.assertEqual(report['status'], 'skipped', report)
        self.assertEqual(original, etree.tostring(doc))

    def test_caller_owned_pdf_and_matching_hard_lines(self):
        # Exercise the real pdfplumber matrix, rectangle and path interfaces.
        buffer = BytesIO()
        writer = PdfWriter()
        sheet = writer.add_blank_page(width=612, height=792)
        font = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                                 NameObject('/Subtype'): NameObject('/Type1'),
                                 NameObject('/BaseFont'): NameObject('/Helvetica-Bold')})
        sheet[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): DictionaryObject({
            NameObject('/F1'): writer._add_object(font)})})
        stream = DecodedStreamObject()
        stream.set_data(b'72 720 468 3 re f 0.75 w 72 648 m 540 648 l S\n'
                        b'BT /F1 16 Tf 222 692 Td (Counting Swifts) Tj ET\n'
                        b'BT /F1 16 Tf 222 673 Td (In Late Summer) Tj ET\n'
                        b'BT /F1 11 Tf 266 623 Td (Mira Santos) Tj ET')
        sheet[NameObject('/Contents')] = writer._add_object(stream)
        writer.write(buffer)
        buffer.seek(0)
        with pdfplumber.open(buffer) as pdf:
            doc = document(paragraph('Title', 'Counting Swifts\nIn Late Summer'),
                           paragraph('Subtitle', 'Mira Santos'))
            report = self.check(doc, pdf.pages[0])
            self.assertEqual(report['title_lines'], 2)
            self.assertIn('Mira Santos', pdf.pages[0].extract_text())
            self.assertFalse(buffer.closed)
        title = doc[0][0]
        self.assertEqual(spacing(title, 'line'), 380)
        self.assertEqual(spacing(title, 'before'), 180)
        self.assertEqual([n.get(W + 'sz') for n in title.find(W + 'pPr/' + W + 'pBdr')], ['24', '6'])
        self.assertEqual(sizes(doc[0][1]), [22])

    def test_shared_names_repeated_institutions_and_abstract_description(self):
        def item(term, definition, final=False):
            return paragraph('Normal', '', props='<w:ind w:left="360"/>' + (SECTION if final else ''),
                             content=run(term, '<w:b/>') + run('  ') + run(definition))
        names = [paragraph('Subtitle', name) for name in
                 ('Rita Taylor', 'Anita Xiao', 'Vera Stone', 'Marine Studies', 'Marine Studies', 'Extra Code')]
        doc = document(self.title, *names, paragraph('Abstract', 'What we found near the coast'),
                       item('Background', 'Cold water observations'), item('Result', 'Many sightings', True),
                       paragraph('Heading1', 'Findings'), paragraph('Normal', 'Details are here'))
        pdf = page(self.first, line('Rita Taylor and Anita Xiao', 101, 11),
                   line('Marine Studies', 113, 9, font='CMTI9'), line('Vera Stone', 139, 11),
                   line('Marine Studies', 151, 9, font='CMTI9'),
                   line('What we found near the coast', 171, 9, 168),
                   line('Background: Cold water observations', 185, 9, 183.75),
                   line('Result: Many sightings', 199, 9, 154.5), line('Anita Xiao', 735, 7))
        preserved = [etree.tostring(doc[0][i]) for i in (6, 10, 11)]
        report = self.check(doc, pdf)
        self.assertFalse(report['bylines_in_pdf_order'])
        self.assertEqual(report['matched_authors'], 5)
        self.assertEqual(report['abstract_paragraphs'], 3)
        self.assertEqual([sizes(p) for p in doc[0][1:6]], [[22], [22], [22], [18], [18]])
        self.assertTrue(all(spacing(p, 'before') == 0 for p in doc[0][1:6]))
        self.assertEqual([p.find(W + 'r/' + W + 'rPr/' + W + 'i').get(W + 'val')
                          for p in doc[0][1:6]], ['0', '0', '0', '1', '1'])
        self.assertEqual(preserved, [etree.tostring(doc[0][i]) for i in (6, 10, 11)])
        self.assertEqual(doc[0][9][0][-1].tag, W + 'sectPr')

    def test_fields_bookmarks_explicit_fonts_and_author_gaps(self):
        names = (run('Ivan Cole', '<w:rFonts w:ascii="User Font"/>') + run('*', '<w:vertAlign w:val="superscript"/>')
                 + run('\u2003\u2003') + run('Eva Wang'))
        affiliation = ('''<w:bookmarkStart w:id="8" w:name="lab"/><w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>HYPERLINK "https://example.org"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>'''
            + run('Ocean Lab', '<w:rStyle w:val="Hyperlink"/>')
            + '<w:r><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkEnd w:id="8"/>')
        doc = document(self.title, paragraph('Subtitle', '', content=names),
                       paragraph('Subtitle', '', content=affiliation),
                       paragraph('Abstract', 'Summary', props='<w:jc w:val="center"/>'),
                       paragraph('Abstract', '', content=run('We measured wave heights during winter.')
                                 + '<w:r><w:footnoteReference w:id="4"/></w:r>'))
        pdf = page(self.first, line('Ivan Cole', 116, 10, 260, 'Times-Bold'),
                   line('Eva Wang', 116, 10, 350, 'Times-Bold'), line('Ocean Lab', 128),
                   line('Summary', 159, 12, font='Times-Bold'), line('We measured wave heights', 180, 9, 150),
                   line('during winter.1', 191, 9, 129.75))
        report = self.check(doc, pdf)
        self.assertEqual(report['matched_authors'], 2)
        self.assertEqual(report['abstract_paragraphs'], 2)
        self.assertIsNotNone(doc[0][1].find('.//' + W + 'rPr/' + W + 'spacing'))
        self.assertEqual(spacing(doc[0][4], 'line'), 220)
        self.assertGreater(spacing(doc[0][3], 'before'), 200)
        self.assertEqual(sizes(doc[0][3]), [24])
        self.assertEqual(sizes(doc[0][4]), [18, 18])

    def test_alignment_needs_clear_page_geometry_and_no_conflicting_indent(self):
        doc = document(self.title, paragraph('Author', 'Eva Long'),
                       paragraph('Subtitle', 'Marine Survey', props='<w:ind w:left="360"/>'))
        report = self.check(doc, page(line(TITLE, 78, 16, center=72 + 4 * len(TITLE)),
                                      line('Eva Long', 118), line('Marine Survey', 130)))
        self.assertEqual([c['alignment'] for c in report['changes']], ['left', 'center', None])
        self.assertEqual(doc[0][0].find(W + 'pPr/' + W + 'jc').get(W + 'val'), 'left')
        self.assertIsNone(doc[0][2].find(W + 'pPr/' + W + 'jc'))

    def test_grid_short_last_row_and_two_column_tagged_summary(self):
        teaser = sdt('figure:1:spanning', paragraph('Caption', 'Annual Census'))
        heading = sdt('abstract-section-title:1', paragraph('ArticleAbstractHeading', 'Overview'))
        body = paragraph('Normal', 'First group of birds flew north last month')
        summary = sdt('abstract-section:1:abstract', heading + body)
        doc = document(self.title, grid('Jane Grey\nOcean Lab\njane@example.org',
                                        'Sara Black\nOcean Lab\nsara@example.org'),
                       grid('David Glass\nOcean Lab'), teaser, f'<w:p><w:pPr>{SECTION}</w:pPr></w:p>',
                       summary, paragraph('Normal', 'Body immediately follows'))
        pdf = page(self.first, line('Jane Grey', 100, 12, 194), line('Sara Black', 100, 12, 418),
                   line('Ocean Lab', 113, 10, 194), line('Ocean Lab', 113, 10, 418),
                   line('jane@example.org', 126, 10, 194), line('sara@example.org', 126, 10, 418),
                   line('David Glass', 149, 12), line('Ocean Lab', 162), line('Overview', 251, 12, 96),
                   line('First group of birds', 266, 9, 117), line('flew north last month', 277, 9, 119.25),
                   line('Other column prose', 266, 9, 430), line('Body immediately follows', 292, 10, 132))
        untouched = [etree.tostring(doc[0][i]) for i in (3, 4, 6)]
        report = self.check(doc, pdf)
        self.assertEqual(report['author_grids'], 2)
        self.assertEqual(report['author_cells'], 3)
        self.assertEqual(report['author_line_count'], 8)
        self.assertEqual(report['abstract_paragraphs'], 2)
        self.assertEqual(sizes(doc[0][1]), [24, 20, 20] * 2)
        self.assertEqual(sizes(doc[0][5]), [24, 18])
        self.assertEqual(doc[0][2].find('.//' + W + 'tcW').get(W + 'w'), '9360')
        self.assertEqual(len(list(doc.iter(W + 'tc'))), 3)
        self.assertEqual([etree.tostring(doc[0][i]) for i in (3, 4, 6)], untouched)

    def test_staggered_author_centers_do_not_depend_on_adjacent_table_margins(self):
        centers = [(154, 306, 458), (230, 382)]
        rows, tables = [self.first], []
        for index, row in enumerate(centers):
            cells = []
            for j, x in enumerate(row):
                name = f'Observer {index}{j}'
                address = f'bird{index}{j}@example.org'
                cells.append(f'{name}\n{address}')
                rows.extend((line(name, 100 + 34 * index, 12, x), line(address, 112 + 34 * index, 10, x)))
            tables.append(grid(*cells))
        doc = document(self.title, *tables)
        self.check(doc, page(*rows))
        for table, targets in zip(doc[0][1:3], centers):
            left = 72
            for tc, target in zip(table.iter(W + 'tc'), targets):
                self.assertEqual([edge.get(W + 'w') for edge in tc.find(f'{W}tcPr/{W}tcMar')], ['0', '0'])
                width = int(tc.find(f'{W}tcPr/{W}tcW').get(W + 'w')) / 20
                ind = tc.find(f'{W}p/{W}pPr/{W}ind')
                shift = (int(ind.get(W + 'left')) - int(ind.get(W + 'right'))) / 40
                self.assertAlmostEqual(left + width / 2 + shift, target, delta=.03)
                left += width
            self.assertAlmostEqual(left, 540, delta=.1)

    def publication(self):
        def flush(text, y, size, x, font='Roman'):
            return line(text, y, size, x + len(text) * size / 4, font)

        author = grid('Sam Bell\nsam@example.org').replace(
            '<w:r><w:br/>', run('2', '<w:vertAlign w:val="superscript"/>') + '<w:r><w:br/>')
        section = SECTION.replace('<w:cols w:num="2"/>', '')
        title = sdt('abstract-section-title:1', paragraph('ArticleAbstractHeading', 'Summary'))
        summary = sdt('abstract-section:1:abstract', title + paragraph('Normal', 'We describe a marine survey.'))
        props = '<w:ind w:firstLine="180"/><w:jc w:val="both"/>'
        words = paragraph('Normal', '', props=props, content=run('Keywords: ', '<w:b/>') + run('Tides, Water, Waves'))
        note = paragraph('Normal', '', props=props, content=run('2', '<w:vertAlign w:val="superscript"/>')
                         + run(' ') + run('Corresponding contributor.'))
        heading = paragraph('Heading1', 'Fieldwork', props='<w:numPr><w:numId w:val="5"/></w:numPr>')
        prose = ['Our survey of marine birds near the shore', 'is based on observations over many years.',
                 'Every observation was verified twice.']
        doc = document(self.title, author, f'<w:p><w:pPr>{section}</w:pPr></w:p>', summary,
                       words, note, heading, paragraph('Normal', ' '.join(prose)))
        rows = [self.first, line('Sam Bell', 100, 12), line('sam@example.org', 113),
                flush('Summary', 438, 11, 72), flush('We describe a marine survey.', 452, 9, 72),
                flush('Index entries only in reference', 477, 9, 72),
                flush('Correspondingcontributor.', 509, 7, 75), flush('Keywords', 455, 11, 324, 'Times-Bold'),
                flush('Tides,Water,Waves', 469, 9, 324), flush('Additional text from publisher', 493, 8, 324),
                flush('1 Fieldwork', 523, 11, 324), *(flush(t, 537 + 11 * i, 9, 324) for i, t in enumerate(prose))]
        return doc, rows

    def test_existing_publication_text_and_soft_column_start(self):
        doc, rows = self.publication()
        report = self.check(doc, page(*rows))
        words, note, heading, lead = doc[0][4:8]
        self.assertEqual(sizes(words), [22, 18])
        self.assertEqual(sizes(note), [14, 14, 14])
        for p in (words, note):
            self.assertEqual(p.find(f'{W}pPr/{W}ind').get(W + 'firstLine'), '180')
            self.assertEqual(p.find(f'{W}pPr/{W}jc').get(W + 'val'), 'left')
        self.assertIsNotNone(heading.find(f'{W}pPr/{W}keepNext'))
        self.assertIsNotNone(lead.find(f'{W}pPr/{W}keepLines'))
        self.assertIsNone(lead.find(f'{W}pPr/{W}keepNext'))
        self.assertLessEqual(spacing(heading, 'before'), 2 * 13 * 20)
        self.assertEqual(report['publication']['reference_heading_column'], 2)
        self.assertEqual([n.tag for n in doc[0][4:8]], [W + 'p'] * 4)

    def test_publication_requires_unique_text_correct_column_and_author_marker(self):
        for change in ('ambiguous', 'wrong_marker', 'same_column', 'partial_lead', 'manual_break',
                       'lock', 'custom_spacing', 'line_height', 'no_keep', 'empty_note', 'no_terms',
                       'bad_id', 'indent', 'direct_sz', 'direct_cs', 'mark_size'):
            with self.subTest(change=change):
                doc, rows = self.publication()
                if change == 'ambiguous':
                    rows.append(line('Corresponding contributor.', 532, 7, 118))
                elif change == 'wrong_marker':
                    next(doc[0][5].iter(W + 't')).text = '3'
                elif change == 'same_column':
                    rows[-4] = line('1 Fieldwork', 523, 11, 102.25)
                elif change == 'partial_lead':
                    rows.pop()
                elif change == 'manual_break':
                    etree.SubElement(doc[0][5][-1], W + 'br', {W + 'type': 'column'})
                elif change == 'lock':
                    etree.SubElement(doc[0][3][0], W + 'lock', {W + 'val': 'contentLocked'})
                elif change == 'custom_spacing':
                    etree.SubElement(doc[0][6][0], W + 'spacing', {W + 'before': '40'})
                elif change == 'line_height':
                    etree.SubElement(doc[0][4][0], W + 'spacing', {W + 'line': '340'})
                elif change == 'no_keep':
                    etree.SubElement(doc[0][7][0], W + 'keepLines', {W + 'val': '0'})
                elif change == 'bad_id':
                    next(doc[0][6].iter(W + 'numId')).set(W + 'val', 'bad')
                elif change == 'indent':
                    next(doc[0][4].iter(W + 'ind')).set(W + 'firstLine', '720')
                elif change in ('direct_sz', 'direct_cs'):
                    prop = 'sz' if change == 'direct_sz' else 'szCs'
                    etree.SubElement(next(doc[0][4].iter(W + 'rPr')), W + prop, {W + 'val': '52'})
                elif change == 'mark_size':
                    mark = etree.SubElement(doc[0][4][0], W + 'rPr')
                    etree.SubElement(mark, W + 'sz', {W + 'val': '52'})
                elif change == 'empty_note':
                    del doc[0][5][1:]
                else:
                    rows.pop(7)
                before = [etree.tostring(n) for n in doc[0][4:]]
                report = self.check(doc, page(*rows))
                self.assertNotIn('publication', report)
                self.assertEqual([etree.tostring(n) for n in doc[0][4:]], before)

    def test_wrong_missing_repeated_or_broken_reference_leaves_xml_intact(self):
        author = line('Abel Lake', 111)
        doc = document(self.title, paragraph('Subtitle', 'Abel Lake'))
        self.skip(doc)
        self.skip(doc, page())
        self.skip(doc, page(line('A Different Edition', 78), author))
        self.skip(doc, page(self.first, line(TITLE, 211), author))
        self.skip(doc, page(self.first), page(self.first, author))
        self.skip(doc, page(self.first, author, line('Abel Lake', 131)))
        self.skip(doc, SimpleNamespace(chars=[{'text': 'a', 'matrix': ()}]))
        bad = page(self.first, author)
        bad.lines = [{'x0': 72}]
        self.skip(doc, bad)
        self.skip(document(paragraph('Heading2', 'Other'), self.title,
                           paragraph('Subtitle', 'Abel Lake')), page(self.first, author))

    def test_nearby_data_table_and_body_lookalikes_are_not_front_matter(self):
        doc = document(self.title, paragraph('Subtitle', 'Hector Lake'),
                       grid('North Coast\nStudy Area', 'South Coast\nControl Area'),
                       paragraph('Normal', 'Even before a heading'), paragraph('Heading2', 'Overview'),
                       paragraph('Abstract', 'An unrelated abstract later'),
                       paragraph('Subtitle', 'Another Person'), grid('North Coast\ntest@example.org'))
        untouched = [etree.tostring(node) for node in doc[0][2:]]
        pdf = page(self.first, line('Hector Lake', 101), line('North Coast', 120, 12, 191),
                   line('Study Area', 133, 10, 191), line('South Coast', 120, 12, 420),
                   line('Control Area', 133, 10, 420), line('Even before a heading', 151),
                   line('Overview', 176), line('An unrelated abstract later', 199), line('Another Person', 212))
        report = self.check(doc, pdf)
        self.assertEqual(report['author_grids'], 0)
        self.assertEqual(report['abstract_paragraphs'], 0)
        self.assertEqual([etree.tostring(node) for node in doc[0][2:]], untouched)

    def test_grid_with_wrong_email_or_repeated_full_cell_is_ignored(self):
        doc = document(self.title, grid('Jan Bell\njan@example.org', 'Sara James\nsara@example.org'))
        rows = [self.first, line('Jan Bell', 100, 12, 180), line('jan@example.org', 112, 10, 180),
                line('Sara James', 100, 12, 420), line('sara@example.org', 112, 10, 420)]
        self.skip(doc, page(*rows[:-1], line('other@example.org', 112, 10, 420)))
        self.skip(doc, page(*rows, line('Jan Bell', 150, 12, 180), line('jan@example.org', 162, 10, 180)))
        self.skip(doc, page(*rows[:-1], line('sara@example.org', 112, 10, 180)))
        self.skip(doc, page(*rows[:-1], line('sara@example.org', 112, 10, 420),
                            line('jan@example.org', 115, 10, 185)))

    def test_spanning_teaser_caption_needs_matching_image_and_uniform_weight(self):
        image = '''<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
            <wp:extent cx="5943600" cy="1270000"/></wp:inline></w:drawing></w:r></w:p>'''
        field = ('<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>SEQ Figure</w:instrText></w:r>'
                 '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + run('4') +
                 '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
        caption = paragraph('Caption', '', content=run('Figure ') + field + run(': Winter tides in the bay.'))
        for changed in ('none', 'missing_image', 'mixed_weight', 'different_text', 'szCs', 'open_field', 'simple', 'indirect'):
            with self.subTest(changed=changed):
                doc = document(self.title, grid('Ana Green\nana@example.org'),
                               sdt('figure:4:spanning', image + caption), paragraph('Abstract', 'A long winter survey'))
                pdf = page(self.first, line('Ana Green', 102, 12), line('ana@example.org', 114),
                           line('Figure 4: Winter tides in the bay.', 246, 9, font='Times-Bold'),
                           line('A long winter survey', 262, 9))
                if changed != 'missing_image':
                    pdf.images = [dict(width=468, height=100, top=130)]
                if changed == 'mixed_weight':
                    next(c for c in pdf.chars if c['text'] == 'W')['fontname'] = 'Times-Roman'
                if changed == 'different_text':
                    next(c for c in pdf.chars if c['text'] == 'W')['text'] = 'P'
                p = doc[0][2][1][1]
                if changed == 'szCs':
                    props = etree.Element(W + 'rPr')
                    etree.SubElement(props, W + 'szCs', {W + 'val': '56'})
                    p[-1].insert(0, props)
                if changed == 'open_field':
                    del p[-2]
                if changed == 'simple':
                    etree.SubElement(p, W + 'fldSimple', {W + 'instr': 'PAGE'})
                if changed == 'indirect':
                    etree.SubElement(p, W + 'smartTag').append(p[2])
                field_xml = [etree.tostring(n) for n in p[2:-1]]
                old = etree.tostring(p)
                self.check(doc, pdf)
                if changed == 'none':
                    self.assertEqual(sizes(p), [18, 18])
                    self.assertEqual(len(list(p.iter(W + 'b'))), 2)
                    self.assertEqual([etree.tostring(n) for n in p[2:-1]], field_xml)
                    self.assertIsNone(p.find(f'{W}pPr/{W}spacing'))
                else:
                    self.assertEqual(etree.tostring(p), old)

    def test_contact_directory_with_email_is_not_an_author_grid(self):
        table = grid('Desk West\nwest@example.org', 'Desk East\neast@example.org')
        pdf = page(self.first, line('Desk West', 102, 10, 180), line('west@example.org', 114, 10, 180),
                   line('Desk East', 102, 10, 420), line('east@example.org', 114, 10, 420))
        self.skip(document(self.title, table), pdf)
        captioned = table.replace('<w:tblPr>', '<w:tblPr><w:tblCaption w:val="Staff directory"/>')
        pdf = page(self.first, line('Desk West', 102, 12, 180), line('west@example.org', 114, 10, 180),
                   line('Desk East', 102, 12, 420), line('east@example.org', 114, 10, 420))
        self.skip(document(self.title, captioned), pdf)

    def test_conflicting_borders_are_not_replaced_by_partial_matches(self):
        borders = '<w:pBdr><w:top w:val="double" w:sz="6" w:space="7"/></w:pBdr>'
        gaps = '<w:spacing w:before="80" w:after="40"/>'
        doc = document(paragraph('Title', TITLE, props=borders + gaps), paragraph('Author', 'Victor Cook'))
        original = etree.tostring(next(doc.iter(W + 'pBdr')))
        rule = dict(x0=72, x1=540, top=61, bottom=61, linewidth=1)
        pdf = page(line(TITLE, 90, 15), line('Victor Cook', 124), rules=[rule, {**rule, 'x1': 370}])
        self.check(doc, pdf)
        self.assertEqual(etree.tostring(next(doc.iter(W + 'pBdr'))), original)
        self.assertEqual([spacing(doc[0][0], key) for key in ('before', 'after')], [80, 40])

    def test_normal_list_without_section_and_unmatched_math_are_untouched(self):
        summary = paragraph('Abstract', 'Short review of local birds')
        item = paragraph('Normal', '', props='<w:ind w:left="360"/>',
                         content=run('Count', '<w:b/>') + run('  ') + run('Summary'))
        pdf = page(self.first, line('Short review of local birds', 144), line('Count Summary', 156),
                   line('Count Summary', 168))
        doc = document(self.title, summary, item, item)
        original = [etree.tostring(node) for node in doc[0][2:]]
        self.check(doc, pdf)
        self.assertEqual([etree.tostring(node) for node in doc[0][2:]], original)
        formula = '<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>'
        self.skip(document(self.title, paragraph('Abstract', '',
                           content=run('Short review of local birds') + formula)), pdf)
        self.skip(document(self.title, paragraph('Abstract', 'Short review of local birds and more')), pdf)

    def test_wrong_abstract_sdt_and_numbered_heading_are_untouched(self):
        heading = sdt('abstract-section-title:1', paragraph('Heading1', 'Overview'))
        summary = sdt('abstract-section:1:abstract:page-break-before',
                      heading + paragraph('Normal', 'Observations of migrating birds'))
        doc = document(self.title, summary)
        self.skip(doc, page(self.first, line('Overview', 95), line('Observations of migrating birds', 112)))

    def test_missing_second_legacy_item_keeps_entire_description_list(self):
        def item(word, sect=''):
            return paragraph('Normal', '', props='<w:ind w:left="360"/>' + sect,
                             content=run('Count', '<w:b/>') + run('  ') + run(word))
        doc = document(self.title, paragraph('Abstract', 'A brief summary'),
                       item('First group'), item('Second group', SECTION))
        keep = [etree.tostring(n) for n in doc[0][2:]]
        result = self.check(doc, page(self.first, line('A brief summary', 120),
                                     line('Count First group', 134, center=311)))
        self.assertEqual(result['abstract_paragraphs'], 1)
        self.assertEqual([etree.tostring(n) for n in doc[0][2:]], keep)
        doc = document(self.title, paragraph('Abstract', 'A brief summary', props=SECTION),
                       item('First group'), item('Last group', SECTION))
        keep = [etree.tostring(n) for n in doc[0][2:]]
        self.check(doc, page(self.first, line('A brief summary', 120),
                             line('Count First group', 134, center=311), line('Count Last group', 147, center=308.5)))
        self.assertEqual([etree.tostring(n) for n in doc[0][2:]], keep)

    def test_width_correction_needs_known_font_and_measurable_justification(self):
        full = 'water water water water water water'
        tail = 'water water water'
        text = ' '.join([full] * 4 + [tail])
        pdf = page(self.first, *(line(full, 121 + 11 * i, center=170) for i in range(4)),
                   line(tail, 165, center=125))
        # Each full reference line is 142 pt wide. Six words in the native
        # default face would require nearly 146 pt. Keep original word flow.
        for c in pdf.chars:
            if c['size'] == 10:
                c['x0'] = 72 + (c['x0'] - 82.5) * 142 / 175
                c['x1'] = 72 + (c['x1'] - 82.5) * 142 / 175
        for family, rpr, expected in [('Times New Roman', '', '97'), ('My Custom Type', '', None),
                                      ('Times New Roman', '<w:rFonts w:ascii="Book Face"/>', None),
                                      ('Times New Roman', '<w:w w:val="90"/>', '90')]:
            with self.subTest(family=family, rpr=rpr):
                doc = document(self.title, paragraph('Abstract', '', props='<w:jc w:val="both"/>',
                                                     content=run(text, rpr)))
                self.check(doc, pdf, styles(family))
                prop = doc[0][1].find('.//' + W + 'w')
                self.assertEqual(prop.get(W + 'val') if prop is not None else None, expected)
