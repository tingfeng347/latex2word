"""Selected quality is an exact, complete native control, never a fuzzy label."""
from pathlib import Path
import tempfile
import unittest
from PIL import Image

from wps_quality_pixels import ASSETS, exact_high_quality


class QualityPixelsTests(unittest.TestCase):
    def setUp(self):
        self.high = ASSETS / "high-12.1.29697-dark-2x.png"

    def test_observed_complete_high_control_is_recognized(self):
        self.assertEqual(exact_high_quality(self.high, "12.1.29697")["value"], "高清品质（文件体积大）")

    def test_observed_light_high_control_is_recognized(self):
        path = ASSETS / "high-12.1.29697-light-2x.png"
        evidence = exact_high_quality(path, "12.1.29697")
        self.assertEqual(evidence["value"], "高清品质（文件体积大）")
        self.assertEqual(evidence["theme"], "light")

    def test_one_changed_pixel_fails_without_any_tolerance(self):
        with tempfile.TemporaryDirectory() as directory:
            with Image.open(self.high) as original:
                image = original.copy()
            values = list(image.getpixel((30, 20)))
            values[0] ^= 1
            image.putpixel((30, 20), tuple(values))
            path = Path(directory) / "changed.png"
            image.save(path)
            with self.assertRaisesRegex(ValueError, "pixels differ"):
                exact_high_quality(path, "12.1.29697")

    def test_partial_label_and_other_build_cannot_certify_selected_quality(self):
        with tempfile.TemporaryDirectory() as directory:
            with Image.open(self.high) as original:
                image = original.crop((0, 0, 150, 56))
            path = Path(directory) / "partial.png"
            image.save(path)
            with self.assertRaises(ValueError):
                exact_high_quality(path, "12.1.29697")
        with self.assertRaises(ValueError):
            exact_high_quality(self.high, "another-build")

    def test_light_template_still_rejects_changed_pixels_and_partial_controls(self):
        with tempfile.TemporaryDirectory() as directory:
            with Image.open(ASSETS / "high-12.1.29697-light-2x.png") as original:
                image = original.copy()
                partial = original.crop((0, 0, 150, 56))
            values = list(image.getpixel((30, 20)))
            values[0] ^= 1
            image.putpixel((30, 20), tuple(values))
            for index, candidate in enumerate([image, partial]):
                path = Path(directory) / f"changed-{index}.png"
                candidate.save(path)
                with self.assertRaisesRegex(ValueError, "pixels differ"):
                    exact_high_quality(path, "12.1.29697")


if __name__ == "__main__":
    unittest.main()
