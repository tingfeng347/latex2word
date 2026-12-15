"""Local block calibration must leave the native document structure intact."""

import json
import unittest
from io import BytesIO

import pdfplumber
from lxml import etree
from pdfplumber.utils.exceptions import PdfminerException
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_blocks import W, apply


def _xml(text):
    return etree.fromstring(f'<w:root xmlns:w="{W[1:-1]}">{text}</w:root>')[0]


def _p(style, text, props=''):
    p = _xml(f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{props}</w:pPr></w:p>')
    for i, line in enumerate(text.split('\n')):
        if i:
            p.append(_xml('<w:r><w:br/></w:r>'))
        etree.SubElement(etree.SubElement(p, W + 'r'), W + 't').text = line
    return p


def _page(lines, *, x=72, y=720, step=12, size=10, face='Courier'):
    return [(x, y - step * i, line, size, face) for i, line in enumerate(lines)]


class NativeBlocksTests(unittest.TestCase):
    def setUp(self):
        self.doc = _xml(
            '<w:document><w:body><w:sectPr><w:pgSz w:w="12240"/>'
            '<w:pgMar w:left="1440" w:right="1440"/><w:cols w:num="2" w:space="360"/>'
            '</w:sectPr></w:body></w:document>'
        )
        self.body = self.doc[0]
        self.styles = _xml(
            '<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/>'
            '</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>'
            '<w:spacing w:line="240" w:lineRule="atLeast"/>'
            '</w:pPr></w:pPrDefault></w:docDefaults><w:style w:styleId="Normal"/>'
            '<w:style w:styleId="PlainVerbatim"><w:basedOn w:val="Normal"/>'
            '<w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
            '<w:sz w:val="16"/></w:rPr></w:style></w:styles>'
        )
        self.code = ['if status_ready:', '    submit_result()', '    print(answer)']

    def pages(self, *pages, scale=100):
        writer = PdfWriter()
        for rows in pages:
            page = writer.add_blank_page(width=612, height=792)
            fonts = DictionaryObject()
            ops = []
            for x, y, text, size, face in rows:
                name = NameObject('/' + face)
                if name not in fonts:
                    fonts[name] = writer._add_object(
                        DictionaryObject(
                            {
                                NameObject('/Type'): NameObject('/Font'),
                                NameObject('/Subtype'): NameObject('/Type1'),
                                NameObject('/Encoding'): NameObject('/WinAnsiEncoding'),
                                NameObject('/BaseFont'): name,
                            }
                        )
                    )
                ops.append(f'BT {name} {size} Tf {scale} Tz {x} {y} Td <{text.encode("cp1252").hex()}> Tj ET')
            page[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): fonts})
            stream = DecodedStreamObject()
            stream.set_data('\n'.join(ops).encode('ascii'))
            page[NameObject('/Contents')] = writer._add_object(stream)
        buffer = BytesIO()
        writer.write(buffer)
        self.pdf = self.enterContext(pdfplumber.open(buffer))
        return self.pdf.pages

    def unchanged(self, pages):
        before = etree.tostring(self.doc), etree.tostring(self.styles)
        report = apply(self.doc, self.styles, pages)
        self.assertEqual(report['status'], 'skipped', report)
        self.assertEqual(before, (etree.tostring(self.doc), etree.tostring(self.styles)))

    def test_verbatim_is_local_reflowable_and_idempotent(self):
        nodes = [_p('PlainVerbatim', t) for t in self.code]
        self.body[:0] = nodes
        style = etree.tostring(self.styles)
        pages = self.pages(_page(self.code, step=11, size=9), scale=85)
        report = apply(self.doc, self.styles, pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'applied', report)
        self.assertEqual(report['changed_paragraphs'], 3)
        self.assertEqual([t.text for t in self.doc.iter(W + 't')], self.code)
        self.assertEqual([s.get(W + 'val') for s in self.doc.iter(W + 'sz')], ['18'] * 3)
        self.assertEqual([s.get(W + 'line') for s in self.doc.iter(W + 'spacing')], ['220'] * 3)
        self.assertIsNone(self.doc.find('.//' + W + 'br'))
        self.assertEqual(etree.tostring(self.styles), style)
        self.assertFalse(self.pdf.stream.closed)
        self.unchanged(pages)

    def test_quotation_retains_commands_emphasis_and_existing_breaks(self):
        lines = ['one option', 'another option', 'final option']
        p = _p('Quote', '\\layoutcmd ' + '\n'.join(lines), '<w:jc w:val="both"/>')
        p[1].insert(0, _xml('<w:rPr><w:i/></w:rPr>'))
        runs = [etree.tostring(e) for e in list(p)[1:]]
        self.body.insert(0, p)
        pages = self.pages(_page(lines[:1], x=96) + _page(lines[1:], x=84, y=708))
        result = apply(self.doc, self.styles, pages)
        self.assertEqual(result['status'], 'applied', result)
        self.assertEqual(p[0].find(W + 'spacing').get(W + 'line'), '240')
        self.assertEqual(p[0].find(W + 'ind').get(W + 'left'), '240')
        self.assertEqual([etree.tostring(e) for e in list(p)[1:]], runs)
        self.assertEqual(p[0][-1].tag, W + 'jc')

    def test_numbered_items_and_aligned_other_column(self):
        text = ['Check the latest reading', 'Adjust the sample size', 'Verify the result']
        num = '<w:numPr><w:ilvl w:val="0"/><w:numId w:val="11"/></w:numPr>'
        self.body[:0] = [_p('Normal', s, num) for s in text]
        numbering = [etree.tostring(n) for n in self.doc.iter(W + 'numPr')]
        pages = self.pages(
            _page([f'{i}. {s}' for i, s in enumerate(text, 1)], x=90) + _page(['Other column'] * 3, x=330)
        )
        report = apply(self.doc, self.styles, pages)
        self.assertEqual(report['changed_paragraphs'], 3, report)
        self.assertEqual(numbering, [etree.tostring(n) for n in self.doc.iter(W + 'numPr')])
        self.unchanged(pages)

    def test_unmatched_duplicate_partial_and_cross_page_references(self):
        self.body[:0] = [_p('SourceCode', s) for s in self.code]
        lines = _page(self.code)
        self.unchanged([])
        self.unchanged(self.pages(lines, lines))
        self.unchanged(self.pages(lines[:-1]))
        self.unchanged(self.pages(lines[:1], lines[1:]))
        self.unchanged(self.pages(lines[:1] + _page(self.code[1:], x=340, y=708)))
        self.unchanged(self.pages(_page(self.code, step=28)))
        self.unchanged(self.pages(lines[:2] + _page(self.code[-1:], y=695)))

    def test_protected_paragraphs_never_supply_anchors(self):
        text = '\n'.join(self.code)
        pages = self.pages(_page(self.code))
        self.body[:0] = [
            _p(s, text)
            for s in (
                'Normal',
                'Heading2',
                'Title',
                'Abstract',
                'Author',
                'Caption',
                'Bibliography',
                'FootnoteText',
            )
        ]
        self.body.insert(0, _p('SourceCode', text))  # before the first heading
        for prop in (
            '<w:outlineLvl w:val="2"/>',
            '<w:sectPr/>',
            '<w:spacing w:line="300"/>',
            '<w:keepNext/>',
            '<w:pageBreakBefore/>',
        ):
            self.body.insert(-1, _p('SourceCode', text, prop))
        for child in ('drawing', 'footnoteReference', 'fldChar', 'object', 'instrText'):
            p = _p('SourceCode', text)
            etree.SubElement(p[1], W + child)
            self.body.insert(-1, p)
        for wrapper in ('tbl', 'sdt'):
            node = etree.Element(W + wrapper)
            node.append(_p('SourceCode', text))
            self.body.insert(-1, node)
        self.unchanged(pages)

    def test_large_explicit_run_and_custom_style_are_preserved(self):
        p = _p('Quote', '\n'.join(self.code))
        p[1].insert(0, _xml('<w:rPr><w:sz w:val="34"/></w:rPr>'))
        self.body.insert(0, p)
        pages = self.pages(_page(self.code))
        self.unchanged(pages)
        self.body[0] = _p('Quote', '\n'.join(self.code))
        self.styles.append(_xml('<w:style w:styleId="Quote"><w:basedOn w:val="Heading1"/></w:style>'))
        self.unchanged(pages)

    def test_late_pdf_failure_is_atomic(self):
        self.body[:0] = [_p('SourceCode', t) for t in self.code]
        self.unchanged(self.pages(_page(self.code)) + [object()])

    def test_source_in_normal_requires_a_monospaced_block_and_preserves_manual_breaks(self):
        lines = ['```python', 'validate_item() once', 'store_final_result()']
        p = _p('Normal', '\n'.join(lines), '<w:jc w:val="both"/>')
        self.body.insert(0, p)
        original = etree.tostring(p)
        self.unchanged(self.pages(_page(lines, face='Times-Roman')))
        # A single long space separates two pieces of the second line.
        rows = _page([lines[0], 'validate_item()', lines[2]], x=84) + _page(['once'], x=189, y=708)
        report = apply(self.doc, self.styles, self.pages(rows))
        self.assertEqual(report['changed_paragraphs'], 1, report)
        self.assertEqual([t.text for t in p.iter(W + 't')], lines)
        self.assertEqual(len(list(p.iter(W + 'br'))), 2)
        self.assertEqual(report['changed_runs'], 0)
        spacing = p[0].find(W + 'spacing')
        self.assertEqual(spacing.attrib, {W + 'line': '240', W + 'lineRule': 'exact'})
        p[0].remove(spacing)
        self.assertEqual(etree.tostring(p), original)

    def test_wrapped_normal_source_keeps_font_and_both_edges(self):
        # Three equally inset PDF lines from one proportional, reflowable run.
        lines = ['```sample ' + 'x' * 24, 'next part ' + 'y' * 24, 'last part ' + 'z' * 24]
        p = _p('Normal', ' '.join(lines), '<w:spacing w:after="110"/><w:jc w:val="both"/>')
        self.body.insert(0, p)
        self.styles[0][0][0].append(_xml('<w:rFonts w:ascii="Times New Roman"/>'))
        run = etree.tostring(p[1])
        result = apply(self.doc, self.styles, self.pages(_page(lines, x=82.5, step=11)))
        self.assertEqual(result['changed_paragraphs'], 1, result)
        self.assertEqual(result['blocks'][0]['indent'], {})
        self.assertEqual(result['blocks'][0]['run_properties'], {})
        self.assertIsNone(p[0].find(W + 'ind'))
        self.assertEqual(p[0].find(W + 'spacing').get(W + 'line'), '220')
        self.assertEqual(p[0].find(W + 'spacing').get(W + 'after'), '110')
        self.assertEqual([etree.tostring(n) for n in p[1:]], [run])

    def test_source_cannot_enlarge_or_assume_default_metrics(self):
        lines = ['```python', 'validate_item() once', 'store_final_result()']
        self.body.insert(0, _p('Normal', ' '.join(lines)))
        self.unchanged(self.pages(_page(lines, size=11)))
        self.unchanged(self.pages(_page(lines, step=13)))
        pages = self.pages(_page(lines))
        spacing = self.styles.find('.//' + W + 'spacing')
        spacing.set(W + 'lineRule', 'auto')
        self.unchanged(pages)
        spacing.set(W + 'lineRule', 'atLeast')
        size = self.styles.find('.//' + W + 'sz')
        size.getparent().remove(size)
        self.unchanged(pages)

    def test_verbatim_does_not_widen_existing_cells(self):
        self.body[:0] = [_p('PlainVerbatim', line) for line in self.code]
        # At 100% the reference cell is 5.4 pt, wider than the style's 4.8 pt.
        report = apply(self.doc, self.styles, self.pages(_page(self.code, step=11, size=9)))
        self.assertEqual(report['changed_paragraphs'], 3, report)
        self.assertEqual(report['changed_runs'], 0)
        self.assertIsNone(self.doc.find('.//' + W + 'rPr'))

    def test_nearby_source_columns_are_not_concatenated(self):
        self.body[-1].find(W + 'cols').set(W + 'space', '240')
        # Left column ends at 300 pt and the right one starts at 312 pt.
        lines = ['```python', 'validate_item() once', 'store_final_result()']
        self.body.insert(0, _p('Normal', '\n'.join(lines)))
        rows = _page([lines[0], 'validate_item()', lines[2]], x=207) + _page(['once'], x=312, y=708)
        self.unchanged(self.pages(rows))

    def test_no_pitch_from_other_numbering_or_other_section(self):
        items = ['Outdoor observations', 'Indoor observations', 'Night observations']
        self.body[:0] = [
            _p('Normal', t, f'<w:numPr><w:numId w:val="{i}"/></w:numPr>') for i, t in enumerate(items, 1)
        ]
        self.unchanged(self.pages(_page(items)))
        single = _p('SourceCode', 'record_summary()')
        self.body[:3] = [_p('SourceCode', '\n'.join(self.code)), _p('Normal', '', '<w:sectPr/>'), single]
        frozen = etree.tostring(single)
        report = apply(self.doc, self.styles, self.pages(_page(self.code + ['record_summary()'])))
        self.assertEqual(report['changed_paragraphs'], 1, report)
        self.assertEqual(etree.tostring(single), frozen)

    def test_only_anchored_individual_codes_borrow_repeated_pitch(self):
        first = _p('SourceCode', 'record_summary()')
        missing = _p('SourceCode', 'not_in_reference()')
        self.body[:0] = [
            first,
            _p('Normal', 'context'),
            _p('SourceCode', '\n'.join(self.code)),
            _p('Normal', 'other context'),
            missing,
        ]
        frozen = etree.tostring(missing)
        report = apply(self.doc, self.styles, self.pages(_page(['record_summary()'] + self.code)))
        self.assertEqual(report['changed_paragraphs'], 2, report)
        self.assertEqual(report['blocks'][0]['pitch_source'], 'matching_blocks')
        self.assertEqual(etree.tostring(missing), frozen)

    def test_description_shape_preserves_term_indent_and_excludes_abstract(self):
        def description(label):
            p = _p('Normal', label, '<w:spacing w:after="50"/><w:ind w:left="360"/>')
            p[1].insert(0, _xml('<w:rPr><w:b/></w:rPr>'))
            p.extend([_xml('<w:r><w:t>  </w:t></w:r>'), _xml('<w:r><w:t>samples taken weekly</w:t></w:r>')])
            return p

        abstract, item = description('Abstract'), description('Pacific')
        self.body[:0] = [_p('Abstract', 'Study design'), abstract, _p('Heading1', 'Methods'), item]
        frozen = etree.tostring(abstract), etree.tostring(item[1])
        rows = _page(['Abstract samples', 'taken weekly', 'Pacific samples', 'taken weekly'])
        result = apply(self.doc, self.styles, self.pages(rows))
        self.assertEqual(result['changed_paragraphs'], 1, result)
        self.assertEqual(frozen, (etree.tostring(abstract), etree.tostring(item[1])))
        self.assertEqual(item[0].find(W + 'ind').get(W + 'left'), '360')
        self.assertEqual(item[0].find(W + 'spacing').get(W + 'after'), '50')

    def test_preformatted_and_duplicate_blocks_stay_unchanged(self):
        lines = '\n'.join(self.code)
        pages = self.pages(_page(self.code))
        self.body[:0] = [_p('SourceCode', lines), _p('Normal', 'in between'), _p('SourceCode', lines)]
        self.unchanged(pages)
        self.body[:3] = [_p('SourceCode', lines)]
        self.body[0][1].insert(0, _xml('<w:rPr><w:rStyle w:val="CustomCode"/></w:rPr>'))
        self.unchanged(pages)
        self.body[0] = _p('Normal', '```' + lines, '<w:spacing w:line="337" w:lineRule="exact"/>')
        self.unchanged(pages)

    def test_nonunique_prefix_does_not_justify_partial_quote_match(self):
        self.body.insert(0, _p('Quote', '\\cmd Unrelated words ' + '\n'.join(self.code)))
        self.unchanged(self.pages(_page(self.code)))

    def test_small_commands_are_anchored_by_the_full_sequence(self):
        lines = ['\\init', 'x()']
        self.body[:0] = [_p('SourceCode', s) for s in lines]
        self.unchanged(self.pages(_page(lines)))
        self.body.insert(-1, _p('SourceCode', 'finish_safely()'))
        report = apply(self.doc, self.styles, self.pages(_page(lines + ['finish_safely()'])))
        self.assertEqual(report['changed_paragraphs'], 3, report)

    def test_bullet_glyph_and_body_establish_hanging_indent_in_the_right_column(self):
        items = ['Choose the first entry', 'Choose the second entry', 'Select another entry']
        self.body[:0] = [_p('Normal', t, '<w:numPr><w:numId w:val="5"/></w:numPr>') for t in items]
        rows = _page(['• ' + t for t in items], x=330)
        result = apply(self.doc, self.styles, self.pages(rows))
        self.assertEqual(result['changed_paragraphs'], 3, result)
        for p in self.body[:-1]:
            indent = p[0].find(W + 'ind')
            self.assertEqual(indent.get(W + 'left'), '540')
            self.assertEqual(indent.get(W + 'hanging'), '240')

    def test_code_changed_operators_and_custom_normal_are_not_overridden(self):
        lines = ['```python', 'if a != b:', '    record_difference()']
        self.body.insert(0, _p('Normal', '\n'.join(lines)))
        self.unchanged(self.pages(_page([s.replace('!=', '==') for s in lines])))
        self.styles[1].append(_xml('<w:rPr><w:rFonts w:ascii="Custom"/></w:rPr>'))
        self.unchanged(self.pages(_page(lines)))

    def test_reference_advance_and_size_are_independent_of_row_height(self):
        self.body[:0] = [_p('PlainVerbatim', line) for line in self.code]
        pages = self.pages(_page(self.code, size=9, step=11), scale=85)
        report = apply(self.doc, self.styles, pages)
        self.assertEqual(report['changed_runs'], 3, report)
        for p in self.body[:-1]:
            self.assertEqual(p[0].find(W + 'spacing').get(W + 'line'), '220')
            self.assertEqual(p.find('.//' + W + 'sz').get(W + 'val'), '18')
            self.assertEqual(p.find('.//' + W + 'w').get(W + 'val'), '85')

    def test_lazy_pdfminer_error_after_last_match_rolls_back(self):
        self.body[:0] = [_p('SourceCode', t) for t in self.code]

        def broken_pages():
            yield from self.pages(_page(self.code))
            raise PdfminerException('unreadable resource')

        self.unchanged(broken_pages())
