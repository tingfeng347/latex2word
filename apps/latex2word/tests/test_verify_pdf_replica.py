"""Positive and negative controls for the artifact acceptance gate."""

from collections import Counter
from pathlib import Path
import tempfile
import unittest
import zipfile

from PIL import Image, ImageDraw

from verify_pdf_replica import coverage, docx_structure, image_metrics, normalized


WORD_NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
MATH_NS = "http://schemas.openxmlformats.org/officeDocument/2006/math"


def write_docx_parts(path, parts):
    """Exercise the actual ZIP/XML reader rather than mocking its result."""
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, xml in parts.items():
            archive.writestr(name, xml)


def story(root, content):
    return f'<w:{root} xmlns:w="{WORD_NS}" xmlns:m="{MATH_NS}">{content}</w:{root}>'


class ReplicaGateControls(unittest.TestCase):
    def test_native_gate_rejects_missing_field_and_hyperlink_bookmarks(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "broken-refs.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document",
                    '<w:body><w:p><w:fldSimple w:instr=" REF missing_section &#92;h ">'
                    '<w:r><w:t>1</w:t></w:r></w:fldSimple>'
                    '<w:hyperlink w:anchor="missing_figure"><w:r><w:t>figure</w:t>'
                    '</w:r></w:hyperlink></w:p></w:body>'),
            })
            result = docx_structure(path, [[612, 792]], native_semantic_text=True)
            refs = result["cross_references"]
            self.assertFalse(refs["passed"])
            self.assertEqual({item["target"] for item in refs["missing_targets"]},
                             {"missing_section", "missing_figure"})

    def test_crossref_gate_reads_split_nested_fields_and_auxiliary_stories(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "nested-refs.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document",
                    '<w:body><w:p><w:bookmarkStart w:id="1" w:name="target"/>'
                    '<w:r><w:t>body</w:t></w:r><w:bookmarkEnd w:id="1"/>'
                    '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                    '<w:r><w:instrText> IF </w:instrText></w:r>'
                    '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                    '<w:r><w:instrText> PAGE</w:instrText></w:r>'
                    '<w:r><w:instrText>REF &quot;target&quot; &#92;h </w:instrText></w:r>'
                    '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                    '<w:r><w:t>2</w:t></w:r>'
                    '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
                    '<w:r><w:instrText> = 2 &quot;yes&quot; &quot;no&quot; </w:instrText></w:r>'
                    '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                    '<w:r><w:t>yes</w:t></w:r>'
                    '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
                    '</w:p></w:body>'),
                "word/footnotes.xml": story("footnotes",
                    '<w:footnote w:id="1"><w:p><w:fldSimple w:instr="NOTEREF missing_note">'
                    '<w:r><w:t>3</w:t></w:r></w:fldSimple></w:p></w:footnote>'),
            })
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertEqual(refs["references_total"], 2)
            self.assertEqual([item["target"] for item in refs["missing_targets"]], ["missing_note"])
            self.assertEqual(refs["malformed_fields"], [])

    def test_crossref_gate_rejects_duplicate_names_and_incomplete_bookmarks(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "ambiguous.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document",
                    '<w:body><w:p><w:bookmarkStart w:id="1" w:name="target"/>'
                    '<w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="2" w:name="target"/>'
                    '<w:bookmarkEnd w:id="2"/><w:bookmarkStart w:id="3" w:name="unclosed"/>'
                    '<w:fldSimple w:instr="REF target"><w:r><w:t>1</w:t></w:r></w:fldSimple>'
                    '</w:p></w:body>'),
            })
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertFalse(refs["passed"])
            self.assertEqual(refs["duplicate_bookmark_names"], ["target"])
            self.assertEqual(refs["ambiguous_targets"][0]["target"], "target")
            self.assertTrue(refs["malformed_bookmarks"])

    def test_crossref_gate_preserves_valid_links_and_ignores_external_anchors(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "valid.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document",
                    '<w:body><w:p><w:bookmarkStart w:id="1" w:name="target"/>'
                    '<w:r><w:t>1</w:t></w:r><w:bookmarkEnd w:id="1"/>'
                    '<w:fldSimple w:instr="REF target &#92;h"><w:r><w:t>1</w:t></w:r></w:fldSimple>'
                    '<w:fldSimple w:instr="HYPERLINK &#92;l &quot;target&quot;">'
                    '<w:r><w:t>1</w:t></w:r></w:fldSimple>'
                    '<w:fldSimple w:instr="HYPERLINK &quot;other.docx&quot; &#92;l &quot;elsewhere&quot;">'
                    '<w:r><w:t>external</w:t></w:r></w:fldSimple>'
                    '<w:hyperlink w:anchor="target"><w:r><w:t>1</w:t></w:r></w:hyperlink>'
                    '</w:p></w:body>'),
            })
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertTrue(refs["passed"])
            self.assertEqual(refs["references_total"], 3)
            self.assertEqual(refs["skipped_external_hyperlinks"], 1)

    def test_native_text_includes_omml_and_all_document_stories(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "stories.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document",
                    '<w:body><w:p><w:r><w:t>body</w:t></w:r>'
                    '<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>'
                    '<w:r><w:instrText>ignored instruction</w:instrText></w:r>'
                    '<w:pPr><w:framePr/></w:pPr></w:p><w:tbl/><w:sectPr/></w:body>'),
                "word/footnotes.xml": story("footnotes",
                    '<w:footnote w:id="1"><w:p><w:r><w:t>foot</w:t></w:r>'
                    '<m:oMath><m:r><m:t>f</m:t></m:r></m:oMath></w:p></w:footnote>'),
                "word/endnotes.xml": story("endnotes",
                    '<w:endnote w:id="1"><w:p><w:r><w:t>end</w:t></w:r>'
                    '</w:p></w:endnote>'),
                "word/header1.xml": story("hdr",
                    '<w:p><w:r><w:t>head</w:t></w:r>'
                    '<m:oMath><m:r><m:t>h</m:t></m:r></m:oMath>'
                    '<w:pPr><w:framePr/></w:pPr></w:p><w:tbl/>'),
                "word/footer2.xml": story("ftr",
                    '<w:p><w:r><w:t>tail</w:t></w:r>'
                    '<m:oMath><m:r><m:t>t</m:t></m:r></m:oMath></w:p>'),
                "word/comments.xml": story("comments",
                    '<w:comment w:id="0"><w:p><w:r><w:t>ignored comment</w:t>'
                    '</w:r></w:p></w:comment>'),
            })
            # Preserve the positioned verifier's historical default counts.
            legacy = docx_structure(path, [[612, 792]])
            self.assertEqual(legacy["native_text_counts"], Counter("body"))
            self.assertEqual(legacy["native_text_characters"], 4)
            self.assertNotIn("m:t", legacy["text_scope"])
            result = docx_structure(path, [[612, 792]], native_semantic_text=True)
            expected = Counter("bodyxfootfendheadhtailt")
            self.assertEqual(result["native_text_counts"], expected)
            self.assertEqual(result["native_text_characters"], sum(expected.values()))
            self.assertEqual(coverage(expected, result["native_text_counts"])["coverage"], 1.0)
            self.assertIn("m:t", result["text_scope"])
            self.assertIn("footnotes", result["text_scope"])
            self.assertIn("headers", result["text_scope"])
            # Auxiliary story objects must not alter body structural gates.
            self.assertEqual(result["sections"], 1)
            self.assertEqual(result["native_tables"], 1)
            self.assertEqual(result["omml_equations"], 1)
            self.assertEqual(result["positioned_objects_by_section"], [1])

    def test_dynamic_simple_field_cannot_be_silently_removed_from_ref_target(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "dynamic.docx"
            write_docx_parts(path, {"word/document.xml": story("document",
                '<w:body><w:p><w:bookmarkStart w:id="1" w:name="target"/>'
                '<w:bookmarkEnd w:id="1"/>'
                '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                '<w:r><w:instrText>REF tar</w:instrText></w:r>'
                '<w:fldSimple w:instr="IF 1 = 1 &quot;missing&quot; &quot;get&quot;">'
                '<w:r><w:t>missing</w:t></w:r></w:fldSimple>'
                '<w:r><w:instrText>get</w:instrText></w:r>'
                '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                '<w:r><w:t>cached</w:t></w:r>'
                '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
                '</w:p></w:body>')})
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertFalse(refs["passed"])
            self.assertTrue(refs["unresolved_fields"])

    def test_external_hyperlink_address_after_switches_stays_out_of_local_scope(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "external.docx"
            write_docx_parts(path, {"word/document.xml": story("document",
                '<w:body><w:p><w:fldSimple w:instr="HYPERLINK &#92;t &quot;_blank&quot; '
                '&quot;https://example.com&quot; &#92;l &quot;remote_fragment&quot;">'
                '<w:r><w:t>external</w:t></w:r></w:fldSimple></w:p></w:body>')})
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertTrue(refs["passed"])
            self.assertEqual(refs["references_total"], 0)
            self.assertEqual(refs["skipped_external_hyperlinks"], 1)

    def test_docx_xml_does_not_resolve_external_entities(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            external = directory / "external.txt"
            external.write_text("EXTERNAL_CONTENT_MUST_NOT_BE_READ", encoding="utf-8")
            path = directory / "entity.docx"
            document = (
                f'<!DOCTYPE w:document [<!ENTITY external SYSTEM "{external.as_uri()}">]>'
                + story("document", '<w:body><w:p><w:r><w:t>A&external;B</w:t>'
                        '</w:r></w:p><w:sectPr/></w:body>')
            )
            write_docx_parts(path, {"word/document.xml": document})
            result = docx_structure(path, [[612, 792]])
            self.assertEqual(result["native_text_counts"], Counter("AB"))

    def test_crossrefs_discover_related_stories_with_nonstandard_part_names(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "related.docx"
            write_docx_parts(path, {
                "word/document.xml": story("document", '<w:body><w:p>'
                    '<w:fldSimple w:instr="REF custom_head"><w:r><w:t>header</w:t>'
                    '</w:r></w:fldSimple></w:p></w:body>'),
                "word/_rels/document.xml.rels":
                    '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                    '<Relationship Id="rIdHeader" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" '
                    'Target="headers/custom.xml"/></Relationships>',
                "word/headers/custom.xml": story("hdr", '<w:p>'
                    '<w:bookmarkStart w:id="1" w:name="custom_head"/><w:r><w:t>header</w:t></w:r>'
                    '<w:bookmarkEnd w:id="1"/><w:fldSimple w:instr="REF missing_from_header">'
                    '<w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>'),
            })
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertEqual([r["target"] for r in refs["missing_targets"]], ["missing_from_header"])
            self.assertIn("word/headers/custom.xml", refs["parts"])

    def test_unclosed_reference_quotes_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "quoted.docx"
            write_docx_parts(path, {"word/document.xml": story("document", '<w:body><w:p>'
                '<w:bookmarkStart w:id="1" w:name="target"/><w:bookmarkEnd w:id="1"/>'
                '<w:fldSimple w:instr="REF target &#92;d &quot;unterminated">'
                '<w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:body>')})
            refs = docx_structure(path, [[612, 792]], native_semantic_text=True)["cross_references"]
            self.assertFalse(refs["passed"])
            self.assertTrue(refs["malformed_fields"])

    def test_ligatures_and_math_alphabets_normalize_without_cid_leakage(self):
        self.assertEqual(normalized("ﬁ 𝑥 (cid:13)\u200b"), "fix")

    def test_missing_text_is_detected_despite_duplicate_other_characters(self):
        result = coverage(Counter("abc"), Counter("aabb"))
        self.assertEqual(result["missing_characters"], 1)
        self.assertEqual(result["extra_characters"], 2)
        self.assertAlmostEqual(result["coverage"], 2 / 3)
        self.assertAlmostEqual(result["precision"], 0.5)

    def test_extra_text_cannot_hide_behind_complete_coverage(self):
        result = coverage(Counter("abc"), Counter("abcCORRUPTED"))
        self.assertEqual(result["coverage"], 1.0)
        self.assertLess(result["precision"], 0.995)

    def test_identical_pages_pass_and_removed_content_fails(self):
        with tempfile.TemporaryDirectory() as temporary:
            reference = Path(temporary) / "reference.png"
            candidate = Path(temporary) / "candidate.png"
            page = Image.new("RGB", (200, 200), "white")
            ImageDraw.Draw(page).rectangle((30, 30, 170, 170), fill="black")
            page.save(reference)
            page.save(candidate)
            self.assertEqual(image_metrics(reference, candidate, 2)["ink_f1"], 1.0)
            Image.new("RGB", (200, 200), "white").save(candidate)
            self.assertEqual(image_metrics(reference, candidate, 2)["ink_f1"], 0.0)

    def test_wrong_page_size_cannot_pass_by_resizing(self):
        with tempfile.TemporaryDirectory() as temporary:
            reference = Path(temporary) / "reference.png"
            candidate = Path(temporary) / "candidate.png"
            Image.new("RGB", (200, 200), "white").save(reference)
            Image.new("RGB", (210, 200), "white").save(candidate)
            self.assertFalse(image_metrics(reference, candidate, 2)["dimensions_match"])

    def test_background_color_gate_ignores_shifted_text_but_catches_removed_fills(self):
        with tempfile.TemporaryDirectory() as temporary:
            reference = Path(temporary) / "reference.png"
            candidate = Path(temporary) / "candidate.png"
            page = Image.new("RGB", (200, 100), "orange")
            ImageDraw.Draw(page).text((40, 40), "123.456", fill="black")
            page.save(reference)
            moved = Image.new("RGB", page.size, "orange")
            ImageDraw.Draw(moved).text((42, 40), "123.456", fill="black")
            moved.save(candidate)
            metrics = image_metrics(reference, candidate, 2)
            self.assertLess(metrics["chromatic_background_mean_absolute_error"], 0.03)
            self.assertGreater(metrics["chromatic_background_sample_fraction"], 0.2)
            Image.new("RGB", page.size, "white").save(candidate)
            self.assertGreater(image_metrics(reference, candidate, 2)["chromatic_background_mean_absolute_error"], 0.03)
            Image.new("RGB", page.size, "black").save(candidate)
            metrics = image_metrics(reference, candidate, 2)
            self.assertIsNone(metrics["chromatic_background_mean_absolute_error"])
            self.assertEqual(metrics["chromatic_background_sample_fraction"], 0)


if __name__ == "__main__":
    unittest.main()
