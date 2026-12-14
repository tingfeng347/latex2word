"""Real ZIP/PDF controls for exact dynamic-PAGE text separation."""

from collections import Counter
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile

from docx_page_fields import verify_page_fields
from verify_pdf_replica import coverage, docx_structure, pdf_counts


W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PR = "http://schemas.openxmlformats.org/package/2006/relationships"
WP = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
WPS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"


def complex_page(code=" PAGE ", cache="1"):
    return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
            f'<w:r><w:instrText>{code}</w:instrText></w:r>'
            '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
            f'<w:r><w:t>{cache}</w:t></w:r>'
            '<w:r><w:fldChar w:fldCharType="end"/></w:r>')


def section(numbering="", extra="", relation="rFoot"):
    return (f'<w:sectPr><w:footerReference w:type="default" r:id="{relation}"/>'
            '<w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440" w:footer="720"/>'
            f'{numbering}{extra}</w:sectPr>')


def docx(path, *, body="AAA", footer=None, sections=None, relationship=None, extra_parts=None):
    if footer is None:
        footer = complex_page()
    if sections is None:
        sections = section()
    if relationship is None:
        relationship = (f'<Relationship Id="rFoot" Type="{R}/footer" Target="footer_plain.xml"/>')
    parts = {
        "word/document.xml": (f'<w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="{WP}" '
                              f'xmlns:a="{A}" xmlns:wps="{WPS}"><w:body>'
                              f'<w:p><w:r><w:t>{body}</w:t></w:r></w:p>{sections}</w:body></w:document>'),
        "word/footer_plain.xml": (f'<w:ftr xmlns:w="{W}"><w:p><w:pPr><w:jc w:val="center"/>'
                                 f'</w:pPr>{footer}</w:p></w:ftr>'),
        "word/_rels/document.xml.rels": f'<Relationships xmlns="{PR}">{relationship}</Relationships>',
    }
    parts.update(extra_parts or {})
    with zipfile.ZipFile(path, "w") as archive:
        for name, xml in parts.items():
            archive.writestr(name, xml)


def ordinary_table(text="Value 2"):
    return (f'<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr>'
            '<w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>'
            f'{text}</w:t></w:r></w:p></w:tc></w:tr></w:tbl>')


def inline_drawing(text="Diagram label"):
    return (f'<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/>'
            '<a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">'
            f'<wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>{text}</w:t></w:r></w:p>'
            '</w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic>'
            '</wp:inline></w:drawing></w:r></w:p>')


def searchable_pdf(path, footers, *, body_texts=None, footer_x_shift=0, footer_y_shift=0):
    """Small self-contained PDF writer; exercise actual pdfplumber extraction."""
    body_texts = body_texts or ["A"] * len(footers)
    objects = [b'<< /Type /Catalog /Pages 2 0 R >>', b'',
               b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>']
    page_ids = []
    def escaped(text):
        return text.replace('\\', '\\\\').replace('(', '\\(').replace(')', '\\)')
    for index, footer in enumerate(footers):
        page_id, stream_id = len(objects) + 1, len(objects) + 2
        page_ids.append(page_id)
        objects.append((f'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] '
                        f'/Resources << /Font << /F1 3 0 R >> >> /Contents {stream_id} 0 R >>').encode())
        # Helvetica decimal digits all have 556-unit advance.
        x = 306 - len(footer) * 12 * 0.556 / 2 + footer_x_shift
        y = 36 + footer_y_shift
        content = (f'BT /F1 12 Tf 72 700 Td ({escaped(body_texts[index])}) Tj ET\n'
                   f'BT /F1 12 Tf {x:.4f} {y:.4f} Td ({escaped(footer)}) Tj ET').encode()
        objects.append(b'<< /Length ' + str(len(content)).encode() + b' >>\nstream\n' + content + b'\nendstream')
    objects[1] = (f'<< /Type /Pages /Kids [{" ".join(f"{p} 0 R" for p in page_ids)}] '
                  f'/Count {len(page_ids)} >>').encode()
    data = bytearray(b'%PDF-1.4\n')
    offsets = [0]
    for number, obj in enumerate(objects, 1):
        offsets.append(len(data))
        data.extend(f'{number} 0 obj\n'.encode() + obj + b'\nendobj\n')
    xref = len(data)
    data.extend(f'xref\n0 {len(offsets)}\n0000000000 65535 f \n'.encode())
    for offset in offsets[1:]:
        data.extend(f'{offset:010d} 00000 n \n'.encode())
    data.extend((f'trailer\n<< /Size {len(offsets)} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n').encode())
    path.write_bytes(data)


class DynamicPageControls(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.docx = self.root / "candidate.docx"
        self.reference = self.root / "reference.pdf"
        self.candidate = self.root / "candidate.pdf"
        docx(self.docx)
        searchable_pdf(self.reference, ["1", "2", "3"])
        searchable_pdf(self.candidate, ["1", "2", "3"])

    def verify(self):
        return verify_page_fields(self.docx, self.reference, self.candidate)

    def assertRejectedWithoutDeductions(self):
        report, reference, native = self.verify()
        self.assertFalse(report["passed"], report)
        self.assertFalse(report["deductions_applied"])
        self.assertEqual(reference, Counter())
        self.assertEqual(native, Counter())

    def test_real_pdf_page_values_replace_only_one_real_docx_cache(self):
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        self.assertEqual(reference, Counter("123"))
        self.assertEqual(native, Counter("1"))
        self.assertEqual([p["value"] for p in report["reference_pages"]], ["1", "2", "3"])
        raw_reference = sum(pdf_counts(self.reference)[0], Counter())
        raw_native = docx_structure(self.docx, [[612, 792]] * 3, True)["native_text_counts"]
        self.assertLess(coverage(raw_reference, raw_native)["coverage"], 0.995)
        self.assertEqual(coverage(raw_reference - reference, raw_native - native)["coverage"], 1)
        self.assertEqual(coverage(raw_reference - reference, raw_native - native)["precision"], 1)

    def test_missing_static_body_digit_is_not_excused_by_dynamic_page_two(self):
        searchable_pdf(self.reference, ["1", "2", "3"], body_texts=["A2", "A", "A"])
        searchable_pdf(self.candidate, ["1", "2", "3"], body_texts=["A", "A", "A"])
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        raw_reference = sum(pdf_counts(self.reference)[0], Counter())
        raw_native = docx_structure(self.docx, [[612, 792]] * 3, True)["native_text_counts"]
        result = coverage(raw_reference - reference, raw_native - native)
        self.assertEqual(result["missing_examples"], {"2": 1})
        self.assertLess(result["coverage"], 0.995)

    def test_wrong_candidate_page_value_is_rejected(self):
        searchable_pdf(self.candidate, ["1", "9", "3"])
        self.assertRejectedWithoutDeductions()

    def test_swapped_page_values_fail_even_when_global_digit_counts_match(self):
        searchable_pdf(self.candidate, ["1", "3", "2"])
        self.assertEqual(sum(pdf_counts(self.reference)[0], Counter()),
                         sum(pdf_counts(self.candidate)[0], Counter()))
        self.assertRejectedWithoutDeductions()

    def test_wrong_reference_page_value_is_rejected(self):
        searchable_pdf(self.reference, ["1", "9", "3"])
        self.assertRejectedWithoutDeductions()

    def test_body_digit_does_not_replace_missing_footer(self):
        searchable_pdf(self.candidate, ["1", "", "3"], body_texts=["A", "A2", "A"])
        self.assertRejectedWithoutDeductions()

    def test_body_frame_digits_at_footer_position_cannot_impersonate_page_field(self):
        # The PDF has matching 1/2/3 glyphs at the footer location, but XML can
        # instead place body text there while the real PAGE fails to render.
        # Spatial PDF evidence alone must not authorize cache subtraction.
        frame = ('<w:p><w:pPr><w:framePr w:x="6000" w:y="15000"/></w:pPr>'
                 '<w:r><w:t>2</w:t></w:r></w:p>')
        docx(self.docx, sections=frame + section())
        self.assertRejectedWithoutDeductions()

    def test_ordinary_flow_table_keeps_static_digit_out_of_page_deduction(self):
        docx(self.docx, sections=ordinary_table("2") + section())
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        self.assertEqual(reference, Counter("123"))
        self.assertEqual(native, Counter("1"))

    def test_positioned_table_cannot_supply_page_looking_footer_digit(self):
        table = ('<w:tbl><w:tblPr><w:tblpPr w:leftFromText="0" w:vertAnchor="page" '
                 'w:tblpY="10000"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>2</w:t></w:r>'
                 '</w:p></w:tc></w:tr></w:tbl>')
        docx(self.docx, sections=table + section())
        self.assertRejectedWithoutDeductions()

    def test_shared_footer_multisection_with_flow_table_and_inline_textbox_is_proved(self):
        first = '<w:p><w:pPr>' + section() + '</w:pPr></w:p>'
        body = ('AAA</w:t></w:r></w:p>' + ordinary_table() + inline_drawing()
                + '<w:p><w:r><w:t>BBB')
        docx(self.docx, body=body, sections=first + section())
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        self.assertEqual(report["binding"]["section_count"], 2)
        self.assertEqual(reference, Counter("123"))
        self.assertEqual(native, Counter("1"))

    def test_centered_section_body_keeps_footer_proof_bound_to_pdf_coordinates(self):
        docx(self.docx, sections=section(extra='<w:vAlign w:val="center"/>'))
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        self.assertTrue(report["deductions_applied"])
        self.assertEqual(reference, Counter("123"))
        self.assertEqual(native, Counter("1"))

    def test_unknown_or_duplicate_vertical_alignment_is_rejected_without_deductions(self):
        docx(self.docx, sections=section(extra='<w:vAlign w:val="distributed"/>'))
        self.assertRejectedWithoutDeductions()
        docx(self.docx, sections=section(extra='<w:vAlign w:val="center"/><w:vAlign w:val="top"/>'))
        self.assertRejectedWithoutDeductions()

    def test_floating_drawing_is_rejected_without_deductions(self):
        anchor = ('<w:p><w:r><w:drawing><wp:anchor><wp:extent cx="914400" cy="457200"/>'
                  '</wp:anchor></w:drawing></w:r></w:p>')
        docx(self.docx, body='AAA</w:t></w:r></w:p>' + anchor + '<w:p><w:r><w:t>BBB', sections=section())
        self.assertRejectedWithoutDeductions()

    def test_textbox_outside_inline_drawing_is_rejected_without_deductions(self):
        textbox = '<w:p><w:txbxContent><w:p><w:r><w:t>2</w:t></w:r></w:p></w:txbxContent></w:p>'
        docx(self.docx, body='AAA</w:t></w:r></w:p>' + textbox + '<w:p><w:r><w:t>BBB', sections=section())
        self.assertRejectedWithoutDeductions()

    def test_body_footnote_reference_prevents_ambiguous_footer_proof(self):
        note = '<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p>'
        docx(self.docx, sections=note + section(), extra_parts={
            "word/footnotes.xml": f'<w:footnotes xmlns:w="{W}"><w:footnote w:id="1"><w:p><w:r><w:t>2</w:t></w:r></w:p></w:footnote></w:footnotes>'})
        self.assertRejectedWithoutDeductions()

    def test_body_endnote_reference_prevents_ambiguous_footer_proof(self):
        note = '<w:p><w:r><w:endnoteReference w:id="1"/></w:r></w:p>'
        docx(self.docx, sections=note + section())
        self.assertRejectedWithoutDeductions()

    def test_body_run_baseline_shift_cannot_supply_footer_digit(self):
        shifted = '<w:p><w:r><w:rPr><w:position w:val="-100"/></w:rPr><w:t>2</w:t></w:r></w:p>'
        docx(self.docx, sections=shifted + section())
        self.assertRejectedWithoutDeductions()

    def test_inherited_default_style_frame_cannot_supply_footer_digit(self):
        styles = (f'<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal">'
                  '<w:basedOn w:val="PositionedBase"/></w:style><w:style w:type="paragraph" w:styleId="PositionedBase">'
                  '<w:pPr><w:framePr w:y="15000"/></w:pPr></w:style></w:styles>')
        docx(self.docx, extra_parts={"word/styles.xml": styles})
        self.assertRejectedWithoutDeductions()

    def test_extra_footer_digit_is_ambiguous_and_rejected(self):
        searchable_pdf(self.candidate, ["1", "22", "3"])
        self.assertRejectedWithoutDeductions()

    def test_moved_footer_is_not_accepted_as_matching_position(self):
        searchable_pdf(self.candidate, ["1", "2", "3"], footer_x_shift=8)
        self.assertRejectedWithoutDeductions()

    def test_moved_vertical_footer_is_rejected(self):
        searchable_pdf(self.candidate, ["1", "2", "3"], footer_y_shift=20)
        self.assertRejectedWithoutDeductions()

    def test_multi_section_number_reset_is_unsupported_without_deductions(self):
        first = '<w:p><w:pPr>' + section() + '</w:pPr></w:p>'
        docx(self.docx, sections=first + section('<w:pgNumType w:start="1"/>'))
        self.assertRejectedWithoutDeductions()

    def test_multi_section_geometry_change_is_unsupported_without_deductions(self):
        first = '<w:p><w:pPr>' + section() + '</w:pPr></w:p>'
        changed = section().replace('w:top="1440"', 'w:top="1200"')
        docx(self.docx, sections=first + changed)
        self.assertRejectedWithoutDeductions()

    def test_second_section_different_footer_is_not_bound_to_every_page(self):
        first = '<w:p><w:pPr>' + section() + '</w:pPr></w:p>'
        docx(self.docx, sections=first + section(relation="rOther"))
        self.assertRejectedWithoutDeductions()

    def test_simple_decimal_page_field_and_explicit_start_are_verified(self):
        simple = '<w:fldSimple w:instr="PAGE &#92;* Arabic"><w:r><w:t>10</w:t></w:r></w:fldSimple>'
        docx(self.docx, footer=simple, sections=section('<w:pgNumType w:fmt="decimal" w:start="10"/>'))
        searchable_pdf(self.reference, ["10", "11", "12"])
        searchable_pdf(self.candidate, ["10", "11", "12"])
        report, reference, native = self.verify()
        self.assertTrue(report["passed"], report)
        self.assertEqual(reference, Counter("101112"))
        self.assertEqual(native, Counter("10"))

    def test_unknown_number_format_is_not_guessed(self):
        docx(self.docx, sections=section('<w:pgNumType w:fmt="lowerRoman"/>'))
        self.assertRejectedWithoutDeductions()

    def test_different_first_page_is_unsupported(self):
        docx(self.docx, sections=section(extra='<w:titlePg/>'))
        self.assertRejectedWithoutDeductions()

    def test_even_odd_footer_settings_are_unsupported(self):
        docx(self.docx, extra_parts={"word/settings.xml": f'<w:settings xmlns:w="{W}"><w:evenAndOddHeaders/></w:settings>'})
        self.assertRejectedWithoutDeductions()

    def test_nonstandard_related_settings_part_cannot_hide_even_odd_footers(self):
        relations = (f'<Relationship Id="rFoot" Type="{R}/footer" Target="footer_plain.xml"/>'
                     f'<Relationship Id="rSettings" Type="{R}/settings" Target="config/settings.xml"/>')
        docx(self.docx, relationship=relations, extra_parts={
            "word/config/settings.xml": f'<w:settings xmlns:w="{W}"><w:evenAndOddHeaders/></w:settings>'})
        self.assertRejectedWithoutDeductions()

    def test_locked_page_field_is_not_treated_as_dynamic(self):
        docx(self.docx, footer=complex_page().replace('w:fldCharType="begin"', 'w:fldCharType="begin" w:fldLock="true"'))
        self.assertRejectedWithoutDeductions()

    def test_field_tokens_inside_run_properties_are_not_valid_page_binding(self):
        docx(self.docx, footer='<w:r><w:rPr>' + complex_page() + '</w:rPr></w:r>')
        self.assertRejectedWithoutDeductions()

    def test_unbound_footer_relationship_is_rejected(self):
        docx(self.docx, relationship="")
        self.assertRejectedWithoutDeductions()

    def test_external_footer_relationship_is_rejected(self):
        relation = f'<Relationship Id="rFoot" Type="{R}/footer" Target="footer_plain.xml" TargetMode="External"/>'
        docx(self.docx, relationship=relation)
        self.assertRejectedWithoutDeductions()

    def test_mixed_static_footer_text_is_not_deducted(self):
        docx(self.docx, footer='<w:r><w:t>Page </w:t></w:r>' + complex_page())
        self.assertRejectedWithoutDeductions()

    def test_incomplete_field_is_rejected(self):
        docx(self.docx, footer=complex_page().replace('<w:r><w:fldChar w:fldCharType="end"/></w:r>', ""))
        self.assertRejectedWithoutDeductions()

    def test_page_field_in_unused_story_prevents_deduction(self):
        docx(self.docx, extra_parts={"word/header1.xml": f'<w:hdr xmlns:w="{W}"><w:p>{complex_page()}</w:p></w:hdr>'})
        self.assertRejectedWithoutDeductions()

    def test_separate_adjacent_fields_cannot_hide_body_page_code(self):
        docx(self.docx, body="AAA" + '</w:t></w:r>' + complex_page("DATE") + complex_page() + '<w:r><w:t>')
        self.assertRejectedWithoutDeductions()

    def test_pdf_page_count_difference_is_rejected(self):
        searchable_pdf(self.candidate, ["1", "2"])
        self.assertRejectedWithoutDeductions()

    def test_no_page_field_preserves_legacy_scope_and_has_no_deductions(self):
        docx(self.docx, footer='<w:r><w:t>1</w:t></w:r>')
        report, reference, native = self.verify()
        self.assertTrue(report["passed"])
        self.assertFalse(report["applicable"])
        self.assertFalse(report["deductions_applied"])
        self.assertEqual(reference, Counter())
        self.assertEqual(native, Counter())

    def test_reference_to_bookmark_named_page_is_not_a_page_number_field(self):
        docx(self.docx, footer=complex_page(' REF PAGE &#92;h '))
        report, reference, native = self.verify()
        self.assertTrue(report["passed"])
        self.assertFalse(report["applicable"])
        self.assertEqual(reference, Counter())
        self.assertEqual(native, Counter())

    def test_unsupported_page_code_switch_is_detected_and_not_deducted(self):
        docx(self.docx, footer=complex_page('PAGE&#92;*Roman'))
        self.assertRejectedWithoutDeductions()


class VerifierEntryControls(unittest.TestCase):
    """Exercise the production CLI, renderer, report and combined verdict."""

    def setUp(self):
        self.pdftoppm = os.environ.get("PDFTOPPM") or shutil.which("pdftoppm")
        if not self.pdftoppm:
            self.skipTest("pdftoppm is required for production verifier entry controls")
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.docx = self.root / "candidate.docx"
        self.reference = self.root / "reference.pdf"
        self.candidate = self.root / "candidate.pdf"
        docx(self.docx)
        searchable_pdf(self.reference, ["1", "2", "3"])
        searchable_pdf(self.candidate, ["1", "2", "3"])

    def run_verifier(self):
        report = self.root / "acceptance.json"
        result = subprocess.run([sys.executable, str(Path(__file__).resolve().parents[1] / "verify_pdf_replica.py"),
                                 str(self.reference), str(self.docx), str(self.candidate),
                                 "--native-semantic-text", "--pdftoppm", self.pdftoppm, "--dpi", "72",
                                 "--work-dir", str(self.root / "comparison"), "--report", str(report)],
                                capture_output=True, text=True, check=False)
        self.assertTrue(report.exists(), result.stderr + result.stdout)
        return result.returncode, json.loads(report.read_text())

    def test_native_entry_passes_verified_dynamic_page_without_changing_thresholds(self):
        status, report = self.run_verifier()
        self.assertEqual(status, 0, report["failures"])
        self.assertTrue(report["passed"])
        self.assertTrue(report["checks"]["dynamic_page_fields"]["passed"])
        self.assertTrue(report["checks"]["dynamic_page_fields"]["deductions_applied"])
        self.assertLess(report["native_text_unadjusted"]["coverage"], 0.995)
        self.assertEqual(report["native_text"]["coverage"], 1)
        self.assertEqual(report["thresholds"]["min_text_coverage"], 0.995)
        self.assertEqual(report["thresholds"]["min_text_precision"], 0.995)
        self.assertEqual(report["thresholds"]["min_page_ink_f1"], 0.90)
        self.assertEqual(report["thresholds"]["min_mean_ink_f1"], 0.95)

    def test_native_entry_still_rejects_missing_static_body_digit(self):
        searchable_pdf(self.reference, ["1", "2", "3"], body_texts=["A2", "A", "A"])
        searchable_pdf(self.candidate, ["1", "2", "3"], body_texts=["A2", "A", "A"])
        status, report = self.run_verifier()
        self.assertEqual(status, 1)
        self.assertFalse(report["passed"])
        self.assertTrue(report["checks"]["dynamic_page_fields"]["passed"])
        self.assertEqual(report["native_text"]["missing_examples"], {"2": 1})
        self.assertIn("DOCX native text is incomplete", report["failures"])

    def test_native_entry_rejects_swapped_real_pdf_page_values(self):
        searchable_pdf(self.candidate, ["1", "3", "2"])
        status, report = self.run_verifier()
        self.assertEqual(status, 1)
        self.assertFalse(report["passed"])
        field = report["checks"]["dynamic_page_fields"]
        self.assertFalse(field["passed"])
        self.assertFalse(field["deductions_applied"])
        self.assertIn("page 2", " ".join(field["failures"]))
        self.assertEqual(report["native_text"], report["native_text_unadjusted"])

    def test_multisection_page_proof_does_not_relax_other_acceptance_gates(self):
        first = '<w:p><w:pPr>' + section() + '</w:pPr></w:p>'
        docx(self.docx, body="AAA23", sections=first + section())
        status, report = self.run_verifier()
        self.assertEqual(status, 1)
        for key in ["visual_layout", "structure"]:
            self.assertTrue(report["checks"][key]["passed"], (key, report["failures"]))
        field = report["checks"]["dynamic_page_fields"]
        self.assertTrue(field["passed"])
        self.assertTrue(field["deductions_applied"])
        self.assertFalse(report["passed"])
        self.assertFalse(report["checks"]["searchable_text"]["passed"])
        self.assertNotEqual(report["native_text"], report["native_text_unadjusted"])
        self.assertEqual(report["thresholds"]["min_text_coverage"], 0.995)
        self.assertEqual(report["thresholds"]["min_text_precision"], 0.995)

    def test_no_page_field_uses_raw_native_text_and_does_not_invent_proof(self):
        docx(self.docx, body="A", footer='<w:r><w:t>1</w:t></w:r>')
        searchable_pdf(self.reference, ["1"])
        searchable_pdf(self.candidate, ["1"])
        status, report = self.run_verifier()
        self.assertEqual(status, 0, report["failures"])
        self.assertFalse(report["checks"]["dynamic_page_fields"]["applicable"])
        self.assertFalse(report["checks"]["dynamic_page_fields"]["deductions_applied"])
        self.assertEqual(report["native_text"], report["native_text_unadjusted"])


if __name__ == "__main__":
    unittest.main()
