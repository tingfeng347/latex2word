"""Tests for loss/fallback/review accounting using actual PDF and DOCX files."""

import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

from pypdf import PdfWriter
from pypdf.generic import DictionaryObject, NameObject, DecodedStreamObject

from blind_metrics import aggregate_cases, summarize_conversion


W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
M = "http://schemas.openxmlformats.org/officeDocument/2006/math"


class BlindMetricsTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.report = self.root / "report.json"
        self.docx = self.root / "out.docx"
        self.reference = self.root / "reference.pdf"
        self.write_report()
        self.write_docx("abc")

    def write_report(self, omml=0, image=0, raw=0, entries=None):
        self.report.write_text(json.dumps({
            "coverage": {"math_total": omml + image + raw, "math_omml": omml,
                         "math_image": image, "math_raw": raw},
            "constructs": {}, "entries": entries or [],
        }))

    def write_docx(self, text, math="", note=None):
        with zipfile.ZipFile(self.docx, "w") as archive:
            archive.writestr("word/document.xml", (
                f'<w:document xmlns:w="{W}" xmlns:m="{M}"><w:body><w:p>'
                f'<w:r><w:t>{text}</w:t></w:r>'
                + (f'<m:oMath><m:r><m:t>{math}</m:t></m:r></m:oMath>' if math else "")
                + '<w:fldSimple w:instr="PAGE"/>'
                + '</w:p><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>'
                + '<w:sectPr/></w:body></w:document>'
            ))
            if note is not None:
                archive.writestr("word/footnotes.xml",
                    f'<w:footnotes xmlns:w="{W}"><w:footnote w:id="1"><w:p><w:r><w:t>{note}</w:t></w:r></w:p></w:footnote></w:footnotes>')
            archive.writestr("word/comments.xml",
                f'<w:comments xmlns:w="{W}"><w:comment><w:p><w:r><w:t>NOT VISIBLE BODY TEXT</w:t></w:r></w:p></w:comment></w:comments>')
            archive.writestr("word/media/image1.png", b"test image bytes")

    def write_pdf(self, text):
        writer = PdfWriter()
        page = writer.add_blank_page(width=612, height=792)
        font = DictionaryObject({
            NameObject("/Type"): NameObject("/Font"),
            NameObject("/Subtype"): NameObject("/Type1"),
            NameObject("/BaseFont"): NameObject("/Helvetica"),
        })
        page[NameObject("/Resources")] = DictionaryObject({
            NameObject("/Font"): DictionaryObject({NameObject("/F1"): writer._add_object(font)})
        })
        stream = DecodedStreamObject()
        stream.set_data(f"BT /F1 12 Tf 72 720 Td ({text}) Tj ET".encode("ascii"))
        page[NameObject("/Contents")] = writer._add_object(stream)
        with self.reference.open("wb") as target:
            writer.write(target)

    def test_omml_and_footnotes_are_native_text_but_comments_are_not(self):
        self.write_report(omml=1)
        self.write_docx("ABC", math="x2", note="note")
        self.write_pdf("ABCx2note")
        result = summarize_conversion(self.report, self.docx, self.reference)
        self.assertEqual(result["docx"]["omml_equations"], 1)
        self.assertEqual(result["docx"]["math_text_characters"], 2)
        self.assertEqual(result["docx"]["word_text_characters"], 7)
        self.assertEqual(result["docx"]["native_tables"], 1)
        self.assertEqual(result["docx"]["embedded_media"], 1)
        self.assertEqual(result["reference_text_diagnostic"]["coverage"], 1.0)
        self.assertEqual(result["reference_text_diagnostic"]["precision"], 1.0)
        self.assertFalse(result["reference_text_diagnostic"]["certifies_reading_order_or_semantics"])
        self.assertEqual(result["inputs"]["docx"]["sha256"], hashlib.sha256(self.docx.read_bytes()).hexdigest())

    def test_missing_and_extra_characters_cannot_cancel_each_other(self):
        self.write_docx("aabb")
        self.write_pdf("abc")
        result = summarize_conversion(self.report, self.docx, self.reference)["reference_text_diagnostic"]
        self.assertEqual(result["missing_characters"], 1)
        self.assertEqual(result["extra_characters"], 2)
        self.assertAlmostEqual(result["coverage"], 2 / 3)
        self.assertEqual(result["precision"], 0.5)

    def test_image_and_raw_math_remain_degradations_despite_valid_docx(self):
        self.write_report(omml=2, image=1, raw=1, entries=[
            {"severity": "warning", "construct": "macro", "message": "unknown macro: treated as raw LaTeX"},
            {"severity": "info", "construct": "figure", "message": "rendered TikZ figure to an image"},
            {"severity": "info", "construct": "includegraphics", "message": "rasterised pdf -> png: figure.pdf"},
        ])
        conversion = summarize_conversion(self.report, self.docx)["conversion"]
        self.assertEqual(conversion["coverage"]["math_fallback_rate"], 0.5)
        self.assertEqual(conversion["coverage"]["math_native_rate"], 0.5)
        self.assertEqual(conversion["entry_counts"]["warning"], 1)
        self.assertEqual(conversion["reported_degradations"]["entry_count"], 3)
        self.assertIsNone(conversion["source_construct_loss_rate"])

    def test_absent_math_and_absent_reference_are_unknown_not_perfect(self):
        result = summarize_conversion(self.report, self.docx)
        self.assertIsNone(result["conversion"]["coverage"]["math_native_rate"])
        self.assertIsNone(result["conversion"]["coverage"]["math_fallback_rate"])
        self.assertIsNone(result["reference_text_diagnostic"])

    def test_explicit_margin_placement_degradation_is_counted_and_retained(self):
        warning = {"severity": "warning", "construct": "sidenote",
                   "message": "margin note placement degraded to a page-bottom footnote; note text is preserved"}
        self.write_report(entries=[warning, {"severity": "info",
            "construct": "footnote", "message": "native footnote text preserved"}])
        conversion = summarize_conversion(self.report, self.docx)["conversion"]
        self.assertEqual(conversion["reported_degradations"]["entry_count"], 1)
        self.assertEqual(conversion["reported_degradations"]["entries"],
                         [{"entry_index": 0, **warning}])
        self.assertEqual(conversion["warnings"], [warning])
        self.assertIsNone(conversion["source_construct_loss_rate"])

    def test_invalid_or_incomplete_coverage_raises_instead_of_zero_loss(self):
        self.report.write_text(json.dumps({"coverage": {"math_total": 2, "math_omml": 1, "math_image": 0, "math_raw": 0}, "entries": []}))
        with self.assertRaisesRegex(ValueError, "does not equal"):
            summarize_conversion(self.report, self.docx)
        self.report.write_text(json.dumps({"coverage": {}, "entries": []}))
        with self.assertRaisesRegex(ValueError, "non-negative integer"):
            summarize_conversion(self.report, self.docx)

    def test_bad_docx_and_missing_report_are_explicit_errors(self):
        self.docx.write_bytes(b"not a zip")
        with self.assertRaises(zipfile.BadZipFile):
            summarize_conversion(self.report, self.docx)
        self.report.unlink()
        with self.assertRaises(FileNotFoundError):
            summarize_conversion(self.report, self.docx)

    def test_failure_stays_in_all_document_denominators(self):
        cases = [
            {"stages": {"convert": {"status": "passed"}, "export": {"status": "passed"}},
             "acceptance": {"passed": True},
             "manual_review": {"status": "reviewed", "repair_needed": False, "minutes": 0, "reviewer": "reviewer-a"}},
            {"stages": {"convert": {"status": "failed"}},
             "manual_review": {"status": "reviewed", "repair_needed": True, "minutes": 7, "reviewer": "reviewer-b"}},
            {"stages": {"convert": {"status": "failed"}},
             "manual_review": {"status": "unreviewed", "repair_needed": None}},
        ]
        result = aggregate_cases(cases)
        self.assertEqual(result["documents_total"], 3)
        self.assertEqual(result["stage_counts"]["convert"]["failed"], 2)
        self.assertEqual(result["stage_counts"]["export"]["not_run"], 2)
        self.assertEqual(result["machine_acceptance"]["unknown"], 2)
        self.assertAlmostEqual(result["machine_acceptance"]["passed_rate_all_documents"], 1 / 3)
        manual = result["manual_review"]
        self.assertEqual(manual["repair_rate_reviewed_only"], 0.5)
        self.assertAlmostEqual(manual["repair_rate_all_documents_lower_bound"], 1 / 3)
        self.assertAlmostEqual(manual["repair_rate_all_documents_upper_bound"], 2 / 3)
        self.assertEqual(manual["recorded_repair_minutes_total"], 7)
        self.assertEqual(result["machine_passed_and_reviewed_no_repair"], 1)

    def test_unreviewed_or_missing_reviewer_is_unknown_not_zero_repair(self):
        result = aggregate_cases([
            {"manual_review": {"status": "unreviewed", "repair_needed": False}},
            {"manual_review": {"status": "reviewed", "repair_needed": False, "reviewer": ""}},
        ])
        manual = result["manual_review"]
        self.assertEqual(manual["reviewed_conclusive"], 0)
        self.assertIsNone(manual["repair_rate_reviewed_only"])
        self.assertEqual(manual["repair_rate_all_documents_lower_bound"], 0.0)
        self.assertEqual(manual["repair_rate_all_documents_upper_bound"], 1.0)

    def test_machine_pass_with_unknown_review_is_not_final_product_pass(self):
        result = aggregate_cases([{
            "acceptance": {"machine_passed": True, "passed": None},
            "manual_review": {"status": "unreviewed", "repair_needed": None},
        }])
        self.assertEqual(result["machine_acceptance"]["passed"], 1)
        self.assertEqual(result["machine_acceptance"]["unknown"], 0)
        self.assertEqual(result["final_product_acceptance"]["passed"], 0)
        self.assertEqual(result["final_product_acceptance"]["unknown"], 1)
        self.assertEqual(result["machine_passed_and_reviewed_no_repair"], 0)

    def test_human_no_repair_cannot_override_machine_failure(self):
        result = aggregate_cases([{
            "acceptance": {"machine_passed": False, "passed": False},
            "manual_review": {"status": "reviewed", "repair_needed": False,
                              "reviewer": "reviewer-a", "minutes": 0},
        }])
        self.assertEqual(result["machine_acceptance"]["failed"], 1)
        self.assertEqual(result["final_product_acceptance"]["failed"], 1)
        self.assertEqual(result["manual_review"]["repair_not_needed"], 1)
        self.assertEqual(result["machine_passed_and_reviewed_no_repair"], 0)

    def test_explicit_unknown_machine_status_does_not_inherit_final_failure(self):
        result = aggregate_cases([{"acceptance": {"machine_passed": None, "passed": False}}])
        self.assertEqual(result["machine_acceptance"]["unknown"], 1)
        self.assertEqual(result["final_product_acceptance"]["failed"], 1)

    def test_legacy_acceptance_still_provides_machine_result(self):
        result = aggregate_cases([
            {"acceptance": {"passed": True}},
            {"verification": {"passed": False}},
        ])
        self.assertEqual(result["machine_acceptance"]["passed"], 1)
        self.assertEqual(result["machine_acceptance"]["failed"], 1)
        self.assertEqual(result["final_product_acceptance"]["passed"], 1)
        self.assertEqual(result["final_product_acceptance"]["unknown"], 1)

    def test_missing_metrics_are_not_implicitly_zero_fallback(self):
        self.write_report(omml=1, image=1)
        metrics = summarize_conversion(self.report, self.docx)
        result = aggregate_cases([{"metrics": metrics}, {"stages": {"convert": "failed"}}])
        self.assertEqual(result["reported_math"]["documents_with_metrics"], 1)
        self.assertEqual(result["reported_math"]["documents_without_metrics"], 1)
        self.assertEqual(result["reported_math"]["fallback_rate_recognized_math"], 0.5)
        self.assertFalse(result["certifies_general_conversion_reliability"])

    def test_batch_character_deficits_are_weighted_and_failed_cases_remain_unknown(self):
        self.write_docx("aabb")
        self.write_pdf("abc")
        first = summarize_conversion(self.report, self.docx, self.reference)
        self.write_docx("x" * 90)
        self.write_pdf("x" * 100)
        second = summarize_conversion(self.report, self.docx, self.reference)
        result = aggregate_cases([
            {"metrics": first}, {"metrics": second},
            {"stages": {"convert": "failed"}},
        ])["reference_text_diagnostic"]
        self.assertEqual(result["kind"], "normalized_character_multiset_only")
        self.assertEqual(result["documents_known"], 2)
        self.assertEqual(result["documents_unknown"], 1)
        self.assertAlmostEqual(result["known_document_rate_all_documents"], 2 / 3)
        self.assertEqual(result["reference_characters_known_documents"], 103)
        self.assertEqual(result["candidate_characters_known_documents"], 94)
        self.assertEqual(result["missing_characters_known_documents"], 11)
        self.assertEqual(result["extra_characters_known_documents"], 2)
        self.assertAlmostEqual(result["weighted_missing_rate_reference_characters"], 11 / 103)
        self.assertAlmostEqual(result["weighted_extra_rate_candidate_characters"], 2 / 94)
        self.assertEqual(result["documents_with_character_deficit"], 2)
        self.assertEqual(result["documents_with_extra_characters"], 1)
        self.assertIsNone(result["source_construct_loss_rate"])
        self.assertFalse(result["certifies_reading_order_or_semantics"])

    def test_missing_or_invalid_character_diagnostics_are_not_zero_loss(self):
        valid = {"kind": "normalized_character_multiset_only",
                 "reference_characters": 3, "candidate_characters": 3,
                 "missing_characters": 0, "extra_characters": 0}
        invalid = [None, {}, {**valid, "kind": "other"},
                   {**valid, "missing_characters": -1},
                   {**valid, "missing_characters": True},
                   {**valid, "missing_characters": 0.5},
                   {**valid, "missing_characters": 4},
                   {**valid, "missing_characters": 1}]
        result = aggregate_cases([
            {"metrics": {"reference_text_diagnostic": diagnostic}}
            for diagnostic in invalid
        ])["reference_text_diagnostic"]
        self.assertEqual(result["documents_known"], 0)
        self.assertEqual(result["documents_unknown"], len(invalid))
        self.assertIsNone(result["weighted_missing_rate_reference_characters"])
        self.assertIsNone(result["weighted_extra_rate_candidate_characters"])

    def test_empty_character_diagnostics_have_known_documents_but_unknown_rates(self):
        result = aggregate_cases([{"metrics": {"reference_text_diagnostic": {
            "kind": "normalized_character_multiset_only",
            "reference_characters": 0, "candidate_characters": 0,
            "missing_characters": 0, "extra_characters": 0,
        }}}])["reference_text_diagnostic"]
        self.assertEqual(result["documents_known"], 1)
        self.assertEqual(result["documents_unknown"], 0)
        self.assertIsNone(result["weighted_missing_rate_reference_characters"])
        self.assertIsNone(result["weighted_extra_rate_candidate_characters"])

    def test_invalid_repair_durations_do_not_become_measured_time(self):
        result = aggregate_cases([
            {"manual_review": {"status": "reviewed", "repair_needed": True,
                               "reviewer": "reviewer-a", "minutes": value}}
            for value in (-1, True, float("nan"), float("inf"))
        ])
        self.assertEqual(result["manual_review"]["reviewed_conclusive"], 4)
        self.assertEqual(result["manual_review"]["documents_with_recorded_minutes"], 0)
        self.assertIsNone(result["manual_review"]["recorded_repair_minutes_total"])

    def test_empty_corpus_has_no_success_or_repair_rate(self):
        result = aggregate_cases([])
        self.assertIsNone(result["machine_acceptance"]["passed_rate_all_documents"])
        self.assertIsNone(result["manual_review"]["repair_rate_reviewed_only"])
        self.assertIsNone(result["manual_review"]["repair_rate_all_documents_lower_bound"])
        self.assertIsNone(result["manual_review"]["repair_rate_all_documents_upper_bound"])
        self.assertIsNone(result["reference_text_diagnostic"]["known_document_rate_all_documents"])


if __name__ == "__main__":
    unittest.main()
