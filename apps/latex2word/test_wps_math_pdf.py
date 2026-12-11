from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

from wps_math_pdf import recover_cmap


class WpsMathPdfTests(unittest.TestCase):
    def test_restores_only_unambiguous_math_glyphs_in_missing_bfchar_entries(self):
        cmap = (
            b"6 beginbfchar\n"
            b"<0001> <FFFD>\n"
            b"<0002> <0000>\n"
            b"<0003> <FFFD>\n"
            b"<0004> <0061>\n"
            b"<0005> <FFFD>\n"
            b"<0006> <0000>\n"
            b"endbfchar\n"
            b"1 beginbfrange\n<0001> <0001> <FFFD>\nendbfrange\n"
        )
        font = MagicMock()
        font["cmap"].tables = [
            SimpleNamespace(isUnicode=lambda: True, cmap={
                0x1D44E: 1,
                0x1D44F: 2,
                0x1D450: 3,
                0x1D451: 4,
                ord("x"): 5,
            }),
            SimpleNamespace(isUnicode=lambda: True, cmap={ord("c"): 3}),
        ]
        font.getGlyphID.side_effect = lambda glyph: glyph
        with patch("wps_math_pdf.TTFont") as open_font:
            open_font.return_value.__enter__.return_value = font
            updated, count = recover_cmap(cmap, b"font")
        expected = cmap.replace(b"<0001> <FFFD>", b"<0001> <D835DC4E>", 1)
        expected = expected.replace(b"<0002> <0000>", b"<0002> <D835DC4F>")
        self.assertEqual(updated, expected)
        self.assertEqual(count, 2)
