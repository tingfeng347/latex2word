"""Exercise local face recovery with real outlines and an isolated registry."""
from copy import deepcopy
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from lxml import etree

from pipeline import native_body, native_faces, native_fonts

W = native_faces.W
FAMILY = 'Example Serif'
PS = 'ExampleSerif-Roman'


def lines(i):
    return (f'Sector {i:02} reports waves along the western coast {i:02}',
            f'Season {i:02} brings heavy rain to several towns {i:02}',
            f'Harbor {i:02} will close for twelve days in June {i:02}')


def advance(c):
    return 300 if c == ' ' else 410 + ord(c) % 10 * 18


def page(indices=(0,), source=PS, *, pitch=11.5):
    chars = []
    for i in indices:
        for j, line in enumerate(lines(i)):
            x = 60
            y = 720 - (3 * i + j) * pitch
            for c in line:
                width = advance(c) / 100
                chars.append(dict(text=c, fontname='ABCDEF+' + source, size=10, x0=x, x1=x + width,
                                  adv=99, matrix=(1, 0, 0, 1, x, y), upright=True))
                x += width
    return SimpleNamespace(chars=chars)


class NativeFacesTests(unittest.TestCase):
    def setUp(self):
        self.folder = Path(self.enterContext(TemporaryDirectory()))
        self.registry = []
        self.lookup = self.enterContext(patch.object(native_fonts, '_installed', return_value=self.registry))
        self.doc = etree.fromstring(f'''<w:document xmlns:w="{W[1:-1]}"><w:body>
            <w:sectPr><w:pgSz w:w="7400"/><w:pgMar w:left="1440" w:right="1440"/></w:sectPr>
            </w:body></w:document>''')
        self.styles = etree.fromstring(f'''<w:styles xmlns:w="{W[1:-1]}">
            <w:docDefaults><w:rPrDefault><w:rPr>
            <w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="CJK"/><w:sz w:val="20"/>
            </w:rPr></w:rPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:default="1" w:styleId="Normal"/></w:styles>''')
        self.story = self.doc[0]
        self.p = self.paragraph(0)

    def paragraph(self, i):
        p = etree.fromstring(f'''<w:p xmlns:w="{W[1:-1]}">
            <w:pPr><w:pStyle w:val="Normal"/><w:spacing w:line="230" w:lineRule="exact"/>
            <w:jc w:val="both"/></w:pPr><w:r><w:t>{' '.join(lines(i))}</w:t></w:r></w:p>''')
        self.story.insert(len(self.story) - 1, p)
        return p

    def register(self, family=FAMILY, ps=PS, *, missing=None, empty=None, tall=None, widths=None,
                 extra='', bold=False):
        chars = sorted((native_fonts._ASCII | set(extra)) - {missing})
        cmap = {ord(c): f'c{ord(c)}' for c in chars}
        glyphs, metrics = {}, {}
        for c in [None, *chars]:
            name = cmap[ord(c)] if c else '.notdef'
            pen = TTGlyphPen(None)
            if c and c not in (' ', empty):
                pen.moveTo((0, -205))
                pen.lineTo((110, 1100 if c == tall else 700))
                pen.lineTo((220, -205))
                pen.closePath()
            glyphs[name] = pen.glyph()
            metrics[name] = ((widths or {}).get(c, advance(c)) if c else 500, 0)
        builder = FontBuilder(1000, isTTF=True)
        builder.setupGlyphOrder(list(glyphs))
        builder.setupCharacterMap(cmap)
        builder.setupGlyf(glyphs)
        builder.setupHorizontalMetrics(metrics)
        builder.setupHorizontalHeader(ascent=950, descent=-250, lineGap=200)
        builder.setupNameTable(dict(familyName=family, styleName='Bold' if bold else 'Regular', psName=ps))
        builder.font['head'].macStyle = int(bold)
        builder.setupOS2(usWeightClass=700 if bold else 400, fsSelection=32 * bold,
                         usWinAscent=950, usWinDescent=250)
        builder.setupPost()
        file = self.folder / f'face{len(self.registry)}.ttf'
        builder.save(file)
        self.registry.append((family, ps, str(file)))

    def apply(self, pages=None, *, changed=0, **kwargs):
        before = etree.tostring(self.doc), etree.tostring(self.styles)
        report = native_faces.apply(self.doc, self.styles, [page()] if pages is None else pages, **kwargs)
        json.dumps(report, allow_nan=False)
        self.assertEqual(report['status'], 'applied' if changed else 'skipped', report)
        self.assertEqual(report['changed_paragraphs'], changed)
        self.assertEqual(report['layout_verified'], False)
        self.assertEqual(before[1], etree.tostring(self.styles))
        if not changed:
            self.assertEqual(before[0], etree.tostring(self.doc))
        return report

    def test_exact_postscript_uses_actual_ink_and_preserves_structure(self):
        self.register(tall='Z')  # unused ink and 14 pt hhea must not veto this paragraph
        self.p[1].insert(0, etree.fromstring(f'<w:rPr xmlns:w="{W[1:-1]}"><w:sz w:val="20"/></w:rPr>'))
        expected = deepcopy(self.doc)
        expected[0][0][1][0].insert(0, etree.Element(W + 'rFonts', {W + k: FAMILY for k in ('ascii', 'hAnsi')}))
        pdf = page()
        original = deepcopy(pdf.chars)
        record, = self.apply([pdf], changed=1)['paragraphs']
        self.assertEqual(record['relation'], 'exact_postscript')
        self.assertEqual(record['font_line_pt'], 14)
        self.assertEqual(record['clearance_pt'], 2.45)
        self.assertEqual(record['width_error'], 0)
        self.assertEqual(etree.tostring(self.doc), etree.tostring(expected))
        self.assertEqual(original, pdf.chars)
        self.apply([pdf])

    def test_verified_design_is_distinct_from_exact_postscript(self):
        self.register('CMU Serif', 'CMUSerif-Roman')
        for source in ('CMR9', 'CMR12', 'CMBX10', 'CMMI10', 'LMRoman10-Regular', 'Letters+CMR10'):
            self.apply([page(source=source)])
        record, = self.apply([page(source='CMR10')], changed=1)['paragraphs']
        self.assertEqual((record['source_font'], record['relation'], record['family'], record['postscript']),
                         ('CMR10', 'same_design', 'CMU Serif', 'CMUSerif-Roman'))

    def test_equal_metrics_or_family_name_alone_cannot_establish_source(self):
        self.register('CMU Serif', 'UnrelatedPS')
        self.register('Times New Roman', 'TimesNewRomanPSMT')
        for source in ('CMR10', 'LinLibertineT', 'TeXGyreTermesX-Regular', 'Times-Roman'):
            self.apply([page(source=source)])

    def test_ambiguous_or_stale_registration(self):
        self.register()
        self.register(ps='SecondRoman')
        self.apply()
        self.registry.pop()
        self.registry[0] = (FAMILY, 'StaleName', self.registry[0][2])
        self.apply([page(source='StaleName')])
        self.registry[0] = (FAMILY, PS, str(self.folder / 'missing.ttf'))
        self.assertIn('unreadable_font', self.apply()['paragraphs'][0]['reason'])

    def test_check_the_entire_target_not_only_the_sampled_letters(self):
        self.p[1][0].text += '!'
        for option, reason in [('missing', 'missing_or_blank_glyph'), ('empty', 'missing_or_blank_glyph'),
                               ('tall', 'ink_height_risk')]:
            with self.subTest(option=option):
                self.registry.clear()
                self.register(**{option: '!'})
                self.assertEqual(self.apply()['paragraphs'][0]['reason'], reason)

    def test_width_error_bias_outlier_and_spaces(self):
        for widths in ({' ': 900}, {'J': 800}, {'e': advance('e') + 18, 'a': advance('a') - 19},
                       {c: advance(c) + 9 for c in native_fonts._ASCII}):
            with self.subTest(widths=widths):
                self.registry.clear()
                self.register(widths=widths)
                self.assertIn(self.apply()['paragraphs'][0]['reason'], ('width_mismatch', 'space_width_risk'))

    def test_missing_glyph_only_vetoes_its_own_paragraph(self):
        self.register(missing='!')
        self.p[1][0].text += '!'
        other = self.paragraph(1)
        original = etree.tostring(self.p)
        self.apply([page([0, 1])], changed=1)
        self.assertEqual(original, etree.tostring(self.p))
        self.assertEqual(other[1][0][0].get(W + 'ascii'), FAMILY)

    def test_measured_letters_do_not_justify_unknown_or_extreme_advances(self):
        self.register(widths={'!': 2700})
        original = self.p[1][0].text
        for suffix in ('!', '??' * 15):
            self.p[1][0].text = original + suffix
            self.assertEqual(self.apply()['paragraphs'][0]['reason'], 'unverified_advance')

    def test_size_mismatch_and_unmodelled_scripts(self):
        self.register()
        self.styles.find('.//' + W + 'sz').set(W + 'val', '19')
        self.apply()
        self.styles.find('.//' + W + 'sz').set(W + 'val', '20')
        self.p[1][0].text += ' 漢字'
        self.apply()
        self.lookup.assert_not_called()

    def test_duplicate_partial_out_of_order_or_inconsistent_reference(self):
        self.register()
        self.apply([page(), page()])
        self.apply([page(pitch=13)])
        for field, value in [('fontname', 'Unrelated'), ('size', 9.5), ('x1', 75)]:
            pdf = page()
            pdf.chars[0][field] = value
            self.apply([pdf])
        pdf = page()
        pdf.chars = pdf.chars[:len(lines(0)[0])]
        self.apply([pdf])
        pdf = page()
        for g in pdf.chars[:len(lines(0)[0])]:
            g['matrix'] = (1, 0, 0, 1, g['x0'], 660)
        self.apply([pdf])
        self.paragraph(0)
        self.apply()

    def test_inline_code_and_emphasis_are_not_used_as_evidence_or_edited(self):
        self.register()
        words = lines(0)[0].split(' ', 2)
        self.p[1][0].text = ' '.join([words[2], *lines(0)[1:]])
        for name, word in [('i', words[1]), ('rFonts w:ascii="User Font"', words[0])]:
            run = etree.fromstring(f'<w:r xmlns:w="{W[1:-1]}"><w:rPr><w:{name}/></w:rPr><w:t>{word} </w:t></w:r>')
            self.p.insert(1, run)
        original = [etree.tostring(r) for r in self.p[1:3]]
        pdf = page()
        for g in pdf.chars[:len(words[0]) + 1 + len(words[1])]:
            g['fontname'] = 'OtherFace'
        self.apply([pdf], changed=1)
        self.assertEqual(original, [etree.tostring(r) for r in self.p[1:3]])
        self.assertEqual(self.p[3][0][0].get(W + 'ascii'), FAMILY)
        self.apply([pdf])

    def test_larger_inline_run_can_shift_the_baseline(self):
        self.register()
        self.p.append(etree.fromstring(f'''<w:r xmlns:w="{W[1:-1]}"><w:rPr>
            <w:rFonts w:ascii="Explicit"/><w:sz w:val="27"/></w:rPr><w:t>!</w:t></w:r>'''))
        self.apply()
        self.lookup.assert_not_called()

    def test_existing_source_family_has_no_local_override(self):
        self.register('Times New Roman', 'TimesNewRomanPSMT')
        for slot in ('ascii', 'hAnsi'):
            self.styles.find('.//' + W + 'rFonts').set(W + slot, 'Times New Roman')
        record, = self.apply([page(source='TimesNewRomanPSMT')])['paragraphs']
        self.assertEqual(record['reason'], 'already_same_family')

    def test_no_exact_local_leading_no_change(self):
        self.register()
        spacing = self.p[0][1]
        for rule in ('atLeast', 'auto', 'EXACT'):
            spacing.set(W + 'lineRule', rule)
            self.apply()
        self.p[0].remove(spacing)
        self.apply()
        self.lookup.assert_not_called()

    def test_run_in_heading_can_override_following_exact_leading(self):
        self.register()
        heading = etree.fromstring(f'''<w:p xmlns:w="{W[1:-1]}"><w:pPr>
            <w:pStyle w:val="Heading4"/><w:spacing w:line="230" w:lineRule="atLeast"/>
            <w:rPr><w:specVanish/></w:rPr></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>''')
        self.story.insert(0, heading)
        self.apply()
        heading[0].remove(heading[0][-1])
        self.apply(changed=1)

    def test_document_and_local_font_choices_are_respected(self):
        self.register()
        self.apply(font_overrides={'main_font': 'Calibri'})
        normal = self.styles[1]
        props = etree.SubElement(normal, W + 'rPr')
        etree.SubElement(props, W + 'rFonts', {W + 'ascii': 'Explicit'})
        self.apply()
        normal.remove(props)
        slots = self.styles.find('.//' + W + 'rFonts')
        slots.set(W + 'asciiTheme', 'minorHAnsi')
        self.apply()
        del slots.attrib[W + 'asciiTheme']
        for name in ('ascii', 'hAnsi'):
            slots.set(W + name, 'Custom')
        self.apply()
        for name in ('ascii', 'hAnsi'):
            slots.set(W + name, 'Calibri')
        for tag in ('rFonts', 'rStyle', 'b', 'i', 'vertAlign', 'position', 'spacing', 'w'):
            props = etree.Element(W + 'rPr')
            etree.SubElement(props, W + tag, {W + 'val': '96'})
            self.p[1].insert(0, props)
            self.apply()
            self.p[1].remove(props)

    def test_no_fields_other_stories_or_objects(self):
        self.register()
        for name in ('br', 'fldChar', 'instrText', 'tab', 'drawing', 'object', 'footnoteReference'):
            node = etree.SubElement(self.p[1], W + name)
            self.apply()
            self.p[1].remove(node)
        self.story.insert(0, etree.fromstring(f'<w:p xmlns:w="{W[1:-1]}"><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>'))
        self.apply()
        self.story.remove(self.story[0])
        etree.SubElement(self.story, W + 'tbl').append(self.p)
        self.apply()

    def test_pdf_or_registry_failure_does_not_leak_changes(self):
        self.assertEqual(self.apply([page(), object()])['reason'], 'pdf_unavailable')
        self.lookup.side_effect = OSError('offline')
        self.assertEqual(self.apply()['reason'], 'registry_unavailable')

    def test_recompute_body_profile_and_remove_only_its_adjustments(self):
        self.register()
        ps = [self.p, *(self.paragraph(i) for i in range(1, 6))]
        for p in ps:
            p[0].remove(p[0][1])
        pages = [page(range(len(ps)))]
        previous = {c: advance(c) / 1000 * 1.015 for c in native_fonts._ASCII}
        with patch.object(native_body, '_metrics', return_value=previous):
            report = native_body.apply(self.doc, self.styles, pages)
            self.assertEqual(report['changed_runs'], len(ps), report)
            self.assertEqual([c.tag for c in ps[0][1][0]], [W + 'spacing', W + 'w'])
            ps[0][1][0][1].set(W + 'val', '88')  # unrelated local edit
            original = etree.tostring(ps[0])
            result = self.apply(pages, changed=len(ps) - 1)
            self.assertEqual(result['reset_runs'], len(ps) - 1)
            self.assertLess(result['paragraphs'][1]['bias_if_kept'], -0.02)
            self.assertEqual(etree.tostring(ps[0]), original)
            for p in ps[1:]:
                self.assertEqual([c.tag for c in p[1][0]], [W + 'rFonts'])
            self.apply(pages)

    def marker(self, text='∗,†', *, bold=False):
        self.story.remove(self.p)
        self.p = etree.fromstring(f'''<w:p xmlns:w="{W[1:-1]}">
            <w:pPr><w:pStyle w:val="Credit"/><w:spacing w:line="230" w:lineRule="exact"/></w:pPr>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>REF link</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Weather Observatory</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:rPr><w:b w:val="{int(bold)}"/><w:i w:val="0"/><w:sz w:val="20"/>
            <w:vertAlign w:val="superscript"/></w:rPr><w:t>{text}</w:t></w:r>
            <w:r><w:t> Northern Research Institute</w:t></w:r></w:p>''')
        self.story.insert(0, self.p)
        self.styles.append(etree.fromstring(f'''<w:style xmlns:w="{W[1:-1]}" w:type="paragraph" w:styleId="Credit">
            <w:basedOn w:val="Normal"/><w:rPr><w:i w:val="0"/><w:sz w:val="20"/></w:rPr></w:style>'''))
        chars = []
        x = 20
        for chunk, size, y in [('WeatherObservatory', 10, 700), (text, 7, 703.5), ('NorthernResearch', 10, 700)]:
            for c in chunk:
                width = advance(c) * size / 1000
                chars.append(dict(text=c, size=size, x0=x, x1=x+width, upright=True,
                                  fontname='ABCDEF+Symbols' if size == 7 else PS,
                                  matrix=(1, 0, 0, 1, x, y)))
                x += width
            if size == 7:
                x += 3
        return SimpleNamespace(chars=chars)

    def test_missing_superscript_uses_verified_local_outlines_without_splitting_text(self):
        sample = self.marker()
        self.register('Calibri', 'Calibri', extra='†')
        self.register('CMU Serif', 'CMUSerif-Roman', extra='∗†', widths={'∗': 520})
        self.register('STIX Two Math', 'STIXTwoMath-Regular', extra='∗†')
        expected = deepcopy(self.doc)
        expected[0][0][6][0].insert(0, etree.Element(W + 'rFonts', {W + k: 'STIX Two Math' for k in ('ascii', 'hAnsi')}))
        report = self.apply([sample], changed=1)
        self.assertEqual((report['changed_runs'], report['reset_runs']), (1, 0))
        marker, = report['markers']
        self.assertEqual(marker['missing'], ['U+2217'])
        self.assertEqual(marker['source_font'], 'Symbols')
        self.assertEqual(marker['advance_error_pt'], 0)
        self.assertEqual(etree.tostring(self.doc), etree.tostring(expected))
        self.apply([sample])

    def test_bold_marker_requires_a_real_registered_bold_cut(self):
        sample = self.marker('∗', bold=True)
        self.register('Calibri', 'Calibri-Bold', bold=True)
        self.register('CMU Serif', 'CMUSerif-Roman', extra='∗')
        self.apply([sample])
        self.register('CMU Serif', 'CMUSerif-Bold', bold=True, extra='∗')
        report = self.apply([sample], changed=1)
        self.assertEqual(report['markers'][0]['postscript'], 'CMUSerif-Bold')
        self.assertEqual(self.p[6][0].find(W + 'b').get(W + 'val'), '1')

    def test_marker_requires_unique_aligned_superscript_and_missing_local_glyph(self):
        sample = self.marker()
        self.register('CMU Serif', 'CMUSerif-Roman', extra='∗†')
        self.apply([sample])  # absent default is not evidence of a missing glyph
        self.register('Calibri', 'Calibri', extra='∗†')
        self.apply([sample])
        self.registry.pop()
        self.register('Calibri', 'Calibri', extra='†')
        self.apply([sample, sample])
        self.apply([SimpleNamespace(chars=sample.chars * 2)])
        self.p.addnext(deepcopy(self.p))
        self.apply([sample])
        self.story.remove(self.p.getnext())
        for update in (dict(matrix=()), dict(matrix=None), dict(text='*'), dict(size=10), dict(matrix=(1, 0, 0, 1, 50, 700)),
                       dict(upright=False), dict(x1=float('nan')), dict(fontname='ABCDEF+Calibri')):
            with self.subTest(update=update):
                changed = deepcopy(sample)
                next(c for c in changed.chars if c['text'] == '∗').update(update)
                self.apply([changed])
        self.apply([sample, object()])
        self.apply([sample], font_overrides={'main_font': 'Calibri'})
        self.apply([sample], changed=1)

    def test_no_marker_substitution_for_incomplete_blank_oversize_or_ambiguous_faces(self):
        sample = self.marker()
        self.register('Calibri', 'Calibri', extra='†')
        for option in (dict(missing='†'), dict(empty='∗'), dict(tall='†'), dict(widths={'∗': 800}),
                       dict(widths={'∗': 630, '†': 300})):
            with self.subTest(option=option):
                self.register('CMU Serif', 'CMUSerif-Roman', extra='∗†', **option)
                self.apply([sample])
                self.registry.pop()
        self.register('CMU Serif', 'CMUSerif-Roman', extra='∗†')
        self.register('CMU Serif', 'AnotherRoman', extra='∗†')
        self.apply([sample])
        self.registry.pop()
        self.register('STIX Two Math', 'STIXTwoMath-Regular', extra='∗†')
        self.apply([sample])  # indistinguishable alternatives

    def test_marker_respects_explicit_fonts_styles_spacing_and_field_boundaries(self):
        sample = self.marker()
        self.register('Calibri', 'Calibri', extra='†')
        self.register('CMU Serif', 'CMUSerif-Roman', extra='∗†')
        for props, tag in ((self.styles[2][1], 'rFonts'), (self.p[6][0], 'rFonts'), (self.p[6][0], 'rStyle'),
                           (self.p[6][0], 'spacing'), (self.p[6][0], 'w'), (self.p[6][0], 'position')):
            with self.subTest(tag=tag):
                node = etree.SubElement(props, W + tag, {W + 'val': '1'})
                self.apply([sample])
                props.remove(node)
        self.p[6].addnext(self.p[5])  # now inside the field result
        self.apply([sample])
