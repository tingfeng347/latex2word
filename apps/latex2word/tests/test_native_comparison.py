"""End-to-end controls for the diagnostics. No renderer or corpus is needed."""
import json
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from pypdf import PdfWriter
from pypdf.generic import ArrayObject, DecodedStreamObject, DictionaryObject, NameObject, NumberObject

from pipeline.native_comparison import compare


FIRST = 'River level measurements'
LAST = 'Coastal survey stations'
OTHER = 'Monthly rainfall observations'


def line(text, x=40, y=700, size=10, mode=0):
    return f'BT /F1 {size} Tf {mode} Tr {x} {y} Td ({text}) Tj ET'


def embedded_font(writer, full_name, family, *, different='', wider=''):
    """Synthetic ASCII faces, with independently variable outlines and widths."""
    cmap = {i: f'g{i}' for i in range(32, 127)}
    glyphs, metrics = {}, {}
    for i, name in [(0, '.notdef'), *cmap.items()]:
        pen = TTGlyphPen(None)
        if i > 32:
            pen.moveTo((0, 0))
            pen.lineTo((100 + i, 650 if chr(i) in different else 700))
            pen.lineTo((400, 0))
            pen.closePath()
        glyphs[name] = pen.glyph()
        metrics[name] = (550 if chr(i) in wider else 500, 0)
    builder = FontBuilder(1000, isTTF=True)
    builder.setupGlyphOrder(list(glyphs))
    builder.setupCharacterMap(cmap)
    builder.setupGlyf(glyphs)
    builder.setupHorizontalMetrics(metrics)
    builder.setupHorizontalHeader(ascent=800, descent=-200)
    builder.setupNameTable(dict(familyName=family, styleName='Regular', psName=full_name.split('+')[-1]))
    builder.setupOS2()
    builder.setupPost()
    binary = BytesIO()
    builder.save(binary)
    program = DecodedStreamObject()
    program.set_data(binary.getvalue())
    base = NameObject('/' + full_name)
    descriptor = DictionaryObject({NameObject('/Type'): NameObject('/FontDescriptor'),
                                   NameObject('/FontName'): base, NameObject('/Flags'): NumberObject(32),
                                   NameObject('/FontFile2'): writer._add_object(program)})
    return DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                             NameObject('/Subtype'): NameObject('/TrueType'),
                             NameObject('/BaseFont'): base,
                             NameObject('/FirstChar'): NumberObject(32),
                             NameObject('/LastChar'): NumberObject(126),
                             NameObject('/Widths'): ArrayObject(NumberObject(metrics[g][0])
                                                                 for g in cmap.values()),
                             NameObject('/Encoding'): NameObject('/WinAnsiEncoding'),
                             NameObject('/FontDescriptor'): writer._add_object(descriptor)})


def document(path, *pages, sizes=None, crop=None, rotation=0, unicode_map=None, faces=()):
    writer = PdfWriter()

    def stream(content):
        obj = DecodedStreamObject()
        obj.set_data(content.encode('ascii'))
        return writer._add_object(obj)

    font = DictionaryObject({NameObject('/Type'): NameObject('/Font'),
                             NameObject('/Subtype'): NameObject('/Type1'),
                             NameObject('/BaseFont'): NameObject('/Helvetica')})
    if unicode_map:
        pairs = '\n'.join(f'<{ord(k):02x}> <{v.encode("utf-16-be").hex()}>'
                          for k, v in unicode_map.items())
        font[NameObject('/ToUnicode')] = stream(
            f'begincmap\n1 begincodespacerange\n<00> <ff>\nendcodespacerange\n'
            f'{len(unicode_map)} beginbfchar\n{pairs}\nendbfchar\nendcmap')
    fonts = DictionaryObject({NameObject('/F1'): writer._add_object(font)})
    for n, face in enumerate(faces, 1):
        fonts[NameObject(f'/F{n}')] = writer._add_object(embedded_font(writer, **face))
    for i, body in enumerate(pages):
        width, height = sizes[i] if sizes else (600, 800)
        page = writer.add_blank_page(width=width, height=height)
        if crop:
            page.cropbox.lower_left = crop[:2]
            page.cropbox.upper_right = crop[2:]
        page.rotate(rotation)
        page[NameObject('/Resources')] = DictionaryObject({NameObject('/Font'): fonts})
        page[NameObject('/Contents')] = stream(body)
    writer.write(path)
    return path


class NativeComparisonTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.ref = Path(tmp.name) / 'reference.pdf'
        self.out = Path(tmp.name) / 'exported.pdf'

    def test_identity_has_measured_coordinates_and_distinct_edges(self):
        document(self.ref, line(FIRST) + '\n' + line(LAST, x=300, y=90), line(OTHER))
        report = compare(self.ref, self.ref)
        self.assertEqual(json.loads(json.dumps(report, allow_nan=False)), report)
        self.assertNotIn('passed', report)
        self.assertEqual(report['reference_pages'], 2)
        self.assertEqual(report['exported_pages'], 2)
        self.assertEqual(report['size_mismatch_pages'], [])
        self.assertEqual(report['text']['coverage'], 1)
        self.assertEqual(report['anchors']['reference'], 3)
        self.assertEqual(report['anchors']['same_page_coverage'], 1)
        self.assertEqual(report['edges']['reference'], 3)  # lone anchor counts once
        self.assertEqual(report['anchors']['p90_distance_pt'], 0)
        self.assertEqual(report['anchors']['font_mae_pt'], 0)
        page = report['pages'][0]
        self.assertEqual(page['first']['reference'],
                         dict(page=1, x_pt=40, y_pt=100, font_pt=10))
        self.assertEqual(page['last']['phrase'], LAST.lower())
        self.assertEqual(page['last']['exported']['y_pt'], 710)

    def test_scaled_wps_style_font_and_three_four_five_displacement(self):
        document(self.ref, line(FIRST), line(LAST))
        document(self.out, f'q 0.05 0 0 0.05 0 0 cm {line(FIRST, 860, 13920, 240)} Q',
                 line(LAST, size=8))
        report = compare(self.ref, self.out)
        first = report['pages'][0]['first']
        self.assertEqual(first['exported']['font_pt'], 12)
        self.assertEqual(first['distance_pt'], 5)
        self.assertEqual(first['font_bias_pt'], 2)
        self.assertEqual(report['anchors']['font_mae_pt'], 2)
        self.assertEqual(report['anchors']['font_bias_pt'], 0)
        self.assertEqual(report['anchors']['mean_same_page_distance_pt'], 2.5)

    def test_font_error_in_final_word_is_counted(self):
        document(self.ref, line(FIRST))
        document(self.out, line('River level') + '\n' + line('measurements', x=92, size=13))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 1)
        self.assertEqual(result['anchors']['font_mae_pt'], 1)

    def test_unembedded_pdf_fallback_cannot_prove_the_face(self):
        document(self.ref, line(FIRST))
        faces = compare(self.ref, self.ref)['font_faces']
        self.assertEqual(faces['paired_characters'], len(FIRST.replace(' ', '')))
        self.assertEqual(faces['unknown'], faces['paired_characters'])
        self.assertEqual(faces['family']['unknown'], faces['paired_characters'])
        self.assertEqual(faces['exact_name'], 0)
        self.assertFalse(faces['pairs'][0]['reference']['embedded'])

    def test_overlapping_phrase_occurrences_do_not_reweight_embedded_names(self):
        sentence = FIRST + ' continue every month'
        document(self.ref, line(sentence), faces=[dict(full_name='ABCDEF+Study-Regular', family='Study')])
        document(self.out, line(sentence), faces=[dict(full_name='UVWXYZ+Study-Regular', family='Study')])
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 4)
        faces = result['font_faces']
        length = len(sentence.replace(' ', ''))
        self.assertEqual(faces['reference_characters'], length)
        self.assertEqual(faces['paired_characters'], length)
        self.assertEqual(faces['exact_name'], length)
        self.assertEqual(faces['same_design'], 0)
        self.assertEqual(faces['family'], {'same': length, 'different': 0, 'unknown': 0})
        pair, = faces['pairs']
        self.assertEqual(pair['reference']['name'], 'Study-Regular')
        self.assertEqual(pair['exported']['family'], 'Study')
        self.assertEqual(json.loads(json.dumps(result, allow_nan=False)), result)

    def test_single_in_word_face_change_is_visible_at_zero_size_error(self):
        regular = dict(full_name='Study-Regular', family='Study')
        document(self.ref, line(FIRST), faces=[regular])
        for family in ('Study', 'Elsewhere'):
            other = dict(full_name=family + '-Bold', family=family)
            document(self.out, 'BT /F1 10 Tf 40 700 Td (River level measure) Tj '
                     '/F2 10 Tf (m) Tj /F1 10 Tf (ents) Tj ET', faces=[regular, other])
            result = compare(self.ref, self.out)
            self.assertEqual(result['anchors']['font_mae_pt'], 0)
            faces = result['font_faces']
            self.assertEqual(faces['substitute'], 1)
            self.assertEqual(faces['exact_name'], len(FIRST.replace(' ', '')) - 1)
            self.assertEqual(faces['family']['different'], int(family != 'Study'))
            self.assertEqual(faces['pairs'][1]['exported']['full_name'], other['full_name'])

    def test_different_name_requires_live_glyph_and_advance_evidence(self):
        text = 'level measurements 2001'
        src = dict(full_name='CMR10', family='Computer Modern')
        dst = dict(full_name='CMUSerif-Roman', family='CMU Serif', different='e', wider='s')
        document(self.ref, line(text), faces=[src])
        document(self.out, line(text), faces=[dst])
        result = compare(self.ref, self.out)
        faces = result['font_faces']
        changed = text.count('e') + text.count('s')
        self.assertEqual(faces['pairs'][0]['different_outlines'], 'e')
        self.assertEqual(faces['pairs'][0]['different_advances'], 's')
        self.assertIn('s', faces['pairs'][0]['equal_outlines'])
        self.assertEqual(faces['same_design'], len('levelmeasurements') - changed)
        self.assertEqual(faces['substitute'], changed)
        self.assertEqual(faces['unknown'], 4)  # digits outside the outline probe
        self.assertEqual(faces['exact_name'], 0)
        self.assertEqual(faces['exact_or_design_rate'], faces['same_design'] / faces['paired_characters'])
        self.assertEqual(json.loads(json.dumps(result, allow_nan=False)), result)
        for name in ('CMR9', 'CMTI10', 'CMMI10'):
            document(self.ref, line(text), faces=[dict(src, full_name=name)])
            faces = compare(self.ref, self.out)['font_faces']
            self.assertEqual(faces['same_design'], 0)
            self.assertEqual(faces['substitute'], faces['paired_characters'])

    def test_inconsistent_overlaps_never_reuse_a_word_in_either_direction(self):
        document(self.ref, line('Alpha bravo charlie delta'))
        document(self.out, line('Alpha bravo charlie'), line('bravo charlie delta'))
        for a, b, count in ((self.ref, self.out, 1), (self.out, self.ref, 2)):
            result = compare(a, b)
            self.assertEqual(result['anchors']['matched'], 2)
            faces = result['font_faces']
            self.assertEqual(faces['paired_characters'], len('Alphadelta'))
            self.assertEqual(faces['conflicting_characters'], count * len('bravocharlie'))
            self.assertEqual(faces['conflicting_characters'], faces['unpaired_characters'])

    def test_italic_shear_does_not_increase_font_size(self):
        document(self.ref, line(FIRST))
        document(self.out, f'BT /F1 10 Tf 1 0 0.32 1 40 700 Tm ({FIRST}) Tj ET')
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['font_mae_pt'], 0)

    def test_swapping_pages_preserves_text_but_not_position(self):
        document(self.ref, line(FIRST), line(LAST))
        document(self.out, line(LAST), line(FIRST))
        report = compare(self.ref, self.out)
        self.assertEqual(report['text']['coverage'], 1)
        self.assertLess(report['pages'][0]['text']['coverage'], 1)
        self.assertEqual(report['anchors']['matched'], 2)
        self.assertEqual(report['anchors']['same_page_rate'], 0)
        self.assertEqual(report['anchors']['mean_distance_pt'], 800)
        self.assertIsNone(report['anchors']['mean_same_page_distance_pt'])
        self.assertEqual([p['first']['page_delta'] for p in report['pages']], [1, -1])

    def test_export_rewraps_a_phrase_on_one_or_two_pages(self):
        document(self.ref, line(FIRST))
        document(self.out, line('River level') + '\n' + line('measurements', y=687))
        result = compare(self.ref, self.out)['anchors']
        self.assertEqual(result['same_page'], 1)
        self.assertEqual(result['split'], 0)
        document(self.out, line('River level', y=25), line('measurements'))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 1)
        self.assertEqual(result['anchors']['split'], 1)
        self.assertEqual(result['anchors']['same_page'], 0)
        self.assertEqual(result['pages'][0]['first']['exported_end_page'], 2)

    def test_repeated_reference_is_never_an_anchor_even_on_same_page(self):
        repeated = line('rainfall rainfall rainfall rainfall')
        document(self.ref, repeated, line(FIRST), line(FIRST), line(LAST))
        document(self.out, repeated, line(FIRST), line(LAST))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['reference'], 1)
        self.assertIsNone(result['pages'][0]['first'])
        self.assertIsNone(result['pages'][1]['last'])
        self.assertEqual(result['pages'][3]['first']['exported']['page'], 3)

    def test_changing_page_number_cannot_make_a_running_head_unique(self):
        document(self.ref, *(line(f'Station report {n}', y=770) + '\n' + line(phrase)
                             for n, phrase in enumerate((FIRST, LAST), 1)))
        report = compare(self.ref, self.ref)
        self.assertEqual(report['anchors']['reference'], 2)
        self.assertEqual(report['pages'][0]['first']['phrase'], FIRST.lower())

    def test_separate_columns_cannot_form_one_reference_phrase(self):
        document(self.out, line(FIRST))
        for x in (112, 320):
            document(self.ref, line('River level') + '\n' + line('measurements', x=x))
            report = compare(self.ref, self.out)
            self.assertEqual(report['text']['coverage'], 1)
            self.assertEqual(report['anchors']['reference'], 0)
            self.assertIsNone(report['anchors']['same_page_rate'])
            reverse = compare(self.out, self.ref)
            self.assertEqual(reverse['anchors']['missing_reasons'], {'column_gap': 1})
            self.assertEqual(reverse['font_faces']['paired_characters'], 0)
        # Actual wrapping into a second column still measures the displaced tail.
        document(self.ref, line('River level') + '\n' + line('measurements', x=320, y=770))
        reverse = compare(self.out, self.ref)['anchors']
        self.assertEqual(reverse['mean_distance_pt'], 0)
        self.assertGreater(reverse['mean_word_distance_pt'], 70)

    def test_justified_line_with_repeated_wide_gaps_keeps_its_phrases(self):
        sentence = FIRST + ' continue every month'
        document(self.ref, line(sentence))
        document(self.out, f'BT /F1 10 Tf 20 Tw 40 700 Td ({sentence}) Tj ET')
        for a, b in ((self.ref, self.out), (self.out, self.ref)):
            result = compare(a, b)
            self.assertEqual(result['anchors']['matched'], 4)
            self.assertGreater(result['anchors']['mean_word_distance_pt'], 0)

    def test_regular_gaps_between_separate_cells_are_not_justified_prose(self):
        words = 'dandelion dandelino dalendion dandelnoi'
        document(self.ref, line(words))
        cells = [f'{x - 5} 698 54 12 re S ' + line(word, x=x)
                 for x, word in zip((40, 104, 168, 232), words.split())]
        document(self.out, '\n'.join(cells))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 0)

    def test_discretionary_line_end_hyphen_keeps_the_word(self):
        document(self.ref, line(FIRST))
        document(self.out, line('River level measure-') + '\n' + line('ments', y=685))
        report = compare(self.ref, self.out)
        self.assertEqual(report['text']['coverage'], 1)
        self.assertEqual(report['anchors']['matched'], 1)

    def test_reordered_words_are_detected_even_if_character_bags_match(self):
        document(self.ref, line(FIRST))
        document(self.out, line('River measurements level'))
        report = compare(self.ref, self.out)
        self.assertEqual(report['text']['coverage'], 1)
        self.assertEqual(report['anchors']['coverage'], 0)
        self.assertEqual(report['anchors']['missing'], 1)

    def test_export_duplicate_is_ambiguous_not_nearest(self):
        document(self.ref, line(FIRST))
        for pages in [(line(FIRST), line(FIRST)),
                      (line(FIRST) + '\n' + line(FIRST.lower(), y=600),)]:
            with self.subTest(pages=pages):
                document(self.out, *pages)
                result = compare(self.ref, self.out)
                self.assertEqual(result['anchors']['ambiguous'], 1)
                self.assertEqual(result['anchors']['coverage'], 0)
                self.assertEqual(result['anchors']['missing'], 0)
                self.assertIsNone(result['anchors']['same_page_rate'])
                self.assertIsNone(result['anchors']['font_mae_pt'])
                self.assertGreater(result['text']['extra_characters'], 0)

    def test_missing_edges_count_even_if_survivors_improve(self):
        document(self.ref, '\n'.join([line(FIRST), line(OTHER, y=350), line(LAST, y=90)]))
        document(self.out, line(OTHER, y=350))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['same_page_rate'], 1)
        self.assertEqual(result['anchors']['same_page_coverage'], 1 / 3)
        self.assertEqual(result['edges']['missing'], 2)
        self.assertEqual(result['pages'][0]['first']['status'], 'missing')
        self.assertEqual(result['pages'][0]['last']['phrase'], LAST.lower())
        self.assertEqual(result['text']['missing_characters'], len((FIRST + LAST).replace(' ', '')))

    def test_blank_pages_no_evidence_or_false_success(self):
        document(self.ref, '', line(FIRST))
        document(self.out, '')
        result = compare(self.ref, self.out)
        self.assertEqual(result['page_delta'], -1)
        self.assertEqual(result['text']['coverage'], 0)
        self.assertIsNone(result['text']['precision'])
        self.assertIsNone(result['pages'][1]['exported_size_pt'])
        self.assertEqual(result['pages'][1]['text']['coverage'], 0)
        self.assertIsNone(result['anchors']['mean_distance_pt'])
        result = compare(self.out, self.ref)
        self.assertIsNone(result['text']['coverage'])
        self.assertIsNone(result['anchors']['coverage'])
        self.assertIsNone(result['pages'][1]['reference_size_pt'])
        self.assertEqual(result['pages'][1]['text']['precision'], 0)
        json.dumps(result, allow_nan=False)

    def test_extra_blank_and_variable_page_geometry(self):
        document(self.ref, '', line(FIRST))
        document(self.out, '', line(FIRST), '', sizes=[(600, 850), (600.04, 800), (612, 792)])
        result = compare(self.ref, self.out)
        self.assertEqual(result['page_delta'], 1)
        self.assertEqual(result['size_mismatch_pages'], [1])
        self.assertEqual(result['max_size_delta_pt'], 50)
        self.assertEqual(result['pages'][2]['exported_size_pt'], [612, 792])
        self.assertEqual(result['anchors']['mean_distance_pt'], 50)
        self.assertEqual(result['anchors']['mean_same_page_distance_pt'], 0)

    def test_matching_crops_do_not_hide_different_paper_sizes(self):
        document(self.ref, line(FIRST))
        document(self.out, line(FIRST), sizes=[(612, 800)], crop=(0, 0, 600, 800))
        report = compare(self.ref, self.out)
        self.assertEqual(report['size_mismatch_pages'], [1])
        self.assertEqual(report['max_size_delta_pt'], 12)
        self.assertEqual(report['pages'][0]['exported_paper_pt'], [612, 800])
        self.assertEqual(report['pages'][0]['exported_size_pt'], [600, 800])

    def test_crop_translation_rotation_and_invisible_text(self):
        document(self.ref, line(FIRST))
        document(self.out, line(FIRST, x=60, y=650), crop=(20, 25, 550, 750))
        self.assertEqual(compare(self.ref, self.out)['anchors']['mean_distance_pt'], 0)
        document(self.out, line(FIRST, x=100, y=40), rotation=90)
        result = compare(self.ref, self.out)
        self.assertEqual(result['pages'][0]['exported_size_pt'], [800, 600])
        self.assertEqual(result['anchors']['mean_distance_pt'], 0)
        for body in (line(FIRST, mode=3), line(FIRST, mode=7), line(FIRST, x=850)):
            with self.subTest(body=body):
                document(self.out, body)
                result = compare(self.ref, self.out)
                self.assertEqual(result['text']['coverage'], 0)
                self.assertEqual(result['anchors']['missing'], 1)

    def test_normalization_does_not_shift_origin_after_a_ligature_or_surrogate(self):
        document(self.ref, line('Q Z') + '\n' + line('field survey results', x=80, y=600),
                 unicode_map={'Q': '𝛿', 'Z': 'ﬁ'})
        document(self.out, line('Zeld survey results', x=80, y=600), unicode_map={'Z': 'ﬁ'})
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 1)
        self.assertEqual(result['anchors']['mean_distance_pt'], 0)
        self.assertEqual(result['text']['missing_characters'], 3)
        self.assertEqual(result['font_faces']['paired_characters'], len('fieldsurveyresults'))

    def test_casefold_match_does_not_create_an_artificial_glyph_pair(self):
        document(self.ref, line('Q level measurements'), unicode_map={'Q': 'ß'})
        document(self.out, line('ss level measurements'))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 1)
        self.assertEqual(result['font_faces']['paired_characters'], len('levelmeasurements'))
        self.assertEqual(result['font_faces']['unpaired_characters'], 1)

    def test_cjk_uses_unique_runs_and_reference_cache_tracks_content(self):
        mapping = dict(zip('ABCDEF', '气象观测记录'))
        document(self.ref, line('ABCDEF'), unicode_map=mapping)
        document(self.out, line('ABCDEF'), unicode_map=mapping)
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['matched'], 1)
        self.assertEqual(result['pages'][0]['first']['phrase'].replace(' ', ''), '气象观测记录')
        document(self.ref, line(OTHER))
        result = compare(self.ref, self.out)
        self.assertEqual(result['anchors']['missing'], 1)
        self.assertEqual(result['text']['coverage'], 0)

    def test_operator_order_and_page_end_symbols_survive_word_tokenization(self):
        document(self.ref, line('River + level - measurements'))
        document(self.out, line('River - level + measurements'))
        result = compare(self.ref, self.out)
        self.assertEqual(result['text']['coverage'], 1)
        self.assertEqual(result['anchors']['missing_reasons'], {'changed_separator': 1})
        self.assertEqual(result['pages'][0]['first']['reference_separators'], ['+', '-'])
        self.assertEqual(result['font_faces']['paired_characters'], 0)
        self.assertIsNone(result['font_faces']['exact_name_rate'])
        document(self.out, line('River + level -', y=25), line('measurements'))
        self.assertEqual(compare(self.ref, self.out)['anchors']['split'], 1)
        document(self.out, line('River + level +', y=25), line('measurements'))
        self.assertEqual(compare(self.ref, self.out)['anchors']['matched'], 0)
        document(self.ref, line('++ -- ='))
        faces = compare(self.ref, self.ref)['font_faces']
        self.assertIsNone(faces['coverage'])
        self.assertEqual(faces['pairs'], [])

    def test_lost_and_ambiguous_phrases_stay_in_the_fixed_denominator(self):
        document(self.ref, line(FIRST), line(LAST), line(OTHER))
        document(self.out, line(FIRST), line(OTHER), line(OTHER), '')
        result = compare(self.ref, self.out)
        for a in (result['anchors'], result['edges']):
            self.assertEqual((a['matched'], a['missing'], a['ambiguous']), (1, 1, 1))
            self.assertEqual(a['coverage'], 1 / 3)
            self.assertEqual(a['same_page_rate'], 1)
            self.assertEqual(a['same_page_coverage'], 1 / 3)
            self.assertEqual(a['font_mae_pt'], 0)
        faces = result['font_faces']
        self.assertEqual(faces['paired_characters'], len(FIRST.replace(' ', '')))
        self.assertEqual(faces['unpaired_characters'], len((LAST + OTHER).replace(' ', '')))
        self.assertEqual(result['page_delta'], 1)
        self.assertIsNone(result['pages'][3]['reference_size_pt'])


if __name__ == '__main__':
    unittest.main()
