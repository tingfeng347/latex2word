import unittest

from lxml import etree

from native_graphic_text import _normal, _text_run


W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


class NativeGraphicTextTests(unittest.TestCase):
    def test_normal_keeps_searchable_symbols_and_removes_layout_whitespace(self):
        self.assertEqual(_normal("A B\n\\alpha\u00a0β"), "AB\\alphaβ")
        self.assertEqual(_normal("𝑥 + ⊗"), "x+⊗")

    def test_text_run_is_editable_and_does_not_use_hidden_text(self):
        run = _text_run("SigLIP\\end{tikzpicture}")
        text = run.find(".//" + W + "t")
        self.assertEqual(text.text, "SigLIP\\end{tikzpicture}")
        self.assertIsNone(run.find(".//" + W + "vanish"))
        self.assertEqual(run.find(".//" + W + "sz").get(W + "val"), "2")
        self.assertEqual(run.find(".//" + W + "color").get(W + "val"), "FFFFFF")
        etree.tostring(run)


if __name__ == "__main__":
    unittest.main()
