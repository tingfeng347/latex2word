"""Exercise the public calibration against real SFNTs in an isolated registry."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, TTFont
from lxml import etree

from pipeline import native_fonts as fonts

W = fonts.W
TEXT = ('A careful comparison considers the width of each letter in running text. '
        'Even a small change can move a word onto another line. '
        'Separate notes, captions and tables follow their own local formatting. '
        'Without sound evidence the original settings should remain unchanged.')


def advance(ch):
    return 260 + ord(ch) % 13 * 25


def page(text=TEXT, name='ABCDEF+CMR10', *, size=10):
    return SimpleNamespace(chars=[{'fontname': name, 'text': ch, 'size': size, 'upright': True,
                                   'width': size * advance(ch) / 1000, 'adv': 100,
                                   'top': 24 + i // 32 * 12} for i, ch in enumerate(text)])


class NativeFontTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.registry = []
        self.lookup = self.enterContext(patch.object(fonts, '_installed', return_value=self.registry))
        self.doc = etree.fromstring(f'''<w:document xmlns:w="{W[1:-1]}"><w:body>
          <w:p><w:pPr><w:pStyle w:val="Normal"/><w:ind w:left="30"/></w:pPr>
          <w:r><w:t>{TEXT}</w:t></w:r>
          <w:r><w:rPr><w:rFonts w:ascii="Courier" w:hAnsi="Courier"/><w:w w:val="95"/>
            <w:sz w:val="16"/></w:rPr><w:t>code Ω</w:t></w:r></w:p>
          <w:p><w:pPr><w:pStyle w:val="Code"/></w:pPr><w:r><w:t>code ε</w:t></w:r></w:p>
          </w:body></w:document>''')
        self.styles = etree.fromstring(f'''<w:styles xmlns:w="{W[1:-1]}">
          <w:docDefaults><w:rPrDefault><w:rPr>
          <w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Other" w:eastAsia="CJK"/>
          <w:sz w:val="20"/></w:rPr></w:rPrDefault>
          <w:pPrDefault><w:pPr><w:spacing w:line="240" w:lineRule="atLeast"/></w:pPr></w:pPrDefault>
          </w:docDefaults><w:style w:styleId="Normal" w:type="paragraph" w:default="1"/>
          <w:style w:styleId="Code"><w:rPr><w:rFonts w:ascii="Courier" w:hAnsi="Courier"/>
          </w:rPr></w:style></w:styles>''')
        self.slots = self.styles.find('.//' + W + 'rFonts')

    def register(self, family, *, delta=0, height=1100, missing=None, collection=False):
        # Small real TrueType faces. The path carries no family/style hint.
        files = []
        for style in ('Regular', 'Bold', 'Italic', 'Bold Italic'):
            ps = (family + '-' + style).replace(' ', '')
            subset = [chr(n) for n in range(32, 127) if missing != (style, chr(n))]
            cmap = {ord(ch): f'uni{ord(ch):04X}' for ch in subset}
            order = ['.notdef', *cmap.values()]
            builder = FontBuilder(1000, isTTF=True)
            builder.setupGlyphOrder(order)
            builder.setupCharacterMap(cmap)
            pen = TTGlyphPen(None)
            pen.moveTo((0, 0))
            pen.lineTo((100, 500))
            pen.lineTo((200, 0))
            pen.closePath()
            outline = pen.glyph()
            builder.setupGlyf({g: outline for g in order})
            metrics = {cmap[ord(ch)]: (advance(ch) + delta, 0) for ch in subset}
            builder.setupHorizontalMetrics({'.notdef': (500, 0), **metrics})
            builder.setupHorizontalHeader(ascent=800, descent=-200, lineGap=height-1000)
            builder.setupNameTable({'familyName': family, 'styleName': style, 'psName': ps})
            bold, italic = 'Bold' in style, 'Italic' in style
            builder.font['head'].macStyle = int(bold) + 2 * italic
            builder.setupOS2(usWeightClass=700 if bold else 400, fsSelection=32 * bold + italic,
                             usWinAscent=800, usWinDescent=200, sTypoAscender=800, sTypoDescender=-200)
            builder.setupPost()
            file = self.folder / f'font{len(self.registry)}.ttf'
            builder.save(file)
            files.append(file)
            self.registry.append((family, ps, str(file)))
        if collection:
            merged = self.folder / f'font{len(self.registry)}.ttc'
            with TTCollection() as archive:
                archive.fonts = [TTFont(f) for f in files]
                archive.save(merged)
            self.registry[-4:] = [(family, ps, str(merged)) for _, ps, _ in self.registry[-4:]]

    def check(self, pages=None, *, selected=None):
        before = etree.tostring(self.doc)
        expected = etree.fromstring(etree.tostring(self.styles))
        if selected:
            for slot in ('ascii', 'hAnsi'):
                expected.find('.//' + W + 'rFonts').set(W + slot, selected)
        record = fonts.apply(self.doc, self.styles, pages if pages is not None else [page()])
        self.assertEqual(record['status'], 'applied' if selected else 'skipped', record)
        self.assertEqual(record.get('selected_family'), selected)
        self.assertEqual(etree.tostring(self.doc), before)
        self.assertEqual(etree.tostring(self.styles), etree.tostring(expected))
        self.assertEqual(json.loads(json.dumps(record, allow_nan=False)), record)
        return record

    @staticmethod
    def candidate(record, family):
        return next(item for item in record['candidates'] if item['family'] == family)

    def test_verified_same_source_beats_a_closer_substitute_and_preserves_all_overrides(self):
        self.register('Calibri', delta=45)
        self.register('Cochin')
        self.register('CMU Serif', delta=2, collection=True)
        other = page('Completely different code and references.' * 50, 'AnotherTextFace')
        record = self.check([other, page()], selected='CMU Serif')
        self.assertEqual(record['reason'], 'same_source')
        self.assertEqual(record['source_font'], 'CMR10')
        self.assertEqual(record['reference_pitch_pt'], 12)
        self.assertEqual(len(self.candidate(record, 'CMU Serif')['faces']), 4)
        self.check()  # idempotent, including under subsequent passes

    def test_known_source_can_select_a_measurably_closer_substitute(self):
        self.register('Calibri', delta=35)
        self.register('Cochin')
        record = self.check([page(name='LinLibertineT')], selected='Cochin')
        self.assertEqual(record['reason'], 'measured_substitute')
        self.assertTrue(record['uncertain'])
        self.assertEqual(self.candidate(record, 'Cochin')['width_error'], 0)

    def test_small_improvement_does_not_justify_a_new_family(self):
        self.register('Calibri', delta=1)
        self.register('Cochin')
        self.assertIn('insufficient_improvement', self.candidate(self.check(), 'Cochin')['risks'])

    def test_verified_existing_face_is_kept(self):
        self.register('Calibri')
        record = self.check([page(name='Calibri-Regular')])
        self.assertEqual(record['reason'], 'already_same_source')
        self.assertFalse(record['uncertain'])

    def test_exact_regular_postscript_match_can_identify_another_family(self):
        self.register('Other Serif')
        record = self.check([page(name='ZYXWVU+OtherSerif-Regular')], selected='Other Serif')
        self.assertTrue(self.candidate(record, 'Other Serif')['exact_name'])
        self.assertTrue(record['default_fallback_unknown'])

    def test_bold_or_unrecognised_font_never_guesses_from_width_alone(self):
        self.register('Calibri', delta=30)
        self.register('Cochin')
        for name in ('CMMI10', 'CMTT10', 'CMR10-Bold', 'LinLibertineTI', 'Cochin-Bold', 'MyCMR10'):
            with self.subTest(name=name):
                self.check([page(name=name)])

    def test_missing_default_does_not_establish_substitute_gain(self):
        self.register('Cochin')
        record = self.check()
        self.assertIn('unverified_default', self.candidate(record, 'Cochin')['risks'])

    def test_expansion_blocks_a_better_width_error(self):
        self.register('Calibri', delta=-20)
        self.register('Cochin')
        record = self.check()
        self.assertIn('reflow_risk', self.candidate(record, 'Cochin')['risks'])

    def test_line_metrics_can_disqualify_even_a_perfect_match(self):
        self.register('CMU Serif', height=1390)
        candidate = self.candidate(self.check(), 'CMU Serif')
        self.assertEqual(candidate['width_error'], 0)
        self.assertIn('line_height_risk', candidate['risks'])

    def test_mixed_text_can_raise_line_height(self):
        self.register('CMU Serif')
        path = self.registry[1][2]
        with TTFont(path) as bold:
            bold['hhea'].lineGap = 550
            bold.save(path)
        candidate = self.candidate(self.check(), 'CMU Serif')
        self.assertEqual(candidate['line_pt'], 11.0)
        self.assertEqual(candidate['max_line_pt'], 15.5)
        self.assertIn('line_height_risk', candidate['risks'])

    def test_incomplete_ascii_in_an_unused_variant_is_unsafe(self):
        self.register('CMU Serif', missing=('Bold Italic', '~'))
        candidate = self.candidate(self.check(), 'CMU Serif')
        self.assertIn('missing_glyphs', candidate['risks'])
        self.assertEqual(candidate['faces']['bolditalic']['ascii'], 94)

    def test_placeholder_alias_does_not_count_as_ascii_coverage(self):
        self.register('CMU Serif')
        path = self.registry[0][2]
        with TTFont(path) as regular:
            for table in regular['cmap'].tables:
                table.cmap[ord('Q')] = table.cmap[ord('R')]
            regular.save(path)
        self.assertIn('incomplete_family', self.candidate(self.check(), 'CMU Serif')['risks'])

    def test_missing_inherited_non_ascii_character_blocks_global_change(self):
        self.register('CMU Serif')
        self.doc.find('.//' + W + 't').text += ' café'
        candidate = self.candidate(self.check(), 'CMU Serif')
        self.assertEqual(candidate['faces']['regular']['missing_sample'], ['U+00E9'])

    def test_east_asian_override_does_not_hide_an_inherited_latin_glyph(self):
        self.register('CMU Serif')
        slots = self.doc.find('.//' + W + 'rFonts')
        slots.attrib.clear()
        slots.set(W + 'eastAsia', 'CJK')
        candidate = self.candidate(self.check(), 'CMU Serif')
        self.assertEqual(candidate['faces']['regular']['missing_sample'], ['U+03A9'])

    def test_unregistered_ttc_member_cannot_fill_a_missing_variant(self):
        self.register('CMU Serif', collection=True)
        self.registry.pop()
        self.assertIn('incomplete_family', self.candidate(self.check(), 'CMU Serif')['risks'])

    def test_registry_aliases_broken_files_and_postscript_mismatches_are_not_proof(self):
        self.register('Unrelated')
        self.registry[:] = [('CMU Serif', ps, path) for _, ps, path in self.registry]
        self.check()
        self.registry.clear()
        self.register('CMU Serif')
        family, ps, path = self.registry[0]
        self.registry[0] = (family, ps + 'Alternate', path)
        self.check()
        self.registry[0] = (family, ps, path)
        Path(path).write_bytes(b'bad font')
        self.check()

    def test_no_ambiguous_or_insufficient_reference_and_no_registry_access(self):
        rotated = page()
        for c in rotated.chars:
            c['upright'] = False
        for pages in ([], [page('Tiny')], [rotated], [page(size=8)], [page('Other content ' * 80)],
                      [page(), page(name='LinLibertineT')]):
            self.check(pages)
        self.lookup.assert_not_called()

    def test_partial_pdf_widths_cannot_qualify_an_entire_face(self):
        sample = page()
        for ch in sample.chars[180:]:
            ch['width'] = 0
        self.assertEqual(self.check([sample])['reason'], 'weak_or_ambiguous_reference')
        self.lookup.assert_not_called()

    def test_explicit_theme_custom_default_or_normal_are_preserved(self):
        for key, value in [('asciiTheme', 'majorAscii'), ('hAnsiTheme', 'minorHAnsi'), ('hAnsi', 'Other')]:
            original = dict(self.slots.attrib)
            self.slots.set(W + key, value)
            self.check()
            self.slots.attrib.clear()
            self.slots.attrib.update(original)
        for key in ('ascii', 'hAnsi'):
            self.slots.set(W + key, 'Custom')
        self.check()
        for key in ('ascii', 'hAnsi'):
            self.slots.set(W + key, 'Calibri')
        normal = self.styles.find(W + 'style')
        etree.SubElement(etree.SubElement(normal, W + 'rPr'), W + 'rFonts', {W + 'ascii': 'Custom'})
        self.check()
        self.lookup.assert_not_called()

    def test_explicit_body_runs_do_not_vote(self):
        run = self.doc.find('.//' + W + 'r')
        prop = etree.SubElement(run, W + 'rPr')
        etree.SubElement(prop, W + 'rFonts', {W + 'ascii': 'Other'})
        self.assertEqual(self.check()['reason'], 'insufficient_plain_prose')
        self.lookup.assert_not_called()

    def test_custom_default_width_is_never_ignored(self):
        etree.SubElement(self.slots.getparent(), W + 'w', {W + 'val': '95'})
        self.check()
        self.lookup.assert_not_called()

    def test_optional_resource_failures_leave_the_document_unchanged(self):
        self.assertEqual(self.check([object()])['reason'], 'pdf_unavailable')
        self.lookup.side_effect = OSError('no registry')
        self.assertEqual(self.check()['reason'], 'registry_unavailable')
