"""Reference-driven column edges must keep the native story reflowable."""
from copy import deepcopy
import json
from types import SimpleNamespace
import unittest

from lxml import etree

from pipeline import native_columns as columns, native_layout

W = columns.W


def _line(page, text, x, y, width):
    unit = width / len(text)
    for i, char in enumerate(text):
        page.chars.append(dict(text=char, x0=x + i * unit, x1=x + (i + 1) * unit,
                               size=10, fontname='Roman', matrix=(1, 0, 0, 1, x + i * unit, y)))


class NativeColumnsTests(unittest.TestCase):
    def setUp(self):
        self.document = etree.fromstring(f'<w:document xmlns:w="{W[1:-1]}"><w:body/></w:document>')
        self.story = self.document[0]
        self.styles = etree.fromstring(f'''<w:styles xmlns:w="{W[1:-1]}">
            <w:style w:styleId="Normal"/>
            <w:style w:styleId="Bibliography"><w:basedOn w:val="Normal"/>
            <w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr></w:style></w:styles>''')
        self.pages = []

    def section(self, *, gap=20, bibliography=False, final=True, counts=(5, 5), ragged=()):
        page = SimpleNamespace(chars=[], width=600, height=780)
        self.pages.append(page)
        parent = self.story
        if bibliography:
            block = etree.SubElement(parent, W + 'sdt')
            etree.SubElement(etree.SubElement(block, W + 'sdtPr'), W + 'tag', {W + 'val': 'tex2word:bibliography'})
            parent = etree.SubElement(block, W + 'sdtContent')
        paragraphs = []
        width = (480 - (gap or 0)) / 2
        for side, count in enumerate(counts):
            for row in range(count):
                index = len(paragraphs)
                code = f'{len(self.pages)}{side}{row:02}'
                first = f'Site {code} records tides at station {code}'
                last = f'Team {code} reports storms in zone {code}'
                p = etree.SubElement(parent, W + 'p')
                pp = etree.SubElement(p, W + 'pPr')
                style = 'Bibliography' if bibliography else 'Normal'
                etree.SubElement(pp, W + 'pStyle', {W + 'val': style})
                etree.SubElement(pp, W + 'spacing', {W + 'after': '0'})
                etree.SubElement(pp, W + 'rPr')
                etree.SubElement(p, W + 'bookmarkStart', {W + 'id': code, W + 'name': 'tag' + code})
                etree.SubElement(etree.SubElement(p, W + 'r'), W + 't').text = first + ' ' + last
                etree.SubElement(p, W + 'bookmarkEnd', {W + 'id': code})
                paragraphs.append(p)
                x, y = 60 + side * (width + (gap or 0)), 710 - row * 32
                _line(page, first, x, y, width - 14 if index in ragged else width + .7)
                _line(page, last, x + (18 if bibliography else 0), y - 12, width - 70)
        carrier = self.story if final else etree.SubElement(etree.SubElement(self.story, W + 'p'), W + 'pPr')
        section = etree.SubElement(carrier, W + 'sectPr')
        etree.SubElement(etree.SubElement(section, W + 'footnotePr'), W + 'pos', {W + 'val': 'beneathText'})
        etree.SubElement(section, W + 'type', {W + 'val': 'continuous'})
        etree.SubElement(section, W + 'pgSz', {W + 'w': '12000', W + 'h': '15600'})
        etree.SubElement(section, W + 'pgMar', {W + 'left': '1200', W + 'right': '1200'})
        if gap is not None:
            etree.SubElement(section, W + 'cols', {W + 'num': '2', W + 'space': str(gap * 20)})
        return paragraphs

    def run_pass(self, expected):
        # Undo just the expected attribute-bearing nodes: every other byte must survive.
        original = etree.tostring(self.document)
        styles = etree.tostring(self.styles)
        before = native_layout._invariants(self.document)
        report = columns.apply(self.document, self.styles, self.pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'applied' if expected else 'skipped', report)
        self.assertEqual(report['changed_paragraphs'], len(expected), report)
        native_layout._check(before, self.document, 'columns', report)
        self.assertEqual(etree.tostring(self.styles), styles)
        restored = deepcopy(self.document)
        for p in expected:
            self.assertEqual([e.tag for e in p[0]], [W + t for t in ('pStyle', 'spacing', 'jc', 'rPr')])
            self.assertEqual(p[0][2].get(W + 'val'), 'both')
            bookmark = p[1].get(W + 'id')
            pp = restored.find(f'.//{W}bookmarkStart[@{W}id="{bookmark}"]/../{W}pPr')
            pp.remove(pp.find(W + 'jc'))
        self.assertEqual(etree.tostring(restored), original)
        return report

    def test_mixed_sections_notes_and_repeat(self):
        self.section(gap=None, final=False)
        prose = self.section(final=False)
        self.section(gap=None, final=False)
        refs = self.section(gap=32, bibliography=True)
        etree.SubElement(prose[1][2], W + 'footnoteReference', {W + 'id': '1'})
        etree.SubElement(refs[7][2], W + 'endnoteReference', {W + 'id': '2'})
        result = self.run_pass([p for p in prose + refs if p not in (prose[1], refs[7])])
        self.assertEqual({(g['section'], g['column_pt']) for g in result['groups']}, {(2, 230), (4, 224)})
        self.run_pass([])

    def test_no_cross_section_consensus_even_for_identical_geometry(self):
        self.section(counts=(5, 1), final=False)
        self.section(counts=(1, 5))
        self.run_pass([])

    def test_keep_ragged_entries_and_require_consensus_per_side(self):
        mixed = self.section(bibliography=True, final=False, ragged=(0, 7))
        self.section(bibliography=True, ragged=(5, 6))
        self.run_pass([p for i, p in enumerate(mixed) if i not in (0, 7)])

    def test_explicit_alignment_fields_and_unbreakable_text_stay_untouched(self):
        ps = self.section()
        ps[0][0].insert(2, etree.Element(W + 'jc', {W + 'val': 'left'}))
        etree.SubElement(ps[1][2], W + 'br')
        etree.SubElement(ps[5][2], W + 'fldChar', {W + 'fldCharType': 'begin'})
        etree.SubElement(ps[5][2], W + 'fldChar', {W + 'fldCharType': 'end'})
        ps[6][2][0].text += ' https://example.org'
        self.run_pass([*ps[2:5], *ps[7:]])

    def test_complex_field_spanning_plain_paragraphs_excludes_all_of_its_results(self):
        ps = self.section()
        for p, kind in ((ps[0], 'begin'), (ps[0], 'separate'), (ps[-1], 'end')):
            etree.SubElement(p[2], W + 'fldChar', {W + 'fldCharType': kind})
        self.run_pass([])
        ps[0][2].remove(ps[0][2][1])  # Orphan separator and end.
        self.run_pass([])

    def test_unterminated_field_disables_changes(self):
        ps = self.section()
        etree.SubElement(ps[-1][2], W + 'fldChar', {W + 'fldCharType': 'begin'})
        self.run_pass([])

    def test_right_indent_and_custom_style_geometry(self):
        ps = self.section()
        for i, (side, amount) in enumerate([('right', '20'), ('left', '1500'), ('hanging', '-1')]):
            ps[i][0].insert(2, etree.Element(W + 'ind', {W + side: amount}))
        self.run_pass([])  # Only two left-column paragraphs remain eligible.

    def test_style_alignment_and_locked_control(self):
        self.section(bibliography=True)
        etree.SubElement(self.styles[-1].find(W + 'pPr'), W + 'jc', {W + 'val': 'left'})
        self.run_pass([])
        self.styles[-1].remove(self.styles[-1].find(W + 'pPr'))
        etree.SubElement(self.story[0][0], W + 'lock', {W + 'val': 'sdtContentLocked'})
        self.run_pass([])

    def test_reject_ambiguous_or_unsupported_sections(self):
        ps = self.section()
        section = self.story[-1]
        cols = section.find(W + 'cols')
        for name, value in [('num', '3'), ('num', '1'), ('equalWidth', '0'), ('space', 'invalid')]:
            with self.subTest(name=name, value=value):
                original = dict(cols.attrib)
                cols.set(W + name, value)
                self.run_pass([])
                cols.attrib.clear()
                cols.attrib.update(original)
        etree.SubElement(cols, W + 'col')
        self.run_pass([])
        cols.remove(cols[0])
        etree.SubElement(ps[0][2], W + 'sectPr')
        self.run_pass([])

    def test_reject_duplicate_reference_and_incompatible_page(self):
        self.section()
        self.pages.append(deepcopy(self.pages[0]))
        self.run_pass([])
        self.pages.pop()
        self.pages[0].width += 40
        self.run_pass([])

    def test_no_bridge_across_columns(self):
        self.section()
        for char in self.pages[0].chars:
            if char['matrix'][5] % 32 == (710 - 12) % 32:
                char['x0'] += 250 if char['x0'] < 300 else -250
                char['x1'] = char['x0'] + 4
        self.run_pass([])

    def test_missing_lines_and_oversized_baseline_gap(self):
        self.section()
        for char in self.pages[0].chars:
            matrix = char['matrix']
            if matrix[5] % 32 == (710 - 12) % 32:
                char['matrix'] = (*matrix[:5], matrix[5] - 12)
        self.run_pass([])

    def test_unavailable_reference_leaks_no_edits(self):
        self.section()
        self.pages.append(SimpleNamespace())
        self.assertEqual(self.run_pass([])['reason'], 'unavailable reference')

    def test_opening_columns_require_a_compatible_continuous_transition(self):
        ps = self.section(final=False)
        page = self.pages[0]
        second = self.story[-1][0][0]
        first = deepcopy(self.story[-1])
        first[0][0].remove(first[0][0].find(W + 'cols'))
        self.story.insert(0, first)
        self.story.append(deepcopy(first[0][0]))  # A later section is not the owner.
        self.assertEqual(columns.opening_columns(ps[0], page).starts, (60, 310))
        self.assertIsNone(columns.opening_columns(ps[1], page))
        for part, key, val in [('type', 'val', 'nextPage'), ('pgMar', 'left', '1800'),
                               ('pgSz', 'h', '15200'), ('cols', 'equalWidth', '0')]:
            prop = second.find(W + part)
            saved = dict(prop.attrib)
            prop.set(W + key, val)
            self.assertIsNone(columns.opening_columns(ps[0], page))
            prop.attrib.clear()
            prop.attrib.update(saved)
        page.rotation = 90
        self.assertIsNone(columns.opening_columns(ps[0], page))
