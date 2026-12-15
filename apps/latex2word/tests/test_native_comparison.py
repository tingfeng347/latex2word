"""End-to-end controls for the diagnostics. No renderer or corpus is needed."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from pipeline.native_comparison import compare


FIRST = 'River level measurements'
LAST = 'Coastal survey stations'
OTHER = 'Monthly rainfall observations'


def line(text, x=40, y=700, size=10, mode=0):
    return f'BT /F1 {size} Tf {mode} Tr {x} {y} Td ({text}) Tj ET'


def document(path, *pages, sizes=None, crop=None, rotation=0, unicode_map=None):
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
        document(self.ref, line('River level') + '\n' + line('measurements', x=320))
        document(self.out, line(FIRST))
        report = compare(self.ref, self.out)
        self.assertEqual(report['text']['coverage'], 1)
        self.assertEqual(report['anchors']['reference'], 0)
        self.assertIsNone(report['anchors']['same_page_rate'])
        # Reversing the comparison shows the tail moving across columns.
        reverse = compare(self.out, self.ref)['anchors']
        self.assertEqual(reverse['mean_distance_pt'], 0)
        self.assertGreater(reverse['mean_word_distance_pt'], 70)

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


if __name__ == '__main__':
    unittest.main()
