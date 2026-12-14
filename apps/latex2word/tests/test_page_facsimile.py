from pathlib import Path
from tempfile import TemporaryDirectory
import shutil
import unittest
import zipfile

from docx import Document
from docx.oxml.ns import qn
from PIL import Image
from pypdf import PdfWriter

from pdf_page_facsimile import build, pack_pages
from run_files import sha256


class FacsimileTests(unittest.TestCase):
    def test_full_pages_keep_pixel_data_and_page_order_with_no_extra_body(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            images = [root / f"{n}.png" for n in (1, 2)]
            sizes = [(72, 108), (108, 72)]
            for image, size, color in zip(images, sizes, ("red", "blue"), strict=True):
                Image.new("RGB", size, color).save(image)
            output = root / "pages.docx"
            pack_pages(images, sizes, output)
            before = sha256(output)
            document = Document(output)
            self.assertEqual([(s.page_width.pt, s.page_height.pt) for s in document.sections], sizes)
            self.assertEqual(len(document._element.findall(".//" + qn("wp:anchor"))), 2)
            self.assertFalse(document._element.findall(".//" + qn("w:t")))
            with zipfile.ZipFile(output) as archive:
                self.assertEqual([archive.read(f"word/media/image{i}.png") for i in (1, 2)],
                                 [image.read_bytes() for image in images])
            pack_pages(images, sizes, output)
            self.assertEqual(before, sha256(output))
            with self.assertRaises(ValueError):
                pack_pages(images[:1], sizes, output)
            self.assertEqual(before, sha256(output))

    @unittest.skipUnless(shutil.which("pdftoppm"), "requires Poppler")
    def test_rotated_page_has_its_displayed_size(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "test.pdf"
            writer = PdfWriter()
            writer.add_blank_page(144, 216).rotate(90)
            writer.write(source)
            report = build(source, root / "test.docx", 144, shutil.which("pdftoppm"))
            self.assertEqual(report["pages"][0]["size_pt"], [216, 144])
            self.assertEqual(report["pages"][0]["pixels"], [432, 288])
            self.assertFalse(report["editable_text"])
