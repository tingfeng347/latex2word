from types import SimpleNamespace
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zipfile

from docx import Document
from docx.oxml.ns import qn
from lxml import etree

import pdf_to_positioned_docx as layout


class FontTableTests(unittest.TestCase):
    def test_export_replaces_template_courier_with_the_configured_family(self):
        for mode, family in (("embedded", "TeX Gyre Cursor"), ("system", "Courier New")):
            with self.subTest(mode=mode), TemporaryDirectory() as directory:
                root = Path(directory)
                path = root / "document.docx"
                font = root / "fixture.otf"
                font.write_bytes(bytes(range(64)))
                document = Document()
                document.add_paragraph().add_run("Sample").font.name = family
                document.save(path)
                with (
                    patch.object(layout, "FONT_MODE", mode),
                    patch.object(layout, "FONT_FILES", {family: {"Regular": font.name}}),
                    patch.object(layout, "FONT_PATHS", {(family, "Regular"): font}),
                ):
                    embedded = layout.embed_fonts(path)

                with zipfile.ZipFile(path) as archive:
                    font_table = etree.fromstring(archive.read("word/fontTable.xml"))
                    families = {element.get(qn("w:name")) for element in font_table}
                    self.assertIn(family, families)
                    self.assertNotIn("Courier", families)
                    for part in ("styles.xml", "stylesWithEffects.xml", "theme/theme1.xml"):
                        self.assertNotIn(b'"Courier"', archive.read("word/" + part))
                    self.assertIn(f'"{family}"'.encode(), archive.read("word/document.xml"))
                self.assertEqual([entry["family"] for entry in embedded],
                                 [family] if mode == "embedded" else [])


class PositionedLineTests(unittest.TestCase):
    def test_newtx_relations_keep_source_strokes_in_system_font_mode(self):
        glyph = {"fontname": "PREFIX+txmiaX", "text": "=", "upright": True}
        with patch.object(layout, "FONT_MODE", "system"):
            self.assertEqual(layout.fallback_reason(glyph), "source_math_relation")
            self.assertIsNone(layout.fallback_reason({**glyph, "text": "x"}))
            self.assertIsNone(layout.fallback_reason({**glyph, "fontname": "Times"}))

    def test_rounding_does_not_accumulate_across_a_long_line(self):
        chars = []
        for index in range(100):
            x = 25 + index * 5.024
            chars.append({"x0": x, "x1": x + 5, "size": 10,
                          "matrix": (1, 0, 0, 1, x, 700),
                          "fontname": "Test", "text": "a"})
        document = Document()
        page = SimpleNamespace(height=792, width=612)
        font = SimpleNamespace(getlength=lambda text: len(text) * 500)
        with (
            patch.object(layout, "FONT_MODE", "system"),
            patch.object(layout, "native_text_style", return_value=("a", False, False)),
            patch.object(layout, "font_name", return_value="Test"),
            patch.object(layout, "metric_font", return_value=font),
            patch.object(layout, "text_color", return_value="000000"),
        ):
            self.assertTrue(layout.add_line(document, chars, page, 0, 0))

        paragraph = document.paragraphs[0]
        frame = paragraph._p.pPr.find(qn("w:framePr"))
        position = int(frame.get(qn("w:x"))) / 20
        for char, run in zip(chars, paragraph.runs, strict=True):
            self.assertAlmostEqual(position, char["x0"], delta=0.02501)
            spacing = run._r.rPr.find(qn("w:spacing"))
            position += 5 + int(spacing.get(qn("w:val"))) / 20
