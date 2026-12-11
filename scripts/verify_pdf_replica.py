#!/usr/bin/env python3
"""Verify a positioned DOCX against its source and target-application PDF.

This is a visual/text-preservation gate, not proof of semantic Word structure.
It never calls a desktop application. Export the DOCX from the target app first.
The tolerance and thresholds are recorded in the report and may be overridden.
"""

from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import unicodedata
from urllib.parse import unquote
import zipfile

from lxml import etree
import numpy as np
import pdfplumber
from PIL import Image, ImageFilter

from docx_crossrefs import cross_reference_integrity
from docx_page_fields import verify_page_fields


NS = {
    "w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "m": "http://schemas.openxmlformats.org/officeDocument/2006/math",
    "wp": "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    "v": "urn:schemas-microsoft-com:vml",
}
PAPER_SIZE_TOLERANCE_PT = 0.05
STORY_PART = re.compile(r"word/(?:document|footnotes|endnotes|header\d*|footer\d*)\.xml$")


def normalized(text: str) -> str:
    text = re.sub(r"\(cid:\d+\)", "", text)
    return "".join(
        ch for ch in unicodedata.normalize("NFKC", text)
        if not ch.isspace() and unicodedata.category(ch) not in {"Co", "Cc", "Cs", "Cf"}
    )


def pdf_counts(path: Path) -> tuple[list[Counter], list[list[float]]]:
    counts, dimensions = [], []
    with pdfplumber.open(path) as pdf:
        for page in pdf.pages:
            counts.append(Counter(normalized("".join(ch["text"] for ch in page.chars))))
            dimensions.append([float(page.width), float(page.height)])
    return counts, dimensions


def coverage(expected: Counter, actual: Counter) -> dict:
    missing = expected - actual
    extra = actual - expected
    total = sum(expected.values())
    return {
        "reference_characters": total,
        "candidate_characters": sum(actual.values()),
        "missing_characters": sum(missing.values()),
        "extra_characters": sum(extra.values()),
        "coverage": 1.0 - sum(missing.values()) / max(1, total),
        "precision": 1.0 - sum(extra.values()) / max(1, sum(actual.values())),
        "missing_examples": dict(missing.most_common(20)),
        "extra_examples": dict(extra.most_common(20)),
    }


def docx_structure(path: Path, dimensions: list[list[float]], native_semantic_text: bool = False) -> dict:
    parser = etree.XMLParser(resolve_entities=False, load_dtd=False, no_network=True)
    with zipfile.ZipFile(path) as archive:
        names = archive.namelist()
        bad_member = archive.testzip()
        document = etree.fromstring(archive.read("word/document.xml"), parser)
        strings, text_parts, story_roots = [], [], {}
        parts = {name for name in names if STORY_PART.fullmatch(name)} if native_semantic_text else {"word/document.xml"}
        if native_semantic_text and "word/_rels/document.xml.rels" in names:
            relationships = etree.fromstring(archive.read("word/_rels/document.xml.rels"), parser)
            for relation in relationships:
                kind = relation.get("Type", "").rsplit("/", 1)[-1]
                if kind not in {"header", "footer", "footnotes", "endnotes"} or relation.get("TargetMode") == "External":
                    continue
                target = unquote(relation.get("Target", ""))
                target = posixpath.normpath(target.lstrip("/") if target.startswith("/") else posixpath.join("word", target))
                if not target or target == "." or target.startswith("../") or target not in names:
                    raise ValueError(f"Missing or invalid Word story relationship target: {target}")
                parts.add(target)
        parts = sorted(parts)
        for name in parts:
            root = document if name == "word/document.xml" else etree.fromstring(archive.read(name), parser)
            story_roots[name] = root
            word = root.xpath("//w:t/text()", namespaces=NS)
            math = root.xpath("//m:t/text()", namespaces=NS) if native_semantic_text else []
            strings.append("".join(root.xpath("//w:t/text() | //m:t/text()", namespaces=NS)) if native_semantic_text else "".join(word))
            text_parts.append({"part": name, "word_text_characters": sum(map(len, word)),
                               "math_text_characters": sum(map(len, math))})
    text = "".join(strings)
    # A positioned document uses one section per source page. Report the
    # independent PDF page count too: Word can still overflow these sections.
    sections = document.xpath("//w:sectPr", namespaces=NS)
    full_page_images = []
    max_image_area = 0.0
    page_areas = [w * h for w, h in dimensions]
    page_width = min((w for w, _ in dimensions), default=1)
    page_height = min((h for _, h in dimensions), default=1)
    for extent in document.xpath("//w:drawing//wp:extent", namespaces=NS):
        width = int(extent.get("cx", "0")) / 12700
        height = int(extent.get("cy", "0")) / 12700
        fraction = width * height / max(1, min(page_areas, default=1))
        max_image_area = max(max_image_area, fraction)
        if width >= page_width * 0.95 and height >= page_height * 0.95:
            full_page_images.append({"width_pt": width, "height_pt": height})
    section_objects, objects = [], 0
    body = document.find("w:body", namespaces=NS)
    for child in body if body is not None else []:
        objects += len(child.xpath(".//w:framePr | .//wp:anchor | .//v:shape", namespaces=NS))
        if child.tag == f"{{{NS['w']}}}sectPr" or child.find("w:pPr/w:sectPr", namespaces=NS) is not None:
            section_objects.append(objects)
            objects = 0
    if objects:
        section_objects.append(objects)
    return {
        "zip_error": bad_member,
        "sections": len(sections),
        "native_text_characters": len(text),
        "native_text_counts": Counter(normalized(text)),
        "native_text_parts": text_parts,
        "text_scope": ("w:t and m:t in document, footnotes, endnotes, headers and footers; excludes comments and field instructions"
                       if native_semantic_text else "w:t in word/document.xml only; positioned-mode compatibility scope"),
        "text_visibility": "XML text presence only; does not certify rendered visibility or reading order",
        "cid_literal_count": len(re.findall(r"\(cid:\d+\)", text)),
        "omml_equations": len(document.xpath("//m:oMath", namespaces=NS)),
        "native_tables": len(document.xpath("//w:tbl", namespaces=NS)),
        "embedded_fonts": len([n for n in names if n.startswith("word/fonts/")]),
        "embedded_media": len([n for n in names if n.startswith("word/media/")]),
        "full_page_images": full_page_images,
        "largest_image_page_area_fraction": max_image_area,
        "positioned_objects_by_section": section_objects,
        "max_positioned_objects_in_section": max(section_objects, default=0),
        "cross_references": cross_reference_integrity(story_roots) if native_semantic_text else None,
    }


def render(pdf: Path, out: Path, executable: str, dpi: int) -> list[Path]:
    out.mkdir(parents=True, exist_ok=True)
    for previous in out.glob("page-*.png"):
        previous.unlink()
    subprocess.run(
        [executable, "-r", str(dpi), "-png", str(pdf.resolve()), str(out / "page")],
        check=True, capture_output=True,
    )
    return sorted(out.glob("page-*.png"), key=lambda p: int(p.stem.split("-")[-1]))


def image_metrics(reference: Path, candidate: Path, tolerance_px: int, region_px=None) -> dict:
    with Image.open(reference) as ref, Image.open(candidate) as cand:
        if ref.size != cand.size:
            return {"dimensions_match": False, "reference_size": ref.size,
                    "candidate_size": cand.size, "ink_f1": 0.0}
        if region_px is not None:
            ref, cand = ref.crop(region_px), cand.crop(region_px)
        a = np.asarray(ref.convert("RGB"), dtype=np.int16)
        b = np.asarray(cand.convert("RGB"), dtype=np.int16)
    # Include pale table fills without counting near-white antialiasing noise.
    ink_a = np.min(a, axis=2) < 225
    ink_b = np.min(b, axis=2) < 225
    radius = tolerance_px * 2 + 1
    def dilated(mask):
        image = Image.fromarray(mask.astype(np.uint8) * 255)
        return np.asarray(image.filter(ImageFilter.MaxFilter(radius))) > 0
    count_a, count_b = np.count_nonzero(ink_a), np.count_nonzero(ink_b)
    recall = np.count_nonzero(ink_a & dilated(ink_b)) / max(1, count_a)
    precision = np.count_nonzero(ink_b & dilated(ink_a)) / max(1, count_b)
    if not count_a and not count_b:
        recall = precision = 1.0
    error = np.abs(a - b)
    # Measure colored backgrounds separately from glyph-shape differences.
    # A text-heavy heatmap can have high raw RGB error after font substitution
    # even if the cell fills are unchanged. Exclude dark ink in either image
    # with the same neighborhood tolerance, but keep missing/recolored fills.
    chromatic = (np.max(a, axis=2) - np.min(a, axis=2)) > 20
    dark_ink = dilated(np.max(a, axis=2) < 100) | dilated(np.max(b, axis=2) < 100)
    background = chromatic & ~dark_ink
    background_samples = int(np.count_nonzero(background))
    source_chromatic_samples = int(np.count_nonzero(chromatic))
    background_error = float(error[background].mean() / 255) if background_samples else None
    return {
        "dimensions_match": True,
        "width": a.shape[1], "height": a.shape[0],
        "mean_absolute_error": float(error.mean() / 255),
        "changed_pixel_fraction": float(np.any(error > 25, axis=2).mean()),
        "chromatic_background_samples": background_samples,
        "source_chromatic_samples": source_chromatic_samples,
        "chromatic_background_sample_fraction": background_samples / max(1, source_chromatic_samples),
        "chromatic_background_mean_absolute_error": background_error,
        "ink_recall": recall, "ink_precision": precision,
        "ink_f1": 2 * recall * precision / max(1e-9, recall + precision),
    }


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("docx", type=Path)
    parser.add_argument("exported_pdf", type=Path)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--pdftoppm", default=os.environ.get("PDFTOPPM") or shutil.which("pdftoppm"))
    parser.add_argument("--dpi", type=int, default=144)
    parser.add_argument("--tolerance-pt", type=float, default=1.0)
    parser.add_argument("--min-page-ink-f1", type=float, default=0.90)
    parser.add_argument("--min-mean-ink-f1", type=float, default=0.95)
    parser.add_argument("--min-text-coverage", type=float, default=0.995)
    parser.add_argument("--min-text-precision", type=float, default=0.995)
    parser.add_argument("--native-semantic-text", action="store_true",
                        help="include OMML and document auxiliary stories in native-text counts; default preserves positioned-mode scope")
    parser.add_argument("--regions", type=Path, help="JSON array: page (1-based), bbox_pt, name, optional min_ink_f1")
    args = parser.parse_args()
    if not args.pdftoppm:
        parser.error("pdftoppm is required; set PDFTOPPM or --pdftoppm")
    if not 72 <= args.dpi <= 300 or args.tolerance_pt < 0:
        parser.error("dpi must be 72–300 and tolerance must be non-negative")
    if any(not 0 <= value <= 1 for value in (args.min_page_ink_f1, args.min_mean_ink_f1,
                                            args.min_text_coverage, args.min_text_precision)):
        parser.error("F1 and text thresholds must be within 0–1")
    reference_counts, reference_sizes = pdf_counts(args.reference)
    candidate_counts, candidate_sizes = pdf_counts(args.exported_pdf)
    structure = docx_structure(args.docx, reference_sizes, native_semantic_text=args.native_semantic_text)
    native_counts = structure.pop("native_text_counts")
    native_reference_counts = sum(reference_counts, Counter())
    unadjusted_native_coverage = coverage(native_reference_counts, native_counts)
    page_fields = {"applicable": False, "passed": True, "deductions_applied": False, "failures": [],
                   "scope": "not evaluated in positioned compatibility mode"}
    if args.native_semantic_text:
        page_fields, reference_deduction, cache_deduction = verify_page_fields(
            args.docx, args.reference, args.exported_pdf)
        if page_fields["passed"] and page_fields["deductions_applied"]:
            # Never allow Counter subtraction to silently discard an invalid
            # deduction. Only glyphs/cache proved present may be separated.
            if reference_deduction - native_reference_counts or cache_deduction - native_counts:
                page_fields.update({"passed": False, "deductions_applied": False,
                                    "failures": ["verified PAGE deduction is not contained in raw text counts"]})
            else:
                native_reference_counts -= reference_deduction
                native_counts -= cache_deduction
    native_coverage = coverage(native_reference_counts, native_counts)
    ref_images = render(args.reference, args.work_dir / "reference", args.pdftoppm, args.dpi)
    cand_images = render(args.exported_pdf, args.work_dir / "candidate", args.pdftoppm, args.dpi)
    tolerance_px = round(args.tolerance_pt * args.dpi / 72)
    pages = []
    visual_failures, text_failures, structure_failures = [], [], []
    if len(reference_sizes) != len(candidate_sizes):
        visual_failures.append(f"page count differs: {len(reference_sizes)} vs {len(candidate_sizes)}")
        text_failures.append("PDF text cannot cover all reference pages: page count differs")
    for index, (ref, cand) in enumerate(zip(ref_images, cand_images)):
        metrics = image_metrics(ref, cand, tolerance_px)
        text = coverage(reference_counts[index], candidate_counts[index])
        pages.append({"page": index + 1, **metrics, "text": text})
        if not metrics["dimensions_match"]:
            visual_failures.append(f"page {index + 1}: dimensions differ")
        if any(abs(a - b) > PAPER_SIZE_TOLERANCE_PT for a, b in zip(reference_sizes[index], candidate_sizes[index])):
            visual_failures.append(f"page {index + 1}: PDF paper size differs by more than {PAPER_SIZE_TOLERANCE_PT} pt")
        if metrics["ink_f1"] < args.min_page_ink_f1:
            visual_failures.append(f"page {index + 1}: ink F1 below {args.min_page_ink_f1}")
        if text["coverage"] < args.min_text_coverage:
            text_failures.append(f"page {index + 1}: searchable text coverage below {args.min_text_coverage}")
        if text["precision"] < args.min_text_precision:
            text_failures.append(f"page {index + 1}: searchable text precision below {args.min_text_precision}")
    mean_f1 = sum(p["ink_f1"] for p in pages) / max(1, len(pages))
    regions = []
    for region in json.loads(args.regions.read_text()) if args.regions else []:
        page = int(region["page"])
        box = region["bbox_pt"]
        if len(box) != 4 or box[2] <= box[0] or box[3] <= box[1]:
            raise ValueError(f"Invalid region bounds: {region}")
        if not 1 <= page <= min(len(ref_images), len(cand_images)):
            visual_failures.append(f"region {region['name']}: page is missing")
            continue
        px = tuple(round(value * args.dpi / 72) for value in box)
        metrics = image_metrics(ref_images[page - 1], cand_images[page - 1], tolerance_px, px)
        threshold = float(region.get("min_ink_f1", 0.95))
        regions.append({**region, "min_ink_f1": threshold, **metrics})
        if metrics["ink_f1"] < threshold:
            visual_failures.append(f"region {region['name']}: ink F1 below {threshold}")
        max_error = region.get("max_mean_absolute_error")
        if max_error is not None and metrics.get("mean_absolute_error", 1.0) > float(max_error):
            visual_failures.append(f"region {region['name']}: color/ink absolute error above {max_error}")
        max_background_error = region.get("max_chromatic_background_error")
        if max_background_error is not None:
            sample_fraction = float(region.get("min_chromatic_sample_fraction", 0.2))
            error = metrics.get("chromatic_background_mean_absolute_error")
            if (metrics.get("chromatic_background_sample_fraction", 0) < sample_fraction
                    or error is None or error > float(max_background_error)):
                visual_failures.append(f"region {region['name']}: colored background error/sample gate failed")
    if mean_f1 < args.min_mean_ink_f1:
        visual_failures.append(f"mean ink F1 below {args.min_mean_ink_f1}")
    if native_coverage["coverage"] < args.min_text_coverage:
        text_failures.append("DOCX native text is incomplete")
    if native_coverage["precision"] < args.min_text_precision:
        text_failures.append("DOCX native text contains excessive unexpected characters")
    if structure["zip_error"] or structure["cid_literal_count"] or structure["full_page_images"]:
        structure_failures.append("DOCX has a corrupt ZIP entry, CID literals, or full-page image")
    if args.native_semantic_text and not structure["cross_references"]["passed"]:
        structure_failures.append("DOCX has missing/ambiguous bookmark targets or invalid/unresolved reference structure")
    # Keep the strict combined verdict. Separate dimensions make a visual
    # reproduction claim auditable without waiving any missing text.
    dynamic_failures = ([f"DOCX dynamic PAGE proof failed: {reason}"
                         for reason in page_fields["failures"] or ["no verified field proof"]]
                        if not page_fields["passed"] else [])
    failures = visual_failures + text_failures + structure_failures + dynamic_failures
    report = {
        "schema_version": 3,
        "scope": "visual layout and searchable text; does not certify semantic equations/tables",
        "inputs": {key: {"path": str(path.resolve()), "sha256": digest(path)} for key, path in
                   [("reference", args.reference), ("docx", args.docx), ("exported_pdf", args.exported_pdf)]},
        "verification": {"script_sha256": digest(Path(__file__)),
                         "page_fields_script_sha256": digest(Path(__file__).with_name("docx_page_fields.py")),
                         "native_semantic_text": args.native_semantic_text,
                         "regions": ({"path": str(args.regions.resolve()),
                                      "sha256": digest(args.regions)} if args.regions else None)},
        "thresholds": {"dpi": args.dpi, "tolerance_pt": args.tolerance_pt,
                       "paper_size_tolerance_pt": PAPER_SIZE_TOLERANCE_PT,
                       "tolerance_px": tolerance_px, "min_page_ink_f1": args.min_page_ink_f1,
                       "min_mean_ink_f1": args.min_mean_ink_f1, "min_text_coverage": args.min_text_coverage,
                       "min_text_precision": args.min_text_precision},
        "reference_pages": len(reference_sizes), "candidate_pages": len(candidate_sizes),
        "native_structure": structure, "native_text": native_coverage,
        "native_text_unadjusted": unadjusted_native_coverage,
        "native_text_comparison_scope": ("static text after exact verified PAGE/footer deductions; dynamic PAGE verdict is independently required"
                                         if page_fields["deductions_applied"] else "unadjusted XML text presence"),
        "mean_ink_f1": mean_f1, "pages": pages, "regions": regions,
        "checks": {
            "visual_layout": {"passed": not visual_failures, "failures": visual_failures},
            "searchable_text": {"passed": not text_failures, "failures": text_failures,
                                "note": "Character counts do not certify reading order or application Find behavior."},
            "structure": {"passed": not structure_failures, "failures": structure_failures},
            "dynamic_page_fields": page_fields,
        },
        "passed": not failures, "failures": failures,
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"report": str(args.report), "pages": len(pages), "mean_ink_f1": mean_f1,
                      "passed": not failures, "failures": failures}, ensure_ascii=False, indent=2))
    return 0 if not failures else 1


if __name__ == "__main__":
    raise SystemExit(main())
