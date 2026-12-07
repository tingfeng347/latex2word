#!/usr/bin/env python3
"""Check the visible failures in the detikzify conversion artifact.

This artifact-level smoke test checks editable math, figures, native tables,
literal code listings, and unresolved source leaking into the final DOCX.
"""

from __future__ import annotations

import hashlib
import json
import sys
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    docx_path = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "examples/detikzify/detikzify.docx"
    report_path = (
        Path(sys.argv[2])
        if len(sys.argv) > 2
        else root / "examples/detikzify/convert-report.json"
    )
    ns = {
        "w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
        "m": "http://schemas.openxmlformats.org/officeDocument/2006/math",
    }
    with zipfile.ZipFile(docx_path) as archive:
        document = ET.fromstring(archive.read("word/document.xml"))
        media = [name for name in archive.namelist() if name.startswith("word/media/")]
        manifest = json.loads(archive.read("word/tex2word/manifest.json"))
        native_omml = sum(
            len(ET.fromstring(archive.read(name)).findall(".//m:oMath", ns))
            for name in ("word/document.xml", "word/footnotes.xml", "word/endnotes.xml")
            if name in archive.namelist()
        )
    text = " ".join(node.text or "" for node in document.iter() if node.tag.endswith("}t"))
    drawings = sum(node.tag.endswith("}drawing") for node in document.iter())
    report = json.loads(report_path.read_text(encoding="utf-8"))
    coverage = report.get("coverage", {})
    entries = report.get("entries", [])
    any_rendered_tikz = any(
        entry.get("construct") == "figure"
        and "rendered TikZ figure to an image" in entry.get("message", "")
        for entry in entries
    )
    def nodes(value, kind):
        if isinstance(value, dict):
            if value.get("@type") == kind:
                yield value
            for child in value.values():
                yield from nodes(child, kind)
        elif isinstance(value, list):
            for child in value:
                yield from nodes(child, kind)

    architecture = [
        figure for figure in nodes(manifest.get("ir", {}), "Figure")
        if figure.get("label") == "fig:detikzify"
    ]
    architecture_source_preserved = len(architecture) == 1 and (
        r"\begin{tikzpicture}" in architecture[0].get("source", "")
        and architecture[0].get("image") is None
    )
    architecture_drawings = 0
    for sdt in document.findall(".//w:sdt", ns):
        caption = " ".join(node.text or "" for node in sdt.findall(".//w:t", ns))
        if "Overview of" in caption and "architecture:" in caption:
            architecture_drawings += len(sdt.findall(".//w:drawing", ns))
    rendered_tikz = (
        any_rendered_tikz and architecture_source_preserved and architecture_drawings > 0
    )
    reward_formula_occurrences = text.count("if the code compiles without issues")
    # Counts alone missed two real rendering failures in earlier candidates:
    # a cases fraction containing an unprotected ASCII reverse solidus, and a
    # subscript detached from its operator by \limits. The writer deliberately
    # keeps the backslash as ASCII text and inserts a zero-width boundary so
    # LibreOffice does not reinterpret it as an escape. Keep these artifact
    # checks tied to this paper; rendered-page review is still required.
    math_nodes = document.findall(".//m:oMath", ns)
    rescaling = [
        node for node in math_nodes
        if "otherwise" in "".join(part.text or "" for part in node.findall(".//m:t", ns))
    ]
    rescaling_rows = (
        rescaling[0].findall(".//m:m/m:mr", ns) if len(rescaling) == 1 else []
    )
    rescaling_fraction_text = (
        "".join(part.text or "" for part in rescaling[0].findall(".//m:f//m:t", ns))
        if len(rescaling) == 1 else ""
    )
    valid_rescaling_cases = (
        len(rescaling_rows) == 3
        and all(len(row.findall("m:e", ns)) == 2 for row in rescaling_rows)
        and "\\\u200b" in rescaling_fraction_text
    )
    empty_script_bases = sum(
        base is None or len(base) == 0
        for kind in ("sSub", "sSup", "sSubSup", "limLow", "limUpp")
        for script in document.findall(f".//m:{kind}", ns)
        for base in [script.find("m:e", ns)]
    )
    author_macros = [macro for macro in (r"\dblfootnotemark", r"\mails") if macro in text]
    raw_tables = [
        node for node in nodes(manifest.get("ir", {}), "RawPassthrough")
        if node.get("reason", "").startswith("table")
    ]
    raw_inlines = list(nodes(manifest.get("ir", {}), "RawInline"))
    expected_tables = {
        "tab:dataset", "tab:fast-metrics", "tab:timeout-metrics",
        "tab:human-examples", "tab:correlation", "tab:tikz-live",
        "tab:ablation", "tab:sketchfig", "tab:datikz",
        "tab:human-outputs", "tab:auto-outputs",
    }
    ir_tables = list(nodes(manifest.get("ir", {}), "Table"))
    ir_table_labels = [table.get("label") for table in ir_tables]
    rendered_table_bookmarks = set()
    for parent in document.iter():
        children = list(parent)
        for index, child in enumerate(children):
            if index and children[index - 1].tag == f"{{{ns['w']}}}tbl":
                rendered_table_bookmarks.update(
                    mark.get(f"{{{ns['w']}}}name")
                    for mark in child.findall(".//w:bookmarkStart", ns)
                )
    missing_tables = sorted(
        label for label in expected_tables
        if ir_table_labels.count(label) != 1
        or label.replace(":", "_").replace("-", "_") not in rendered_table_bookmarks
    )
    empty_author_footnotes = [
        node for node in nodes(manifest.get("ir", {}).get("meta", {}).get("authors", []), "Footnote")
        if not node.get("inlines") and not node.get("blocks")
    ]
    code_figures = [
        figure for figure in nodes(manifest.get("ir", {}), "Figure")
        if figure.get("label") == "fig:code"
    ]
    code_listings = [
        code for figure in code_figures for code in nodes(figure, "CodeBlock")
    ]
    valid_code_listings = len(code_figures) == 1 and len(code_listings) == 4 and all(
        code.get("lang") == "latex"
        and r"\begin{tikzpicture}" in code.get("text", "")
        and code.get("caption")
        for code in code_listings
    )
    listing_dir = root / "examples/detikzify/graphics/examples/evaluation/human/1"
    listing_files = [
        "detikzify-ds-7b-fast.tex", "detikzify-ds-7b-timeout.tex",
        "gpt-4-textual.tex", "gpt-4-visual.tex",
    ]
    # The source definition sets firstline=2. Check every remaining literal
    # line rather than accepting any four snippets containing tikzpicture.
    source_code_matches = len(code_listings) == len(listing_files) and all(
        (listing_dir / name).is_file()
        and code.get("text") == "\n".join((listing_dir / name).read_text(encoding="utf-8").splitlines()[1:])
        for code, name in zip(code_listings, listing_files)
    )
    native_code_lines = [
        "".join(node.text or "" for node in paragraph.findall(".//w:t", ns))
        for paragraph in document.findall(".//w:p", ns)
        if (style := paragraph.find("w:pPr/w:pStyle", ns)) is not None
        and style.get(f"{{{ns['w']}}}val") == "SourceCode"
    ]
    visible_code_matches = native_code_lines == [
        line for code in code_listings for line in code.get("text", "").split("\n")
    ]
    missing_images = [
        entry.get("message", "") for entry in entries
        if "image file not found:" in entry.get("message", "")
    ]
    failures = []
    errors = sum(entry.get("severity") == "error" for entry in entries)
    if errors:
        failures.append(f"{errors} conversion error(s) reported")
    if native_omml != coverage.get("math_omml"):
        failures.append(
            f"native OMML count {native_omml} differs from report {coverage.get('math_omml')}"
        )
    if not valid_rescaling_cases:
        failures.append("the rescaling formula must preserve three two-column cases and a renderer-safe fraction")
    if empty_script_bases:
        failures.append(f"{empty_script_bases} math script(s) have an empty base")
    if coverage.get("math_raw", 0) != 0:
        failures.append(f"{coverage.get('math_raw')} formula(s) fell back to raw LaTeX")
    if not rendered_tikz:
        failures.append("the architecture TikZ figure was not rendered")
    if not media or drawings == 0:
        failures.append("the DOCX contains no embedded drawings")
    if r"\dlvec" in text or r"\dlmat" in text:
        failures.append("custom vector/matrix macro source remains visible in the DOCX")
    if reward_formula_occurrences != 1:
        failures.append(
            f"the compilation reward formula appears {reward_formula_occurrences} times instead of once"
        )
    if author_macros:
        failures.append("author macro source remains visible: " + ", ".join(author_macros))
    if raw_tables:
        failures.append(f"{len(raw_tables)} table(s) fell back to raw LaTeX")
    if empty_author_footnotes:
        failures.append(f"{len(empty_author_footnotes)} author mark(s) generated empty footnotes")
    if missing_tables:
        failures.append("table missing from native Word tables: " + ", ".join(missing_tables))
    if raw_inlines:
        failures.append(f"{len(raw_inlines)} inline construct(s) remain raw LaTeX")
    if not valid_code_listings:
        failures.append("the code figure does not contain four titled literal LaTeX listings")
    if not source_code_matches:
        failures.append("code listings do not exactly match the selected source-file lines")
    if not visible_code_matches:
        failures.append("native Word code paragraphs do not exactly match the preserved listings")
    if missing_images or "[image:" in text:
        failures.append(f"unresolved images remain ({len(missing_images)} missing-image report entries)")
    if "#1pp" in text or "\\unless" in text:
        failures.append("percentage-point or conditional macro source remains visible")

    print(
        json.dumps(
            {
                "docx": str(docx_path),
                "sha256": hashlib.sha256(docx_path.read_bytes()).hexdigest(),
                "math_omml": coverage.get("math_omml"),
                "native_omml": native_omml,
                "rescaling_case_rows": len(rescaling_rows),
                "valid_rescaling_cases": valid_rescaling_cases,
                "empty_script_bases": empty_script_bases,
                "math_image": coverage.get("math_image"),
                "math_raw": coverage.get("math_raw"),
                "embedded_media": len(media),
                "drawings": drawings,
                "rendered_tikz": rendered_tikz,
                "architecture_drawings": architecture_drawings,
                "architecture_source_preserved": architecture_source_preserved,
                "reward_formula_occurrences": reward_formula_occurrences,
                "author_macros_visible": author_macros,
                "raw_table_fallbacks": len(raw_tables),
                "native_tables": len(document.findall(".//w:tbl", ns)),
                "expected_table_labels": sorted(expected_tables),
                "missing_native_tables": missing_tables,
                "raw_inline_count": len(raw_inlines),
                "raw_inline_constructs": sorted({node.get("latex", "") for node in raw_inlines}),
                "empty_author_footnotes": len(empty_author_footnotes),
                "code_listings": len(code_listings),
                "valid_code_listings": valid_code_listings,
                "source_code_matches": source_code_matches,
                "native_code_lines": len(native_code_lines),
                "visible_code_matches": visible_code_matches,
                "missing_images": missing_images,
                "warnings": sum(entry.get("severity") == "warning" for entry in entries),
                "errors": errors,
                "failures": failures,
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
