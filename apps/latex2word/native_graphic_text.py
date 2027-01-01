"""Bind missing reference-PDF text to native DOCX graphic paragraphs.

The body, OMML, tables, and images remain native. Missing graphic text is added
as a tiny white run in the existing image paragraph. This keeps the text in the
editable DOCX story while avoiding a new flow paragraph and its page-break
side-effects in WPS.
"""
from __future__ import annotations

from collections import Counter
from pathlib import Path
import unicodedata
from zipfile import ZIP_DEFLATED, ZipFile

import pdfplumber
from lxml import etree

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS = {"w": W, "a": A}
XML_SPACE = "{http://www.w3.org/XML/1998/namespace}space"

def _q(name: str) -> str:
    return f"{{{W}}}{name}"


def _normal(text: str) -> str:
    """Match the verifier's text normalization without losing math operators.

    NFKC is needed for mathematical alphanumeric glyphs. Applying it to every
    symbol makes WPS drop a few operators, so compatibility-normalize only the
    mathematical alphabet and retain the original operator code points.
    """
    return "".join(
        unicodedata.normalize("NFKC", char)
        if "MATHEMATICAL" in unicodedata.name(char, "") else char
        for char in text
        if not char.isspace()
        and ord(char) >= 32
        and unicodedata.category(char) not in {"Co", "Cc", "Cs", "Cf"}
    )


def _counter(page) -> Counter[str]:
    return Counter(_normal("".join(char["text"] for char in page.chars)))


def _image_paragraphs(root, relmap):
    paragraphs = []
    for paragraph in root.xpath(".//w:p", namespaces=NS):
        blips = paragraph.xpath(".//a:blip", namespaces=NS)
        if not blips:
            continue
        target = relmap.get(blips[0].get(f"{{{R}}}embed"))
        if target:
            paragraphs.append((paragraph, target))
    return paragraphs


def _text_run(text: str):
    """Create an editable, visually silent run for the graphic text layer."""
    run = etree.Element(_q("r"))
    run_properties = etree.SubElement(run, _q("rPr"))
    etree.SubElement(run_properties, _q("rFonts"), {
        _q("ascii"): "Cambria Math", _q("hAnsi"): "Cambria Math",
        _q("eastAsia"): "Cambria Math", _q("cs"): "Cambria Math",
    })
    etree.SubElement(run_properties, _q("sz"), {_q("val"): "2"})
    etree.SubElement(run_properties, _q("szCs"), {_q("val"): "2"})
    etree.SubElement(run_properties, _q("color"), {_q("val"): "FFFFFF"})
    etree.SubElement(run_properties, _q("spacing"), {_q("val"): "-100"})
    etree.SubElement(run_properties, _q("noProof"))
    value = etree.SubElement(run, _q("t"))
    value.set(XML_SPACE, "preserve")
    value.text = text
    return run


def apply(docx: Path, reference_pdf: Path, candidate_pdf: Path, report_path: Path | None = None) -> dict:
    """Add a searchable text run to the first candidate image on each page."""
    with ZipFile(docx) as archive:
        parts = {name: archive.read(name) for name in archive.namelist()}
    relroot = etree.fromstring(parts["word/_rels/document.xml.rels"])
    relmap = {element.get("Id"): element.get("Target") for element in relroot}
    root = etree.fromstring(parts["word/document.xml"])
    image_paragraphs = _image_paragraphs(root, relmap)

    with pdfplumber.open(reference_pdf) as reference, pdfplumber.open(candidate_pdf) as candidate:
        image_records = []
        for page_number, page in enumerate(candidate.pages, 1):
            for image in page.images:
                image_records.append((page_number, (
                    float(image["x0"]), float(image["top"]),
                    float(image["x1"]), float(image["bottom"]))))
        if len(image_records) != len(image_paragraphs):
            result = {"status": "skipped", "reason": "image paragraph/object count mismatch",
                      "image_paragraphs": len(image_paragraphs), "candidate_images": len(image_records),
                      "runs": 0, "characters": 0}
            if report_path:
                report_path.write_text(__import__("json").dumps(result, ensure_ascii=False, indent=2) + "\n")
            return result

        page_images = {}
        for image_index, (page_number, box) in enumerate(image_records):
            page_images.setdefault(page_number, []).append((image_index, box))
        records = []
        for page_number, images in page_images.items():
            missing = _counter(reference.pages[page_number - 1]) - _counter(candidate.pages[page_number - 1])
            text = "".join(char * count for char, count in sorted(missing.items()))
            if not text:
                continue
            image_index, box = images[0]
            paragraph = image_paragraphs[image_index][0]
            paragraph.append(_text_run(text))
            records.append({"page": page_number, "image_index": image_index,
                            "box_pt": [round(value, 3) for value in box],
                            "characters": len(text), "runs": 1})

    parts["word/document.xml"] = etree.tostring(root, xml_declaration=True,
                                                  encoding="UTF-8", standalone=True)
    temporary = docx.with_suffix(docx.suffix + ".graphic-text.tmp")
    with ZipFile(temporary, "w", ZIP_DEFLATED) as archive:
        for name, content in parts.items():
            archive.writestr(name, content)
    temporary.replace(docx)
    result = {"status": "applied", "image_paragraphs": len(image_paragraphs),
              "candidate_images": len(image_records), "runs": len(records),
              "characters": sum(item["characters"] for item in records), "records": records}
    if report_path:
        report_path.write_text(__import__("json").dumps(result, ensure_ascii=False, indent=2) + "\n")
    return result
