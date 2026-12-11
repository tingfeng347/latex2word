"""Only embedded-font subset identifiers may vary in the layout guard."""
from pathlib import Path
import tempfile
import unittest

from pypdf import PdfWriter
from pypdf.generic import (ArrayObject, DecodedStreamObject, DictionaryObject,
                           NameObject, NumberObject)

import resolved_layout


class EmbeddedSubsetTests(unittest.TestCase):
    def write(self, path, prefix, *, family="Helvetica", program=b"same font program",
              glyph=b"0041", width=600, embedded=True, type0=False, identity="Identity-H"):
        writer = PdfWriter()
        page = writer.add_blank_page(width=612, height=792)
        font_name = "/" + prefix + "+" + family
        descriptor = DictionaryObject({NameObject("/Type"): NameObject("/FontDescriptor"),
            NameObject("/FontName"): NameObject(font_name)})
        if embedded:
            file = DecodedStreamObject()
            file.set_data(program)
            descriptor[NameObject("/FontFile2")] = writer._add_object(file)
        cmap = DecodedStreamObject()
        cmap.set_data(("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n"
            + "/CMapName " + font_name + "-UTF16 def\n"
            + "/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n"
            + "1 beginbfchar\n<41> <" + glyph.decode() + ">\nendbfchar\n"
            + "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n").encode())
        font = DictionaryObject({NameObject("/Type"): NameObject("/Font"),
            NameObject("/Subtype"): NameObject("/TrueType"),
            NameObject("/BaseFont"): NameObject(font_name),
            NameObject("/FontDescriptor"): writer._add_object(descriptor),
            NameObject("/FirstChar"): NumberObject(65), NameObject("/LastChar"): NumberObject(65),
            NameObject("/Widths"): ArrayObject([NumberObject(width)]),
            NameObject("/ToUnicode"): writer._add_object(cmap)})
        if type0:
            font[NameObject("/Subtype")] = NameObject("/CIDFontType2")
            font = DictionaryObject({NameObject("/Type"): NameObject("/Font"),
                NameObject("/Subtype"): NameObject("/Type0"),
                NameObject("/BaseFont"): NameObject(font_name + "-" + identity),
                NameObject("/Encoding"): NameObject("/" + identity),
                NameObject("/DescendantFonts"): ArrayObject([writer._add_object(font)]),
                NameObject("/ToUnicode"): writer._add_object(cmap)})
        page[NameObject("/Resources")] = DictionaryObject({NameObject("/Font"):
            DictionaryObject({NameObject("/F1"): writer._add_object(font)})})
        content = DecodedStreamObject()
        content.set_data(b"BT /F1 12 Tf 10 10 Td (A) Tj ET\n")
        page.replace_contents(content)
        writer.write(path)

    def compare(self, left=None, right=None):
        with tempfile.TemporaryDirectory() as directory:
            a, b = [Path(directory) / name for name in ("reference.pdf", "candidate.pdf")]
            self.write(a, "ABCDEF", **(left or {}))
            self.write(b, "UVWXYZ", **(right or {}))
            return resolved_layout._probe_equivalence(a, b)

    def test_identical_embedded_font_ignores_only_random_subset_labels(self):
        result = self.compare()
        self.assertTrue(result["passed"], result)
        a, b = result["reference_pages"][0], result["probe_pages"][0]
        self.assertEqual(a["resources_sha256"], b["resources_sha256"])
        self.assertNotEqual(a["resources_raw_sha256"], b["resources_raw_sha256"])
        self.assertEqual(a["normalized_subset_labels"], 3)

    def test_changed_font_program_is_rejected(self):
        self.assertFalse(self.compare(right={"program": b"changed font program"})["passed"])

    def test_type0_encoding_suffix_keeps_its_descendant_font_identity(self):
        self.assertTrue(self.compare(left={"type0": True}, right={"type0": True})["passed"])
        self.assertFalse(self.compare(left={"type0": True},
            right={"type0": True, "identity": "Identity-V"})["passed"])

    def test_changed_unicode_mapping_is_rejected(self):
        self.assertFalse(self.compare(right={"glyph": b"0042"})["passed"])

    def test_changed_glyph_width_is_rejected(self):
        self.assertFalse(self.compare(right={"width": 601})["passed"])

    def test_changed_font_family_is_rejected(self):
        self.assertFalse(self.compare(right={"family": "Times-Roman"})["passed"])

    def test_unembedded_font_names_remain_strict(self):
        self.assertFalse(self.compare(left={"embedded": False}, right={"embedded": False})["passed"])

    def test_nonstandard_subset_prefixes_are_not_normalized(self):
        with tempfile.TemporaryDirectory() as directory:
            a, b = [Path(directory) / name for name in ("reference.pdf", "candidate.pdf")]
            self.write(a, "ABCDEF")
            self.write(b, "abcdef")
            self.assertFalse(resolved_layout._probe_equivalence(a, b)["passed"])
