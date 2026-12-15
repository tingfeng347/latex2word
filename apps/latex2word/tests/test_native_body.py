"""Native body calibration, using real pdfplumber glyphs and aligned columns."""
from copy import deepcopy
from io import BytesIO
import json
import unittest
from unittest.mock import patch

from lxml import etree
import pdfplumber
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline import native_body, native_faces
from pipeline.native_body import apply, W, M


def _lines(i):
    return (f'Station {i:03} tracks ocean currents over eastern bank {i:03}',
            f'Channel {i:03} gauges winter storms and coastal tides {i:03}',
            f'Buoy {i:03} records monthly values of river discharge {i:03}')


def _p(i, style='Normal'):
    return etree.fromstring(
        f'<w:p xmlns:w="{W[1:-1]}"><w:pPr><w:pStyle w:val="{style}"/><w:jc w:val="both"/></w:pPr>'
        f'<w:r><w:t>{" ".join(_lines(i))}</w:t></w:r></w:p>')


class NativeBodyTests(unittest.TestCase):
    def setUp(self):
        self.document = etree.fromstring(
            f'<w:document xmlns:w="{W[1:-1]}" xmlns:m="{M[1:-1]}"><w:body>'
            '<w:sectPr><w:pgSz w:w="12240"/><w:pgMar w:left="1440" w:right="1440"/>'
            '<w:cols w:num="2" w:space="360"/></w:sectPr></w:body></w:document>')
        self.styles = etree.fromstring(
            f'<w:styles xmlns:w="{W[1:-1]}"><w:docDefaults><w:rPrDefault><w:rPr>'
            '<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="22"/>'
            '</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:lineRule="atLeast" '
            'w:line="260" w:before="10" w:after="90"/></w:pPr></w:pPrDefault></w:docDefaults>'
            '<w:style w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>')
        self.body = self.document.find(W + 'body')
        self.ps = [_p(i) for i in range(8)]
        self.body[:0] = self.ps

    def pages(self, indices=range(8), *, pitch=lambda i: 12, size=lambda i: 10, indent=lambda i: 6,
              gap=3, scale=98, font='Times-Roman', lines=_lines):
        writer = PdfWriter()
        page = writer.add_blank_page(width=612, height=792)
        face = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                                 NameObject('/Subtype'): NameObject('/Type1'),
                                 NameObject('/BaseFont'): NameObject('/' + font)})
        page[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): DictionaryObject({
            NameObject('/F1'): writer._add_object(face)})})
        rows = []
        for i in indices:
            paragraph = lines(i)
            for j, line in enumerate(paragraph):
                x = 72 + (i // 4) * 243 + (indent(i) if j == 0 else 0)
                y = 720 - (i % 4) * (len(paragraph) * pitch(i) + gap) - j * pitch(i)
                rows.append(f'BT /F1 {size(i)} Tf {scale} Tz {x} {y} Td ({line}) Tj ET')
        stream = DecodedStreamObject()
        stream.set_data('\n'.join(rows).encode('ascii'))
        page[NameObject('/Contents')] = writer._add_object(stream)
        buffer = BytesIO()
        writer.write(buffer)
        return self.enterContext(pdfplumber.open(buffer)).pages

    def check_unchanged(self, pages):
        before = etree.tostring(self.document), etree.tostring(self.styles)
        report = apply(self.document, self.styles, pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'skipped', report)
        self.assertEqual(before, (etree.tostring(self.document), etree.tostring(self.styles)))

    def test_two_columns_native_width_rhythm_and_idempotence(self):
        pages = self.pages()
        source = deepcopy(pages[0].chars)
        initial = etree.tostring(self.styles), etree.tostring(self.body[-1])
        report = apply(self.document, self.styles, pages)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'applied', report)
        self.assertEqual(report['changed_paragraphs'], 8)
        self.assertEqual(report['line_twips'], 240)
        self.assertEqual(report['after_twips'], 60)
        self.assertEqual(report['adjacent_paragraphs'], 6)
        self.assertEqual(report['first_line_twips'], 120)
        width, = report['width_profiles']
        self.assertEqual(width['column_pt'], 225)
        self.assertAlmostEqual(width['glyph_ratio'], 0.98, places=3)
        self.assertTrue(94 <= width['width_percent'] < 100)
        self.assertTrue(-2 <= width['tracking_twips'] < 0)
        for i, p in enumerate(self.ps):
            pp, run = p
            self.assertEqual([e.tag for e in pp], [W + k for k in ('pStyle', 'spacing', 'ind', 'jc')])
            self.assertEqual(pp[1].get(W + 'lineRule'), 'exact')
            self.assertEqual(pp[1].get(W + 'line'), '240')
            self.assertEqual(pp[1].get(W + 'after'), '60' if i % 4 != 3 else None)
            self.assertEqual(pp[1].get(W + 'before'), '0' if i % 4 else None)
            self.assertEqual(pp[2].get(W + 'firstLine'), '120')
            self.assertEqual([e.tag for e in run[0]], [W + k for k in ('spacing', 'w', 'sz')])
            self.assertEqual(run[0][-1].get(W + 'val'), '20')
            self.assertEqual(run[1].text, ' '.join(_lines(i)))
        self.assertEqual((etree.tostring(self.styles), etree.tostring(self.body[-1])), initial)
        self.assertEqual(pages[0].chars, source)
        self.assertFalse(pages[0].pdf.stream.closed)
        self.check_unchanged(pages)

    def break_pages(self):
        def lines(i):
            last = ('Along the shore' if i == 6 else 'I' if i == 7 else 'In the valley')
            return (*(f'In the morning station {i:02}{j} tracks rainfall over the lake {j:02}' for j in range(3)),
                    f'{last} station {i:03} measures the wind speed at noon')

        for i, p in enumerate(self.ps):
            p[1][0].text = ' '.join(lines(i))
        return self.pages(lines=lines, indent=lambda i: 0)

    def test_tracking_uses_actual_word_boundaries_within_one_paragraph(self):
        pages = self.break_pages()
        before = [native_body._text(p) for p in self.ps]
        report = apply(self.document, self.styles, pages)
        profile, = report['width_profiles']
        self.assertEqual(profile['tracking_twips'], -2, report)
        adjustments = report['break_adjustments']
        self.assertEqual({item['body_index'] for item in adjustments}, set(range(7)), report)
        self.assertTrue(all(item['breaks'] == 3 for item in adjustments))
        # Check both sides of each break independently of the fitted model.
        metrics = native_body._metrics('Times New Roman', {})
        for i, p in enumerate(self.ps):
            rp = p[1][0]
            tracking = int(native_body._value(rp, W + 'spacing') or 0)
            scale = int(native_body._value(rp, W + 'w') or 100)
            self.assertEqual(scale, profile['width_percent'])
            if i == 7:  # Even untracked, the last line's initial I would fit.
                self.assertEqual(tracking, -2)
                continue
            line = before[i].split(' 00 ')[0] + ' 00'
            for text, fits in ((line, True), (line + ' In', False)):
                width = sum(metrics[c] * 10 for c in text) * scale / 100 + len(text) * tracking / 20
                self.assertEqual(width < 225, fits)
        self.assertEqual(before, [native_body._text(p) for p in self.ps])
        self.assertIsNone(self.body.find('.//' + W + 'br'))
        self.check_unchanged(pages)

    def test_faces_can_reproduce_local_tracking_but_not_an_explicit_edit(self):
        pages = self.break_pages()
        report = apply(self.document, self.styles, pages)
        self.ps[0][1][0].find(W + 'spacing').set(W + 'val', '3')
        paragraphs = native_faces._paragraphs(self.body)
        targets = {i: native_faces._target(p, 22) for i, p in paragraphs.items()}
        evidence = {i: (report['reference_font'],) for i in targets}
        matches = native_body._match(pages, paragraphs)
        confirmed = native_faces._body_adjustments(matches, paragraphs, targets, 'Times New Roman', evidence)
        # The last paragraph retained the column profile and cannot validate it alone.
        self.assertEqual(confirmed, set(range(1, 7)))

    def test_inherited_indent_and_non_default_kerning_disable_local_fit(self):
        pages = self.break_pages()
        for target, tag in (('pPr', 'ind'), ('rPr', 'kern')):
            styles = deepcopy(self.styles)
            etree.SubElement(styles.find('.//' + W + target), W + tag, {W + 'val': '10'})
            result = apply(deepcopy(self.document), styles, pages)
            self.assertFalse(result.get('break_adjustments'))

    def test_no_local_fit_with_unreliable_breaks_or_inherited_metrics(self):
        pages = self.break_pages()
        self.ps[0][1][0].text = self.ps[0][1][0].text.replace(' 00 In', ' 00In')
        self.ps[1][1][0].text = self.ps[1][1][0].text.replace('lake', 'lake,', 1)
        self.ps[2][0].insert(1, etree.Element(W + 'ind', {W + 'firstLine': '320'}))
        p = self.ps[3]
        start, separator, end = p[1][0].text.partition(' 02 ')
        p[1][0].text = start + separator
        special = etree.SubElement(p, W + 'r')
        etree.SubElement(etree.SubElement(special, W + 'rPr'), W + 'rFonts', {W + 'ascii': 'Consolas'})
        etree.SubElement(special, W + 't').text = end
        frozen = etree.tostring(special)
        # A visually aligned row in another column is not a continuation.
        for g in pages[0].chars:
            if g['matrix'][5] == 684 and g['x0'] > 300:
                g['x0'] += 42
                g['x1'] += 42
        for g in pages[0].chars:
            if g['matrix'][5] == 633 and g['x0'] > 300:
                g['fontname'] = 'OtherFace'
        copy = deepcopy(self.document)
        report = apply(self.document, self.styles, pages)
        self.assertEqual([a['body_index'] for a in report['break_adjustments']], [6], report)
        self.assertEqual(etree.tostring(special), frozen)
        metrics = native_body._metrics('Times New Roman', {})

        def assumed(family, record):
            record['assumed_substitution'] = True
            return metrics

        with patch.object(native_body, '_metrics', side_effect=assumed):
            self.assertFalse(apply(copy, self.styles, pages).get('break_adjustments'))

    def test_run_in_separator_uses_the_matching_prose_pitch(self):
        style = etree.fromstring(
            f'<w:style xmlns:w="{W[1:-1]}" w:styleId="Heading4"><w:basedOn w:val="Normal"/>'
            '<w:rPr><w:sz w:val="20"/></w:rPr></w:style>')
        self.styles.append(style)
        heads = []
        for i, case in enumerate(('plain', 'custom', 'disabled', 'large', 'object', 'field', 'break'), 1):
            h = etree.fromstring(
                f'<w:p xmlns:w="{W[1:-1]}"><w:pPr><w:pStyle w:val="Heading4"/><w:spacing w:after="0"/>'
                '<w:rPr><w:vanish/><w:specVanish/></w:rPr></w:pPr><w:r><w:t>Study</w:t></w:r></w:p>')
            if case == 'plain':
                h.insert(1, etree.Element(W + 'bookmarkStart', {W + 'id': '1', W + 'name': 'test'}))
                etree.SubElement(h, W + 'bookmarkEnd', {W + 'id': '1'})
            if case == 'custom':
                h[0][1].set(W + 'line', '305')
            if case == 'disabled':
                h[0][2][1].set(W + 'val', 'false')
            if case == 'large':
                etree.SubElement(etree.SubElement(h[1], W + 'rPr'), W + 'sz', {W + 'val': '36'})
            if case == 'object':
                etree.SubElement(h[1], W + 'drawing')
            if case == 'field':
                etree.SubElement(h[1], W + 'instrText').text = 'REF eq'
            if case == 'break':
                etree.SubElement(h[1], W + 'br')
            self.ps[i].addprevious(h)
            heads.append(h)
        frozen = [etree.tostring(h) for h in heads[1:]]
        pages = self.pages()
        report = apply(self.document, self.styles, pages)
        self.assertEqual(report.get('run_in_indices'), [1])
        self.assertEqual(heads[0][0][1].get(W + 'lineRule'), 'exact')
        self.assertEqual(heads[0][0][1].get(W + 'line'), '240')
        self.assertEqual(frozen, [etree.tostring(h) for h in heads[1:]])
        self.check_unchanged(pages)

    def add_inline(self, index):
        p = self.ps[index]
        math = etree.SubElement(p, M + 'oMath')
        etree.SubElement(etree.SubElement(math, M + 'r'), M + 't').text = 'δ'
        self.styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr/{W}sz').set(W + 'val', '20')
        return math

    def test_inline_equations_borrow_width_only_from_measured_plain_text(self):
        math = self.add_inline(6)
        p = self.ps[6]
        original = etree.tostring(math)
        explicit = etree.SubElement(p, W + 'r')
        etree.SubElement(etree.SubElement(explicit, W + 'rPr'), W + 'i')
        etree.SubElement(explicit, W + 't').text = 'variable'
        frozen = etree.tostring(explicit)
        pages = self.pages()
        report = apply(self.document, self.styles, pages)
        self.assertEqual(report['inline_math_indices'], [6])
        self.assertEqual(report['paired_paragraphs'], 7)
        self.assertEqual(report['width_profiles'][0]['width_paragraphs'], 7)
        self.assertEqual(etree.tostring(math), original)
        self.assertEqual(etree.tostring(explicit), frozen)
        self.assertEqual(p[0].find(W + 'spacing').get(W + 'lineRule'), 'atLeast')
        self.assertIsNone(p[0].find(W + 'ind'))
        self.assertEqual(p[1].find(f'{W}rPr/{W}w').get(W + 'val'),
                         self.ps[2][1].find(f'{W}rPr/{W}w').get(W + 'val'))
        self.check_unchanged(pages)

    def test_inline_leading_scales_with_verified_face_including_run_in_heading(self):
        self.styles.append(etree.fromstring(
            f'<w:style xmlns:w="{W[1:-1]}" w:styleId="Heading4"><w:basedOn w:val="Normal"/>'
            '<w:rPr><w:sz w:val="20"/></w:rPr></w:style>'))
        heading = etree.fromstring(
            f'<w:p xmlns:w="{W[1:-1]}"><w:pPr><w:pStyle w:val="Heading4"/><w:spacing w:after="0"/>'
            '<w:rPr><w:vanish/><w:specVanish/></w:rPr></w:pPr><w:r><w:t>Study</w:t></w:r></w:p>')
        self.body.insert(0, _p(60, 'Heading1'))
        self.ps[6].addprevious(heading)
        math = self.add_inline(6)
        original = etree.tostring(math)
        fonts = dict(default_family='Times New Roman', size_pt=10, reference_pitch_pt=12,
                     candidates=[dict(family='Times New Roman', line_pt=12.6, max_line_pt=12.6)])
        pages = self.pages()
        report = apply(self.document, self.styles, pages, fonts=fonts)
        self.assertEqual(report['inline_auto_indices'], [8])
        self.assertEqual(report['inline_run_in_indices'], [7])
        for p in (heading, self.ps[6]):
            spacing = p[0].find(W + 'spacing')
            self.assertEqual(spacing.get(W + 'lineRule'), 'auto')
            self.assertEqual(spacing.get(W + 'line'), '229')
        self.assertEqual(etree.tostring(math), original)
        self.assertEqual(self.ps[1][0].find(W + 'spacing').get(W + 'lineRule'), 'exact')
        self.check_unchanged(pages)

    def test_inline_auto_leading_requires_consistent_metrics_and_a_small_change(self):
        report = dict(default_font='Example', half_points=20, pitch_pt=10.91)
        regular = dict(family='Example', line_pt=11.499, max_line_pt=11.499)
        fonts = dict(default_family='Example', size_pt=10, reference_pitch_pt=10.91, candidates=[regular])
        self.assertEqual(native_body._inline_auto(fonts, report), 228)
        for changes in (dict(default_family='Other'), dict(size_pt=11), dict(reference_pitch_pt=10),
                        dict(candidates=[]), dict(candidates=[regular, regular]),
                        dict(candidates=[dict(regular, max_line_pt=13)]),
                        dict(candidates=[dict(regular, line_pt=10, max_line_pt=10)]),
                        dict(candidates=[dict(regular, line_pt=17, max_line_pt=17)])):
            with self.subTest(changes=changes):
                self.assertIsNone(native_body._inline_auto(fonts | changes, report))

    def test_omitted_equation_text_cannot_disqualify_plain_prose(self):
        self.add_inline(7)
        self.ps[7][1][0].text = self.ps[0][1][0].text
        frozen = etree.tostring(self.ps[7])
        report = apply(self.document, self.styles, self.pages(range(7)))
        self.assertEqual(report['paired_paragraphs'], 7)
        self.assertEqual(frozen, etree.tostring(self.ps[7]))

    def test_inline_math_cannot_establish_its_own_profile(self):
        for i in range(5):
            self.add_inline(i)
        frozen = [etree.tostring(p) for p in self.ps[:5]]
        self.assertEqual(apply(self.document, self.styles, self.pages())['status'], 'applied')
        self.assertEqual(frozen, [etree.tostring(p) for p in self.ps[:5]])

    def test_inline_math_requires_independent_font_pitch_and_field_evidence(self):
        for case in ('custom_spacing', 'heading_size', 'display', 'unmatched', 'pitch', 'field', 'column'):
            with self.subTest(case=case):
                self.ps = [_p(i) for i in range(8)]
                self.body[:-1] = self.ps
                math = self.add_inline(6)
                p = self.ps[6]
                if case == 'custom_spacing':
                    etree.SubElement(p[0], W + 'spacing', {W + 'line': '300'})
                if case == 'heading_size':
                    self.styles.find(f'{W}docDefaults/{W}rPrDefault/{W}rPr/{W}sz').set(W + 'val', '28')
                if case == 'display':
                    p.remove(math)
                    etree.SubElement(p, M + 'oMathPara').append(math)
                if case == 'field':
                    for n, field in [(5, 'begin'), (7, 'end')]:
                        etree.SubElement(etree.SubElement(self.ps[n], W + 'r'), W + 'fldChar',
                                         {W + 'fldCharType': field})
                if case == 'column':
                    sect = deepcopy(self.body[-1])
                    sect.find(W + 'cols').set(W + 'num', '1')
                    self.body[6:6] = [deepcopy(self.body[-1])]
                    self.body[-1] = sect
                frozen = etree.tostring(p)
                pages = self.pages(indices=range(6) if case == 'unmatched' else range(8),
                                   pitch=lambda i: 14 if case == 'pitch' and i == 6 else 12)
                apply(self.document, self.styles, pages)
                self.assertEqual(etree.tostring(p), frozen)

    def test_excludes_other_stories_front_matter_and_non_prose(self):
        # Even words which exactly match a PDF paragraph must not make these
        # structures eligible. A separate set of paragraphs still calibrates.
        self.body.insert(1, _p(60, 'Heading1'))
        excluded = [self.ps[0], self.body[1]]
        for name in ('tbl', 'sdt'):
            wrapper = etree.Element(W + name)
            wrapper.append(_p(1))
            self.body.insert(2, wrapper)
            excluded.append(wrapper)
        for name in ('Heading2', 'Title', 'Subtitle', 'Caption', 'SourceCode', 'PlainVerbatim', 'Quote'):
            excluded.append(_p(2, name))
        for tag in ('numPr', 'tabs', 'sectPr', 'outlineLvl', 'keepNext', 'framePr'):
            p = _p(3)
            etree.SubElement(p[0], W + tag)
            excluded.append(p)
        for tag in (M + 'oMath', M + 'oMathPara', W + 'drawing', W + 'br', W + 'tab', W + 'pict'):
            p = _p(4)
            etree.SubElement(p[1], tag)
            excluded.append(p)
        p = _p(5)
        p[0].find(W + 'jc').set(W + 'val', 'center')
        excluded.append(p)
        p = _p(5)
        p[0].remove(p[0][0])
        excluded.append(p)
        p = _p(6)
        etree.SubElement(p[0], W + 'ind', {W + 'left': '360'})
        excluded.append(p)
        p = _p(7)
        etree.SubElement(p[1], W + 'instrText').text = ' SEQ Figure '
        excluded.append(p)
        self.body[2:2] = excluded[4:]
        frozen = [etree.tostring(p) for p in excluded]
        report = apply(self.document, self.styles, self.pages())
        self.assertEqual(report['changed_paragraphs'], 7, report)
        self.assertEqual(frozen, [etree.tostring(p) for p in excluded])

    def test_existing_spacing_custom_indents_and_inline_properties_win(self):
        p = self.ps[1]
        pp = p[0]
        pp.insert(1, etree.fromstring(f'<w:spacing xmlns:w="{W[1:-1]}" w:line="277" w:lineRule="auto" '
                                     'w:beforeLines="50" w:afterAutospacing="1"/>'))
        pp.insert(2, etree.Element(W + 'ind', {W + 'firstLine': '360'}))
        frozen = etree.tostring(pp)
        for fragment in ('<w:b/>', '<w:sz w:val="16"/>', '<w:rStyle w:val="Hyperlink"/>',
                         '<w:rFonts w:ascii="Consolas"/>', '<w:w w:val="92"/>', '<w:spacing w:val="4"/>'):
            p.append(etree.fromstring(f'<w:r xmlns:w="{W[1:-1]}"><w:rPr>{fragment}</w:rPr><w:t>z</w:t></w:r>'))
        for fragment in ('<w:fldChar w:fldCharType="begin"/>', '<w:instrText> REF data </w:instrText>',
                         '<w:fldChar w:fldCharType="separate"/>', '<w:t>9</w:t>', '<w:fldChar w:fldCharType="end"/>'):
            p.append(etree.fromstring(f'<w:r xmlns:w="{W[1:-1]}">{fragment}</w:r>'))
        special = [etree.tostring(run) for run in p[2:]]
        self.assertEqual(apply(self.document, self.styles, self.pages())['changed_paragraphs'], 8)
        self.assertEqual(frozen, etree.tostring(pp))
        self.assertEqual(special, [etree.tostring(run) for run in p[2:]])
        self.assertEqual(p[1][0].find(W + 'sz').get(W + 'val'), '20')

    def test_sparse_repeated_incompatible_or_damaged_reference_is_ignored(self):
        for pages in ([], self.pages(range(2)), self.pages(list(range(8)) * 2),
                      self.pages(size=lambda i: 9 if i < 4 else 10),
                      self.pages(pitch=lambda i: 14 if i < 4 else 12),
                      self.pages(font='Courier'), self.pages(pitch=lambda i: 21), [object()]):
            self.check_unchanged(pages)
        self.body[:-1] = [_p(0) for _ in self.ps]
        self.check_unchanged(self.pages())

    def test_explicit_normal_or_unknown_author_boundary_is_ignored(self):
        title = _p(70, 'Title')
        self.body.insert(0, title)
        self.check_unchanged(self.pages())
        self.body.remove(title)
        etree.SubElement(self.styles[-1], W + 'rPr').append(etree.Element(W + 'sz', {W + 'val': '24'}))
        self.check_unchanged(self.pages())

    def test_absent_font_metrics_and_large_inline_size_do_not_force_width_or_clipping(self):
        self.styles.find('.//' + W + 'rFonts').set(W + 'ascii', 'Custom Face')
        p = self.ps[0]
        p.append(etree.fromstring(f'<w:r xmlns:w="{W[1:-1]}"><w:rPr><w:sz w:val="40"/></w:rPr>'
                                  '<w:t>large</w:t></w:r>'))
        frozen = etree.tostring(p)
        report = apply(self.document, self.styles, self.pages())
        self.assertEqual(report['changed_paragraphs'], 7, report)
        self.assertEqual(etree.tostring(p), frozen)
        self.assertIsNone(self.document.find('.//' + W + 'w'))
        self.assertIsNone(self.document.find(f'.//{W}rPr/{W}spacing'))

    def test_width_evidence_does_not_cross_section_boundary(self):
        boundary = etree.Element(W + 'p')
        etree.SubElement(boundary, W + 'pPr').append(deepcopy(self.body[-1]))
        self.body.insert(4, boundary)
        self.body[-1].remove(self.body[-1].find(W + 'cols'))
        report = apply(self.document, self.styles, self.pages())
        self.assertEqual(report['changed_paragraphs'], 8, report)
        self.assertIsNotNone(self.ps[0].find(f'{W}r/{W}rPr/{W}w'))
        self.assertIsNone(self.ps[-1].find(f'{W}r/{W}rPr/{W}w'))

    def test_one_outlier_is_not_reformatted_and_large_gap_is_not_transferred(self):
        frozen = etree.tostring(self.ps[-1])
        report = apply(self.document, self.styles, self.pages(pitch=lambda i: 14 if i == 7 else 12, gap=22))
        self.assertEqual(report['changed_paragraphs'], 7, report)
        self.assertEqual(frozen, etree.tostring(self.ps[-1]))
        self.assertNotIn('after_twips', report)
        self.assertEqual(report['gap_updates'], 0)

    def test_adjusts_repeated_indent_but_not_zero_or_isolated_override(self):
        for p, value in zip(self.ps, ['200'] * 6 + ['0', '375']):
            p[0].insert(1, etree.Element(W + 'ind', {W + 'firstLine': value}))
        result = apply(self.document, self.styles, self.pages(indent=lambda i: 0 if i < 3 else 6))
        self.assertEqual(result['indent_updates'], 6)
        self.assertEqual([p[0].find(W + 'ind').get(W + 'firstLine') for p in self.ps],
                         ['0'] * 3 + ['120'] * 3 + ['0', '375'])

    def test_width_requires_several_distinct_paragraphs_and_matching_geometry(self):
        for pages in (self.pages(range(3)), self.pages(scale=60)):
            document = deepcopy(self.document)
            result = apply(document, self.styles, pages)
            self.assertEqual(result['status'], 'applied', result)
            self.assertIsNone(document.find(f'.//{W}rPr/{W}spacing'))
            self.assertIsNone(document.find(f'.//{W}rPr/{W}w'))

    def test_no_size_or_width_override_for_matching_size_and_explicit_default_tracking(self):
        rp = self.styles.find(f'.//{W}rPr')
        rp.find(W + 'sz').set(W + 'val', '20')
        rp.insert(1, etree.Element(W + 'spacing', {W + 'val': '2'}))
        result = apply(self.document, self.styles, self.pages())
        self.assertEqual(result['line_updates'], 8)
        self.assertEqual(result['changed_runs'], 0)
        self.assertIsNone(self.document.find('.//' + W + 'rPr'))
        self.check_unchanged(self.pages())

    def test_partial_pdf_match_does_not_change_unmatched_source(self):
        frozen = [etree.tostring(p) for p in self.ps[4:]]
        result = apply(self.document, self.styles, self.pages(range(4)))
        self.assertEqual(result['changed_paragraphs'], 4)
        self.assertEqual(frozen, [etree.tostring(p) for p in self.ps[4:]])

    def test_cross_page_lines_cannot_establish_a_pitch(self):
        pages = self.pages()
        # Partition the three lines onto separate pages, retaining coordinates
        # which would otherwise imply a persuasive but spurious baseline gap.
        from types import SimpleNamespace
        split = [SimpleNamespace(chars=[g for g in pages[0].chars
                                       if (720 - g['matrix'][5]) % 39 == y]) for y in (0, 12, 24)]
        self.check_unchanged(split)
