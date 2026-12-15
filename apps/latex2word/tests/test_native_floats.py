"""Only move complete, unambiguous native floats across safe paragraph gaps."""
from io import BytesIO
import json
import unittest

from lxml import etree as ET
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_floats import apply

W = '{http://schemas.openxmlformats.org/wordprocessingml/2006/main}'
WP = 'http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
M = 'http://schemas.openxmlformats.org/officeDocument/2006/math'
BEFORE = 'The first experiment uses equal sample sizes.'
AFTER = 'Independent validation confirms this conclusion.'
A = 'Training scores under controlled conditions'
B = 'Measurements of seasonal temperature variation'
F = 'Distribution of the validation samples'
ROW = 'Primary reading Baseline result'
ROW_B = 'Morning minimum Evening maximum'
PIC = '<w:p><w:r><w:drawing><wp:inline/></w:drawing></w:r></w:p>'
CAP = f'Table 1: {A}'
FIG = f'Figure 1: {F}'
LEAD = 'The methods compared in the first trial rely on Table '
CONTINUATION = ('Repeated assessments then show the same effect',
                'across several independent sets of measurements.',
                'Each experiment uses a different sampling interval',
                'to avoid introducing a bias into the final score.')


def reference(*pages):
    """Small searchable real PDF, each tuple of lines forms a page."""
    writer = PdfWriter()
    font = writer._add_object(DictionaryObject({
        NameObject('/Type'): NameObject('/Font'), NameObject('/Subtype'): NameObject('/Type1'),
        NameObject('/BaseFont'): NameObject('/Helvetica')}))
    for lines in pages:
        page = writer.add_blank_page(width=612, height=792)
        page[NameObject('/Resources')] = DictionaryObject({
            NameObject('/Font'): DictionaryObject({NameObject('/F'): font})})
        stream = DecodedStreamObject()
        commands = []
        for i, line in enumerate(lines):
            left, value = line if isinstance(line, tuple) else (48, line)
            commands.append(f'BT /F 10 Tf {left} {720 - 24 * i} Td ({value}) Tj ET\n')
        stream.set_data(''.join(commands).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(stream)
    pdf = BytesIO()
    writer.write(pdf)
    pdf.seek(0)
    return pdfplumber.open(pdf)


def text(value):
    return f'<w:r><w:t>{value}</w:t></w:r>'


def p(value, style='Normal', prop='', extra=''):
    return (f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{prop}</w:pPr>'
            f'{text(value)}{extra}</w:p>')


def document(xml, columns=1):
    return ET.fromstring(f'<w:document xmlns:w="{W[1:-1]}" xmlns:wp="{WP}" xmlns:m="{M}">'
                         f'<w:body>{xml}<w:sectPr><w:cols w:num="{columns}"/></w:sectPr>'
                         '</w:body></w:document>')


def control(owner, xml):
    return (f'<w:sdt><w:sdtPr><w:tag w:val="tex2word:{owner}"/></w:sdtPr>'
            f'<w:sdtContent>{xml}</w:sdtContent></w:sdt>')


def table(row=ROW, prop=''):
    a, b = row.split(' ', 1)
    return (f'<w:tbl><w:tr><w:tc>{p(a, prop=prop)}</w:tc>'
            f'<w:tc>{p(b)}</w:tc></w:tr></w:tbl>')


def field(code, number):
    return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
            f'<w:r><w:instrText>{code}</w:instrText></w:r>'
            f'<w:r><w:fldChar w:fldCharType="separate"/></w:r>{text(number)}'
            '<w:r><w:fldChar w:fldCharType="end"/></w:r>')


def caption(number, title):
    seq = field(r'SEQ Table \* ARABIC', number)
    return p('Table ', 'Caption', '<w:keepLines/>',
             f'<w:bookmarkStart w:id="{number}" w:name="tab{number}"/>{seq}'
             f'<w:bookmarkEnd w:id="{number}"/>{text(": " + title)}')


def continued_figure():
    picture = PIC.replace('<w:p>', '<w:p><w:pPr><w:keepNext/></w:pPr>')
    title = caption(1, F).replace('Table', 'Figure').replace('tab1', 'fig1')
    return control('figure', picture + title)


class NativeFloats(unittest.TestCase):
    def setUp(self):
        self.styles = ET.Element(W + 'styles')

    def run_apply(self, doc, *pages, disable=None, transfer=None):
        styles = ET.tostring(self.styles)
        body = doc.find(W + 'body')
        originals = set(body)
        if transfer is not None:
            figure, carrier = transfer
            originals.remove(figure)
            originals.add(carrier.find(W + 'sdtContent')[0])
        # Compare the entire original table, allowing only the expected
        # generated paragraph flag to change. Never exempt its cell contents.
        if disable is not None:
            attrs = dict(disable.attrib)
            disable.set(W + 'val', '0')
        elements = {n: ET.tostring(n) for n in doc.iter(
            *(W + t for t in ('tbl', 'drawing', 'instrText', 'bookmarkStart', 'bookmarkEnd',
                              'sdtPr', 'sectPr', 'fldChar', 'br', 'pageBreakBefore')), f'{{{M}}}oMath')}
        if disable is not None:
            disable.attrib.clear()
            disable.attrib.update(attrs)
        values = {n: n.text for n in doc.iter(W + 't', f'{{{M}}}t')}
        with reference(*pages) as pdf:
            result = apply(doc, self.styles, pdf.pages)
            json.dumps(result)
            self.assertFalse(pdf.stream.closed)
            self.assertEqual(ET.tostring(self.styles), styles)
            self.assertEqual(set(body), originals)
            if transfer is not None:
                self.assertEqual(list(carrier.find(W + 'sdtContent')), [figure])
            self.assertEqual(set(doc.iter(W + 't', f'{{{M}}}t')), set(values))
            for item, xml in elements.items():
                self.assertIs(item.getroottree().getroot(), doc)
                self.assertEqual(ET.tostring(item), xml)
            changes = [(n, old) for n, old in values.items() if old != n.text]
            self.assertEqual(len(changes), result['seq_updated'] + result['ref_updated'])
            for n, old in changes:
                self.assertTrue(n.tag == W + 't' and old.isdecimal() and n.text.isdecimal())
            once = ET.tostring(doc)
            again = apply(doc, self.styles, pdf.pages)
            self.assertEqual(again['status'], 'skipped')
            if transfer is not None:
                self.assertEqual((again['floats'], again['matched']), (result['floats'], result['matched']))
            self.assertEqual(ET.tostring(doc), once)
        return result

    def assert_untouched(self, doc, *pages):
        old = ET.tostring(doc)
        self.assertEqual(self.run_apply(doc, *pages)['status'], 'skipped')
        self.assertEqual(ET.tostring(doc), old)

    def test_delayed_table_moves_as_a_unit_before_heading(self):
        formula = '<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>'
        content = p(BEFORE) + formula + p('Discussion', 'Heading1') + p(AFTER)
        bibliography = control('bibliography', p('Article cited above', 'Bibliography'))
        queued = control('page-break:floatpage', table(prop='<w:pageBreakBefore/>'))
        doc = document(content + bibliography + queued + p(CAP, 'Caption'))
        body = doc.find(W + 'body')
        old = list(body)
        flag = next(doc.iter(W + 'pageBreakBefore'))
        result = self.run_apply(doc, (BEFORE,), (ROW, CAP, 'Discussion', AFTER), disable=flag)
        self.assertEqual(result['status'], 'applied')
        self.assertEqual((result['matched'], result['moved']), (1, 1))
        self.assertEqual(result['items'][0]['reference_page'], 2)
        self.assertEqual(list(body), [old[i] for i in (0, 1, 5, 6, 2, 3, 4, 7)])
        self.assertEqual(len(list(doc.iter(W + 'pageBreakBefore'))), 1)
        self.assertEqual(result['floatpage_breaks_disabled'], 1)

    def test_repair_already_placed_queue_only_in_a_proven_body_gap(self):
        # The writer skips empty cells before the first rendered paragraph.
        cells = table(prop='<w:pageBreakBefore/>').replace('<w:tr>', '<w:tr><w:tc><w:p/></w:tc>')
        pair = control('page-break:floatpage', cells) + caption(1, A)
        explicit = control('page-break:clearpage', p('Appendix', 'Heading1', '<w:pageBreakBefore/>'))
        doc = document(p(BEFORE) + pair + p(AFTER) + explicit)
        heading = doc.find(W + 'body')[-2]
        original = ET.tostring(heading)
        flag = next(doc.iter(W + 'pageBreakBefore'))
        result = self.run_apply(doc, (BEFORE, ROW, CAP, AFTER), disable=flag)
        self.assertEqual(result['status'], 'applied')
        self.assertEqual((result['moved'], result['seq_updated'], result['ref_updated']), (0, 0, 0))
        self.assertEqual(ET.tostring(heading), original)
        for pages in (((BEFORE,), (ROW, CAP), (AFTER,)), ((BEFORE, ROW, CAP, AFTER, AFTER),),
                      ((BEFORE, CAP, AFTER),), ((BEFORE, ROW, f'Table 2: {A}', AFTER),)):
            self.assert_untouched(document(p(BEFORE) + pair + p(AFTER)), *pages)
        self.assert_untouched(document(p(BEFORE) + pair + p(AFTER), columns=2), (BEFORE, ROW, CAP, AFTER))
        self.assert_untouched(document(p(BEFORE) + p(AFTER) + explicit + pair), (BEFORE, ROW, CAP, AFTER))

    def test_already_placed_queue_respects_the_same_guards_as_a_move(self):
        queued = control('page-break:floatpage', table(prop='<w:pageBreakBefore/>'))
        pair = queued + caption(1, A)
        for xml in (pair.replace('<w:keepLines/>', '<w:keepNext/><w:keepLines/>'),
                    pair.replace('</w:t>', '</w:t><w:footnoteReference w:id="2"/>', 1),
                    pair.replace('<w:pageBreakBefore/>', '<w:pageBreakBefore/><w:numPr/>'),
                    '<w:p><w:pPr><w:keepNext/></w:pPr><m:oMath/></w:p>' + pair):
            with self.subTest(xml=xml):
                self.assert_untouched(document(p(BEFORE) + xml + p(AFTER)), (BEFORE, ROW, CAP, AFTER))
        # A proposed move with an inconsistent SEQ number must be cancelled atomically.
        self.assert_untouched(document(p(BEFORE) + p(AFTER) + queued + caption(2, A)),
                              (BEFORE, ROW, CAP, AFTER))

    def test_only_the_exact_generated_break_can_be_released(self):
        flag = '<w:pageBreakBefore/>'
        cells = table(prop=flag)
        tagged = control('page-break:floatpage', cells)
        for markup in (cells, control('page-break:newpage', cells), control('page-break:clearpage', cells),
                       control('page-break:floatpage,clearpage', cells),
                       tagged.replace(flag, flag * 2), tagged.replace(flag, '<w:pageBreakBefore w:val="off"/>'),
                       tagged.replace(flag, '<w:pageBreakBefore w:val="1"/>'),
                       tagged.replace('<w:tr>', '<w:tblPr><w:tblStyle w:val="Custom"/></w:tblPr><w:tr>'),
                       tagged.replace('<w:sdtPr>', '<w:sdtPr><w:alias w:val="Custom"/>'),
                       tagged.replace('<w:tr>', '<w:tr><w:tc>' + PIC + '</w:tc>'),
                       tagged.replace('<w:tr>', '<w:tr><w:tc>' + p('Earlier cell') + '</w:tc>')):
            with self.subTest(markup=markup):
                self.assert_untouched(document(p(BEFORE) + markup + caption(1, A) + p(AFTER)),
                                      (BEFORE, ROW, CAP, AFTER))
        # The writer sets an existing paragraph control to an explicit true.
        existing = tagged.replace(flag, '<w:pageBreakBefore w:val="1"/>')
        self.assert_untouched(document(p(BEFORE) + p(AFTER) + existing + caption(1, A)),
                              (BEFORE, ROW, CAP, AFTER))
        self.styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Cell">'
                                    '<w:basedOn w:val="Paged"/></w:style><w:style w:styleId="Paged">'
                                    '<w:pPr><w:pageBreakBefore/></w:pPr></w:style></w:styles>')
        for prop in ('', flag):
            marked = tagged.replace('Normal', 'Cell', 1).replace(flag, prop)
            self.assert_untouched(document(p(BEFORE) + p(AFTER) + marked + caption(1, A)),
                                  (BEFORE, ROW, CAP, AFTER))
        self.styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:docDefaults><w:pPrDefault>'
                                    f'<w:pPr>{flag}</w:pPr></w:pPrDefault></w:docDefaults></w:styles>')
        self.assert_untouched(document(p(BEFORE) + tagged + caption(1, A) + p(AFTER)),
                              (BEFORE, ROW, CAP, AFTER))

    def test_figure_moves_with_its_control_and_native_keeps(self):
        figure = control('figure', PIC + p(FIG, 'Caption'))
        for xml in (figure, PIC + p(FIG, 'Caption')):
            with self.subTest(xml=xml):
                doc = document(p(BEFORE) + p(AFTER) + xml)
                body = doc.find(W + 'body')
                original = list(body)
                result = self.run_apply(doc, (BEFORE, FIG, AFTER))
                self.assertEqual((result['moved'], result['keep_properties']), (1, 2))
                self.assertIs(body[1], original[2])
                self.assertIs(body[-2], original[1])
                self.assertEqual(len(list(doc.iter(W + 'keepNext'))), 1)
                self.assertEqual(len(list(doc.iter(W + 'keepLines'))), 1)
                self.assertFalse(list(doc.iter(W + 'pageBreakBefore', W + 'br')))

    def test_figure_before_dominant_continuation_keeps_paragraph_and_fields_whole(self):
        # The cached REF changes between formats. Only the result digit differs.
        paragraph = p(LEAD, extra=field(r'REF tab2 \h', 4) + text(' for input. ' + ' '.join(CONTINUATION)))
        pages = ((BEFORE, LEAD + '3 for input.', '1'), (FIG, *CONTINUATION, AFTER))
        for delayed in (True, False):
            end = (p(AFTER), continued_figure())
            doc = document(p(BEFORE) + paragraph + ''.join(end if delayed else reversed(end)))
            body = doc.find(W + 'body')
            before, split = body[:2]
            figure = body.find(W + 'sdt')
            originals = [ET.tostring(node) for node in (split, figure)]
            result = self.run_apply(doc, *pages)
            self.assertEqual((result['moved'], result['seq_updated'], result['ref_updated']), (1, 0, 0))
            self.assertEqual(list(body[:3]), [before, figure, split])
            self.assertEqual([ET.tostring(node) for node in (split, figure)], originals)
            self.assertEqual(result['items'][0]['paragraph_indices'], [0, 1])
            self.assertEqual(result['items'][0]['anchor'], 'paragraph continuation')

    def test_continuation_only_allows_a_verified_field_result_to_differ(self):
        first = (BEFORE, LEAD + '3')
        second = (FIG, *CONTINUATION, AFTER)
        for result in (text('3'), text('4'), field(r'REF tab2 \r', 4), field('PAGEREF tab2', 4)):
            with self.subTest(result=result):
                paragraph = p(LEAD, extra=result + text(' '.join(CONTINUATION)))
                doc = document(p(BEFORE) + paragraph + continued_figure() + p(AFTER))
                if result == text('3'):
                    record = self.run_apply(doc, first, second)['items'][0]
                    self.assertEqual((record['before_index'], record['paragraph_indices']), (1, [0, 1]))
                    self.assertGreaterEqual(record['continuation_chars'], 2 * record['prefix_chars'])
                else:
                    self.assert_untouched(doc, first, second)

    def test_numeric_punctuation_must_agree_across_the_whole_split_paragraph(self):
        for actual, printed in [('1.2%', '12%'), ('-10%', '+10%'), ('10%', '10')]:
            with self.subTest(actual=actual):
                doc = document(p(BEFORE) + p(LEAD + actual + ' ' + ' '.join(CONTINUATION))
                               + continued_figure() + p(AFTER))
                self.assert_untouched(doc, (BEFORE, LEAD + printed), (FIG, *CONTINUATION, AFTER))

    def test_continuation_needs_unbroken_text_on_both_pages_and_a_clear_majority(self):
        first = (BEFORE, LEAD)
        second = (FIG, *CONTINUATION, AFTER)
        xml = p(BEFORE) + p(LEAD + ' '.join(CONTINUATION)) + continued_figure() + p(AFTER)
        for pages in ((first + ('unrelated text',), second),
                      ((BEFORE, LEAD.replace('trial', 'study')), second),
                      (first, (FIG, 'Other prose', *CONTINUATION, AFTER)),
                      (first, (FIG + ' ' + CONTINUATION[0], *CONTINUATION[1:], AFTER)),
                      (first, (FIG, *CONTINUATION, 'Other prose ' + AFTER)),
                      (first, (FIG, *CONTINUATION[:-1], AFTER)),
                      (first, (FIG, *CONTINUATION, 'Other prose', AFTER)),
                      ((BEFORE, LEAD, *CONTINUATION[:2]), (FIG, *CONTINUATION[2:], AFTER)),
                      (first, ('Figure 2: ' + F, *CONTINUATION, AFTER)),
                      (first, second, (AFTER,))):
            with self.subTest(pages=pages):
                self.assert_untouched(document(xml), *pages)
        self.assert_untouched(document(xml, columns=2), first, second)

    def test_continuation_never_crosses_protected_boundaries_or_breaks_keep_chains(self):
        paragraph = p(LEAD + ' '.join(CONTINUATION))
        figure = continued_figure()
        for flag in ('keepNext', 'keepLines'):
            no_keep = figure.replace(f'<w:{flag}/>', f'<w:{flag} w:val="0"/>')
            self.assert_untouched(document(p(BEFORE) + paragraph + no_keep + p(AFTER)),
                                  (BEFORE, LEAD), (FIG, *CONTINUATION, AFTER))
        for pair in (p(BEFORE, prop='<w:keepNext/>') + paragraph,
                     p(BEFORE, 'Heading1') + paragraph,
                     p(BEFORE) + p('', prop='<w:sectPr/>') + paragraph,
                     p(BEFORE, extra='<w:bookmarkStart w:id="7" w:name="section"/>')
                     + p(LEAD + ' '.join(CONTINUATION), extra='<w:bookmarkEnd w:id="7"/>'),
                     p(BEFORE, extra='<w:r><w:fldChar w:fldCharType="begin"/></w:r>')
                     + p(LEAD + ' '.join(CONTINUATION), extra='<w:r><w:fldChar w:fldCharType="end"/></w:r>'),
                     p(BEFORE) + paragraph.replace('</w:p>', '<w:r><w:footnoteReference w:id="2"/></w:r></w:p>')):
            with self.subTest(pair=pair):
                self.assert_untouched(document(pair + figure + p(AFTER)),
                                      (BEFORE, LEAD), (FIG, *CONTINUATION, AFTER))

    def test_table_above_only_when_rows_identify_the_side(self):
        doc = document(p(BEFORE) + p(AFTER) + table() + p(CAP, 'Caption'), columns=2)
        body = doc.find(W + 'body')
        original = list(body)
        result = self.run_apply(doc, (BEFORE, CAP, ROW, AFTER))
        self.assertEqual((result['moved'], result['captions_reordered']), (0, 1))
        self.assertEqual(list(body), [original[i] for i in (0, 1, 3, 2, 4)])
        self.assertEqual([ET.QName(x).localname for x in body[2].find(W + 'pPr')],
                         ['pStyle', 'keepNext', 'keepLines'])
        for lines in ((ROW, CAP, ROW), (CAP,), (ROW, CAP, CAP), (ROW, 'Table 1: Different caption')):
            with self.subTest(lines=lines):
                self.assert_untouched(document(table() + p(CAP, 'Caption')), lines)

    def test_malformed_pairs_and_ambiguous_captions_are_skipped(self):
        pair = table() + p(CAP, 'Caption')
        for xml in (pair + table(), pair + pair, pair + p(CAP, 'Caption'), PIC + p(CAP, 'Caption'),
                    control('unknown', pair), table() + p(CAP),
                    PIC.replace('wp:inline', 'wp:anchor') + p(FIG, 'Caption')):
            with self.subTest(xml=xml):
                self.assert_untouched(document(xml), (CAP, ROW, FIG))
        self.assert_untouched(document(pair), (ROW, CAP), (ROW, CAP))

    def test_column_evidence_must_come_from_the_caption_column(self):
        doc = document(table() + p(CAP, 'Caption'), columns=2)
        self.assert_untouched(doc, ((320, CAP), ROW))
        result = self.run_apply(doc, ((320, CAP), (320, ROW)))
        self.assertEqual(result['captions_reordered'], 1)

    def test_flipping_adjacent_captions_must_not_join_tables(self):
        xml = table() + p(CAP, 'Caption') + table(ROW_B) + p(f'Table 2: {B}', 'Caption')
        for lines, expected in (((CAP, ROW, f'Table 2: {B}', ROW_B), 2),
                                ((CAP, ROW, ROW_B, f'Table 2: {B}'), 0)):
            with self.subTest(lines=lines):
                doc = document(xml)
                self.assertEqual(self.run_apply(doc, lines)['captions_reordered'], expected)
                for tbl in doc.iter(W + 'tbl'):
                    self.assertNotEqual(tbl.getnext().tag, W + 'tbl')

    def test_locked_or_bound_controls_and_unknown_inner_content_are_untouched(self):
        figure = control('figure', PIC + p(FIG, 'Caption'))
        for marker in ('<w:lock w:val="sdtLocked"/>', '<w:dataBinding/>', '<w:tag w:val="extra"/>'):
            protected = figure.replace('<w:sdtPr>', '<w:sdtPr>' + marker)
            self.assert_untouched(document(p(BEFORE) + p(AFTER) + protected), (BEFORE, FIG, AFTER))
        inner = control('unknown', p('protected cell'))
        doc = document(table().replace('</w:tc>', inner + '</w:tc>', 1) + p(CAP, 'Caption'))
        self.assert_untouched(doc, (CAP, ROW))

    def test_known_top_table_keeps_its_existing_control(self):
        tagged = control('table:1:top:1', p(CAP, 'Caption') + table())
        doc = document(p(BEFORE) + p(AFTER) + tagged)
        body = doc.find(W + 'body')
        sdt = body[2]
        original = list(sdt.find(W + 'sdtContent'))
        result = self.run_apply(doc, (BEFORE, CAP, ROW, AFTER))
        self.assertEqual((result['moved'], result['keep_properties']), (1, 2))
        self.assertIs(body[1], sdt)
        self.assertEqual(list(sdt.find(W + 'sdtContent')), original)

    def test_ambiguous_or_reversed_anchors_do_not_move_a_table(self):
        pair = table() + p(CAP, 'Caption', '<w:keepLines/>')
        for lines in ((BEFORE, ROW, CAP, AFTER, AFTER), (AFTER, CAP, BEFORE),
                      (AFTER, ROW, CAP, BEFORE), (BEFORE, ROW, CAP), (ROW, CAP, AFTER)):
            with self.subTest(lines=lines):
                self.assert_untouched(document(p(BEFORE) + p(AFTER) + pair), lines)
        for xml in (p(BEFORE) * 2 + p(AFTER), p(BEFORE) + p('Unmatched text') + p(AFTER),
                    p(BEFORE, prop='<w:keepNext/>') + p(AFTER)):
            self.assert_untouched(document(xml + pair), (BEFORE, ROW, CAP, AFTER))

    def test_safe_permutation_updates_only_simple_linked_numeric_caches(self):
        body = p(BEFORE, extra=field(r'REF tab2 \h', 2)) + p(AFTER, extra=field('REF tab1', 1))
        doc = document(body + table() + caption(1, A) + table(ROW_B) + caption(2, B))
        xml = doc.find(W + 'body')
        original = list(xml)
        result = self.run_apply(doc, (BEFORE, ROW_B, f'Table 1: {B}', AFTER, ROW, f'Table 2: {A}'))
        self.assertEqual((result['moved'], result['seq_updated'], result['ref_updated']), (1, 2, 2))
        self.assertEqual(list(xml), [original[i] for i in (0, 4, 5, 1, 2, 3, 6)])
        self.assertEqual([x.text for x in doc.iter(W + 't') if (x.text or '').isdigit()],
                         ['1', '1', '2', '2'])

    def test_unsafe_counter_or_reference_cancels_the_whole_permutation(self):
        pair = table() + caption(1, A) + table(ROW_B) + caption(2, B)
        lines = (BEFORE, ROW_B, f'Table 1: {B}', AFTER, ROW, f'Table 2: {A}')
        prefix = p(BEFORE) + p(AFTER)
        for code in (field(r'REF tab2 \r', 2), field(r'REF tab2 \h', 1), field('REF tab2', 'II'),
                     field('REF tab2', 2).replace('w:fldCharType="begin"', 'w:fldCharType="begin" w:fldLock="1"'),
                     '<w:fldSimple w:instr="REF tab2"/>', text('See Table ') + text('2'),
                     '<w:bookmarkStart w:id="9" w:name="TAB2"/><w:bookmarkEnd w:id="9"/>'):
            with self.subTest(code=code):
                self.assert_untouched(document(p('', extra=code) + prefix + pair), lines)
        for invalid in (pair.replace('ARABIC', 'ROMAN', 1), pair.replace('w:id="1"', 'w:id="2"'),
                        pair.replace('w:fldCharType="begin"', 'w:fldCharType="begin" w:fldLock="1"', 1),
                        pair.replace('SEQ Table', r'SEQ Table \r 8', 1)):
            with self.subTest(invalid=invalid):
                self.assert_untouched(document(prefix + invalid), lines)

    def test_no_crossing_sections_controls_or_page_breaks(self):
        pair = table() + p(CAP, 'Caption', '<w:keepLines/>')
        self.styles = ET.fromstring(f'<w:styles xmlns:w="{W[1:-1]}"><w:style w:styleId="Special">'
                                    '<w:pPr><w:pageBreakBefore/></w:pPr></w:style></w:styles>')
        for barrier in (p('', prop='<w:sectPr/>'), p('', prop='<w:pageBreakBefore/>'),
                        p('', extra='<w:r><w:br w:type="column"/></w:r>'), p('', 'Special'),
                        control('page-break:clearpage', p('Page')), control('unknown', p('Internal')),
                        '<w:altChunk/>', '<w:ins/>', p('', extra=field('PAGE', 1))):
            with self.subTest(barrier=barrier):
                self.assert_untouched(document(p(BEFORE) + p(AFTER) + barrier + pair),
                                      (BEFORE, ROW, CAP, AFTER))

    def test_no_move_inside_open_ranges_even_with_distant_endpoints(self):
        pair = table() + p(CAP, 'Caption')
        for start, end in (('<w:bookmarkStart w:id="4" w:name="x"/>', '<w:bookmarkEnd w:id="4"/>'),
                           ('<w:commentRangeStart w:id="4"/>', '<w:commentRangeEnd w:id="4"/>'),
                           ('<w:permStart w:id="4"/>', '<w:permEnd w:id="4"/>'),
                           ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>',
                            '<w:r><w:fldChar w:fldCharType="end"/></w:r>')):
            with self.subTest(start=start):
                doc = document(p('', extra=start) + p(BEFORE) + p(AFTER) + pair + p('', extra=end))
                self.assert_untouched(doc, (BEFORE, CAP, ROW, AFTER))

    def test_no_override_of_explicit_negative_hints(self):
        image = PIC.replace('<w:p>', '<w:p><w:pPr><w:keepNext w:val="0"/></w:pPr>')
        self.assert_untouched(document(image + p(FIG, 'Caption', '<w:keepLines w:val="false"/>')), (FIG,))

    def test_tail_stops_before_the_carrier_when_the_last_table_really_is_last(self):
        figure = control('figure', table('Listing sample') + p(FIG, 'Caption'))
        first = table() + p(CAP, 'Caption')
        last = table(ROW_B) + control('page-break-after:clearpage', caption(2, B))
        doc = document(figure + first + last)
        body = doc.find(W + 'body')
        original = list(body)
        result = self.run_apply(doc, (ROW, CAP), (FIG,), (ROW_B, f'Table 2: {B}'))
        self.assertEqual((result['moved'], result['trailing_clearpages_transferred']), (1, 0))
        self.assertEqual(list(body), [original[i] for i in (1, 2, 0, 3, 4, 5)])

    def test_trailing_clearpage_stays_last_around_the_whole_figure(self):
        figure = control('figure', table('Listing sample') + p(FIG, 'Caption'))
        first = table() + p(CAP, 'Caption')
        second = table(ROW_B) + control('page-break-after:clearpage', caption(2, B))
        for xml in (figure + first + second, first + figure + second):
            doc = document(xml)
            body = doc.find(W + 'body')
            fig, carrier = body.findall(W + 'sdt')
            cap = carrier.find(W + 'sdtContent')[0]
            original = [node for node in body if node is not fig]
            result = self.run_apply(doc, (ROW, CAP), (ROW_B, f'Table 2: {B}'), (FIG,),
                                    transfer=(fig, carrier))
            self.assertEqual((result['moved'], result['trailing_clearpages_transferred']), (1, 1))
            self.assertEqual((result['seq_updated'], result['ref_updated']), (0, 0))
            self.assertEqual(list(body), original[:-2] + [cap] + original[-2:])

    def test_tail_transfer_requires_unique_final_pages_and_an_unprotected_boundary(self):
        figure = control('figure', PIC.replace('<w:p>', '<w:p><w:pPr><w:keepNext/></w:pPr>')
                         + p(FIG, 'Caption', '<w:keepLines/>'))
        last = table() + control('page-break-after:clearpage', caption(1, A))
        for pages in (((ROW, CAP, FIG),), ((ROW, CAP), (FIG,), (AFTER,)),
                      ((ROW, CAP), (FIG,), (FIG,)), ((ROW, CAP), (AFTER,), (FIG,)),
                      ((ROW, CAP), (FIG, f'Table 2: {B}')), ((CAP,), (FIG,)),
                      ((ROW, CAP), (f'Figure 2: {F}',)), ((FIG,), (ROW, CAP))):
            self.assert_untouched(document(figure + last), *pages)
        for xml in (figure + last + p('Epilogue'), figure + p('Interruption') + last,
                    figure.replace('<w:sdtPr>', '<w:sdtPr><w:alias w:val="Custom"/>') + last,
                    figure + last.replace('Table </w:t>', 'Table </w:t><w:endnoteReference w:id="2"/>'),
                    figure + last.replace('<w:sdtPr>', '<w:sdtPr><w:lock w:val="sdtLocked"/>'),
                    figure + last.replace('<w:sdtPr>', '<w:sdtPr><w:id w:val="3"/>'),
                    figure + last.replace('<w:keepLines/>', '<w:keepNext/><w:keepLines/>'),
                    figure + last.replace('page-break-after:clearpage', 'page-break-after:newpage'),
                    figure + last.replace('<w:keepLines/>', '<w:keepLines/><w:pageBreakBefore/>')):
            with self.subTest(xml=xml):
                self.assert_untouched(document(xml), (ROW, CAP), (FIG,))
        self.assert_untouched(document(figure + last, columns=2), (ROW, CAP), (FIG,))
        self.assert_untouched(document(p(AFTER) + figure + last), (ROW, CAP), (FIG, AFTER))

    def test_empty_or_unreadable_reference_is_a_noop(self):
        doc = document(table() + p(CAP, 'Caption'))
        old = ET.tostring(doc)
        for pages in ([], [object()]):
            self.assertEqual(apply(doc, self.styles, pages)['status'], 'skipped')
            self.assertEqual(ET.tostring(doc), old)
        self.assertEqual(apply(document(''), self.styles, [])['status'], 'skipped')


if __name__ == '__main__':
    unittest.main()
