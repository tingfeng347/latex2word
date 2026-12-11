"""Prove a narrow native PAGE footer before separating dynamic/static text.

This module never synthesizes PDF text or waives a numeric character globally.
It supports sections that share one centered, PAGE-only decimal default
footer and identical page geometry. Ordinary-flow tables and inline
DrawingML remain in the body flow; positioned content is rejected. Every
rendered page must contain the actual expected field value in the bound
footer position in both PDFs. Unknown layouts fail closed, without deductions.
"""

from __future__ import annotations

from collections import Counter
from pathlib import Path
import posixpath
import re
from urllib.parse import unquote
import zipfile

from lxml import etree
import pdfplumber


W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
WP = "{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}"
NS = {"w": W[1:-1]}
PAGE_CODE = re.compile(r"PAGE(?:\s+\\\*\s+(?:MERGEFORMAT|Arabic))*", re.I)
PAGE_TOKEN = re.compile(r"^\s*PAGE(?=$|[^A-Za-z0-9_])", re.I)
STORIES = re.compile(r"word/(?:document|footnotes|endnotes|header[^/]*|footer[^/]*)\.xml$")


class UnsupportedPageField(ValueError):
    pass


def _on(element) -> bool:
    return element is not None and element.get(W + "val", "true").lower() not in {"0", "false", "off"}


def _field_codes(root) -> list[str]:
    # Keep adjacent instruction runs together without joining separate fields.
    # Also retain unfinished codes so a malformed PAGE cannot bypass discovery.
    codes, stack = [], []
    for element in root.iter():
        if element.tag == W + "fldSimple":
            codes.append(element.get(W + "instr", ""))
        elif element.tag == W + "fldChar":
            kind = element.get(W + "fldCharType")
            if kind == "begin":
                stack.append({"code": [], "separated": False})
            elif kind == "separate" and stack:
                stack[-1]["separated"] = True
            elif kind == "end" and stack:
                codes.append("".join(stack.pop()["code"]))
        elif element.tag == W + "instrText" and stack and not stack[-1]["separated"]:
            stack[-1]["code"].append(element.text or "")
    codes.extend("".join(field["code"]) for field in stack)
    return codes


def _pure_page_footer(root) -> str:
    """Read the one field's cache, rejecting nested/mixed/positioned stories."""
    allowed = {"ftr", "p", "pPr", "jc", "r", "rPr", "rFonts", "sz", "szCs",
               "fldSimple", "fldChar", "instrText", "t"}
    if root.tag != W + "ftr" or any(e.tag not in {W + tag for tag in allowed} for e in root.iter()):
        raise UnsupportedPageField("footer has unsupported structure or formatting")
    leaf_tags = {W + tag for tag in ("jc", "rFonts", "sz", "szCs", "fldChar", "instrText", "t")}
    if any(len(element) for element in root.iter() if element.tag in leaf_tags):
        raise UnsupportedPageField("footer has malformed field/property leaf nodes")
    paragraphs = root.findall(W + "p")
    if len(paragraphs) != 1 or len(root) != 1:
        raise UnsupportedPageField("footer is not exactly one paragraph")
    paragraph = paragraphs[0]
    properties = paragraph.find(W + "pPr")
    if (properties is None or len(properties) != 1 or properties[0].tag != W + "jc"
            or properties[0].get(W + "val") != "center"):
        raise UnsupportedPageField("footer must have only explicit centered paragraph properties")
    for run in root.findall(".//" + W + "r"):
        if run.getparent().tag not in {W + "p", W + "fldSimple"}:
            raise UnsupportedPageField("footer run is not in a supported paragraph/field")
        if any(child.tag not in {W + tag for tag in ("rPr", "fldChar", "instrText", "t")} for child in run):
            raise UnsupportedPageField("footer run has unsupported children")
        run_properties = run.find(W + "rPr")
        if run_properties is not None and any(child.tag not in {W + tag for tag in ("rFonts", "sz", "szCs")}
                                              for child in run_properties):
            raise UnsupportedPageField("footer run properties contain unsupported children")
    if any(child.tag not in {W + "pPr", W + "r", W + "fldSimple"} for child in paragraph):
        raise UnsupportedPageField("footer paragraph has unsupported children")
    if any(e.get(W + "fldLock", "false").lower() not in {"0", "false", "off"} for e in root.iter()):
        raise UnsupportedPageField("PAGE field is locked")
    simple = root.findall(".//" + W + "fldSimple")
    if simple:
        if (len(simple) != 1 or root.findall(".//" + W + "fldChar")
                or any(child.tag != W + "pPr" and child is not simple[0] for child in paragraph)
                or any(child.tag != W + "r" for child in simple[0])
                or not PAGE_CODE.fullmatch(simple[0].get(W + "instr", "").strip())):
            raise UnsupportedPageField("footer is not one plain PAGE field")
        cache = "".join(simple[0].itertext()).strip()
    else:
        state, code, cache_parts = "before", [], []
        for element in paragraph.iter():
            if element.tag == W + "fldChar":
                boundary = element.get(W + "fldCharType")
                transition = {("before", "begin"): "code", ("code", "separate"): "cache",
                              ("cache", "end"): "after"}
                if (state, boundary) not in transition:
                    raise UnsupportedPageField("PAGE field has nested or malformed boundaries")
                state = transition[state, boundary]
            elif element.tag == W + "instrText":
                if state != "code":
                    raise UnsupportedPageField("field instruction outside PAGE code")
                code.append(element.text or "")
            elif element.tag == W + "t":
                if state != "cache":
                    raise UnsupportedPageField("footer contains static text outside PAGE cache")
                cache_parts.append(element.text or "")
        if state != "after" or not PAGE_CODE.fullmatch("".join(code).strip()):
            raise UnsupportedPageField("footer does not contain one complete plain PAGE field")
        cache = "".join(cache_parts)
    if not re.fullmatch(r"[0-9]+", cache):
        raise UnsupportedPageField("PAGE cache must contain only decimal digits")
    return cache


def page_footer_binding(path: Path) -> dict:
    """Return auditable section/relationship evidence, or raise fail-closed."""
    parser = etree.XMLParser(resolve_entities=False, load_dtd=False, no_network=True)
    with zipfile.ZipFile(path) as archive:
        names = set(archive.namelist())
        document = etree.fromstring(archive.read("word/document.xml"), parser)
        roots = {name: etree.fromstring(archive.read(name), parser) for name in names if STORIES.fullmatch(name)}
        relations = []
        if "word/_rels/document.xml.rels" in names:
            for rel in etree.fromstring(archive.read("word/_rels/document.xml.rels"), parser):
                kind = rel.get("Type", "").rsplit("/", 1)[-1]
                target = unquote(rel.get("Target", ""))
                target = posixpath.normpath(target.lstrip("/") if target.startswith("/") else posixpath.join("word", target))
                relations.append((rel.get("Id"), kind, target, rel.get("TargetMode")))
                if kind in {"header", "footer", "footnotes", "endnotes"} and target in names:
                    roots[target] = etree.fromstring(archive.read(target), parser)
        page_stories = []
        for name, root in roots.items():
            if any(PAGE_TOKEN.search(code) for code in _field_codes(root)):
                page_stories.append(name)
        if not page_stories:
            return {"applicable": False}
        body = document.find(W + "body")
        # PDF glyphs carry no Word story identity. Permit only ordinary-flow
        # tables and inline DrawingML, whose text stays in the body flow. A
        # positioned table, floating anchor, legacy frame, or detached text
        # box could put a body digit in the same PDF position as PAGE.
        unsafe_body_tags = {W + tag for tag in (
            "framePr", "pict", "object", "altChunk", "footnoteReference",
            "endnoteReference", "position", "vertAlign", "tblpPr")}
        if body is None or any(element.tag in unsafe_body_tags for element in body.iter()):
            raise UnsupportedPageField("PAGE proof does not support positioned body content, legacy drawings, or footnote/endnote references")
        for table in body.iter(W + "tbl"):
            if any(element.tag == W + "tblpPr" for element in table.iter()):
                raise UnsupportedPageField("PAGE proof does not support positioned tables")
        for drawing in body.iter(W + "drawing"):
            children = list(drawing)
            if len(children) != 1 or children[0].tag != WP + "inline":
                raise UnsupportedPageField("PAGE proof supports only one inline DrawingML object per drawing")
        if any(element.tag == WP + "anchor" for element in body.iter()):
            raise UnsupportedPageField("PAGE proof does not support floating DrawingML anchors")
        for textbox in body.iter(W + "txbxContent"):
            parent = textbox.getparent()
            while parent is not None and parent.tag != W + "drawing":
                parent = parent.getparent()
            if parent is None or len(parent) != 1 or parent[0].tag != WP + "inline":
                raise UnsupportedPageField("PAGE proof supports text boxes only inside inline DrawingML")
        style_parts = {"word/styles.xml"} & names
        for _, kind, target, mode in relations:
            if kind == "styles":
                if mode == "External" or target not in names:
                    raise UnsupportedPageField("styles relationship is external or missing")
                style_parts.add(target)
        unsafe_style_tags = unsafe_body_tags | {W + "tbl", W + "drawing", W + "txbxContent", WP + "anchor"}
        for target in style_parts:
            styles = etree.fromstring(archive.read(target), parser)
            defaults = styles.find(W + "docDefaults")
            if defaults is not None and any(element.tag in unsafe_style_tags for element in defaults.iter()):
                raise UnsupportedPageField("document default styles can position body text in the footer")
            active = {element.get(W + "val") for element in body.iter()
                      if element.tag in {W + "pStyle", W + "rStyle"}}
            active.update(style.get(W + "styleId") for style in styles.findall(W + "style")
                          if style.get(W + "default", "false").lower() in {"1", "true", "on"})
            seen = set()
            while active - seen:
                identity = (active - seen).pop()
                seen.add(identity)
                matches = [style for style in styles.findall(W + "style") if style.get(W + "styleId") == identity]
                if len(matches) > 1:
                    raise UnsupportedPageField("applied style identity is ambiguous")
                for style in matches:
                    if any(element.tag in unsafe_style_tags for element in style.iter()):
                        raise UnsupportedPageField("an applied body style can position text in the footer")
                    based_on = style.find(W + "basedOn")
                    if based_on is not None:
                        active.add(based_on.get(W + "val"))
        sections = document.findall(".//" + W + "sectPr")
        if not sections:
            raise UnsupportedPageField("PAGE deduction requires at least one body section")
        # Section properties must belong to the main document's root flow.
        # This excludes section markup hidden in tables, text boxes, or other
        # stories from being mistaken for the sections that govern each page.
        for candidate in sections:
            parent = candidate.getparent()
            if parent is body:
                if candidate is not body[-1]:
                    raise UnsupportedPageField("final section properties are not the last body child")
            elif (parent is None or parent.tag != W + "pPr" or parent.getparent() is None
                  or parent.getparent().tag != W + "p" or parent.getparent().getparent() is not body):
                raise UnsupportedPageField("PAGE deduction supports section properties only in the main body flow")
        if sum(1 for child in body if child.tag == W + "sectPr") != 1 or body[-1].tag != W + "sectPr":
            raise UnsupportedPageField("PAGE deduction requires one final body section")

        settings_parts = {"word/settings.xml"} & names
        for _, kind, target, mode in relations:
            if kind == "settings":
                if mode == "External" or target not in names:
                    raise UnsupportedPageField("settings relationship is external or missing")
                settings_parts.add(target)
        for target in settings_parts:
            settings = etree.fromstring(archive.read(target), parser)
            if _on(settings.find(W + "evenAndOddHeaders")) or _on(settings.find(W + "mirrorMargins")):
                raise UnsupportedPageField("even/odd footers or mirrored margins are unsupported")

        allowed_section_children = {W + tag for tag in (
            "footerReference", "type", "pgSz", "pgMar", "cols", "pgNumType", "vAlign")}
        bound_footer_id = None
        geometry = None
        first_section_numbering = None
        for index, section in enumerate(sections):
            if any(child.tag not in allowed_section_children for child in section):
                raise UnsupportedPageField("section has unsupported properties that may affect page or footer layout")
            for tag in ("pgSz", "pgMar"):
                if len(section.findall(W + tag)) != 1:
                    raise UnsupportedPageField("section page geometry is incomplete or ambiguous")
            if any(len(section.findall(W + tag)) > 1 for tag in ("type", "cols", "pgNumType", "vAlign")):
                raise UnsupportedPageField("section has duplicate pagination properties")
            vertical_alignment = section.find(W + "vAlign")
            if vertical_alignment is not None and (
                    set(vertical_alignment.attrib) - {W + "val"}
                    or vertical_alignment.get(W + "val", "top") not in {"top", "center", "bottom", "both"}):
                raise UnsupportedPageField("section vertical alignment is unsupported")
            section_type = section.find(W + "type")
            if section_type is not None and section_type.get(W + "val", "nextPage") not in {"continuous", "nextPage"}:
                raise UnsupportedPageField("unsupported section start can insert pages or columns")
            footers = section.findall(W + "footerReference")
            if (len(footers) != 1 or footers[0].get(W + "type") != "default"
                    or _on(section.find(W + "titlePg"))):
                raise UnsupportedPageField("every section requires one shared default footer without a different first page")
            footer_id = footers[0].get(R + "id")
            if bound_footer_id is None:
                bound_footer_id = footer_id
            elif footer_id != bound_footer_id:
                raise UnsupportedPageField("sections do not share one default footer relationship")

            size, margin = section.find(W + "pgSz"), section.find(W + "pgMar")
            try:
                width_twips, height_twips = int(size.get(W + "w")), int(size.get(W + "h"))
                margin_values = {
                    key: int(margin.get(W + key, str(default)))
                    for key, default in (("top", 0), ("right", 0), ("bottom", 0), ("left", 0),
                                         ("header", 720), ("footer", 720), ("gutter", 0))
                }
                size_orientation = size.get(W + "orient", "portrait")
                size_code = size.get(W + "code")
            except (AttributeError, TypeError, ValueError) as error:
                raise UnsupportedPageField("section page geometry is incomplete") from error
            if (set(size.attrib) - {W + "w", W + "h", W + "orient", W + "code"}
                    or set(margin.attrib) - {W + key for key in margin_values}):
                raise UnsupportedPageField("section page geometry has unsupported attributes")
            if any(W + key not in margin.attrib for key in ("top", "right", "bottom", "left")):
                raise UnsupportedPageField("section page margins are incomplete")
            section_geometry = (width_twips, height_twips, size_orientation, size_code, tuple(margin_values.items()))
            if geometry is None:
                geometry = section_geometry
            elif section_geometry != geometry:
                raise UnsupportedPageField("sections have different page geometry")

            numbering = section.find(W + "pgNumType")
            if numbering is not None and (set(numbering.attrib) - {W + "fmt", W + "start"}
                                          or numbering.get(W + "fmt", "decimal") != "decimal"):
                raise UnsupportedPageField("only decimal PAGE numbering is supported")
            if index and numbering is not None and numbering.get(W + "start") is not None:
                raise UnsupportedPageField("page-number restarts after the first section are unsupported")
            if index == 0:
                first_section_numbering = numbering

        matches = [rel for rel in relations if rel[0] == bound_footer_id]
        if len(matches) != 1 or matches[0][1] != "footer" or matches[0][3] == "External":
            raise UnsupportedPageField("default footer relationship is absent, ambiguous, or external")
        part = matches[0][2]
        if part not in roots or page_stories != [part]:
            raise UnsupportedPageField("PAGE is not confined to the bound default footer")
        cache = _pure_page_footer(roots[part])
        numbering = first_section_numbering
        try:
            start = int(numbering.get(W + "start", "1")) if numbering is not None else 1
            width, height = (value / 20 for value in geometry[:2])
            margins = dict(geometry[4])
            left, right, bottom, footer = (margins[key] / 20 for key in ("left", "right", "bottom", "footer"))
        except (AttributeError, TypeError, ValueError, KeyError) as error:
            raise UnsupportedPageField("section page geometry/numbering is incomplete") from error
        if not (start >= 1 and 0 < left + right < width and 0 < footer < bottom < height):
            raise UnsupportedPageField("section page geometry/numbering is unsupported")
        return {"applicable": True, "section_count": len(sections), "footer_part": part, "relationship_id": matches[0][0],
                "cache": cache, "start": start, "format": "decimal", "width_pt": width,
                "height_pt": height, "body_bottom_pt": height - bottom,
                "footer_bottom_pt": height - footer, "center_x_pt": (left + width - right) / 2}


def page_footer_glyphs(pages: list[dict], binding: dict) -> tuple[Counter, list[dict]]:
    """Verify actual glyphs in the bound footer, returning only their counts."""
    deductions, evidence = Counter(), []
    if not pages:
        raise UnsupportedPageField("PDF has no pages")
    for index, page in enumerate(pages):
        width, height = float(page["width"]), float(page["height"])
        if abs(width - binding["width_pt"]) > 0.05 or abs(height - binding["height_pt"]) > 0.05:
            raise UnsupportedPageField(f"page {index + 1}: PDF dimensions do not match bound section")
        # The entire region below the Word body must contain only this field.
        # This deliberately rejects mixed footers, low footnotes and ambiguity.
        glyphs = [char for char in page["chars"] if str(char.get("text", "")).strip()
                  and float(char["top"]) > binding["body_bottom_pt"] + 2]
        glyphs.sort(key=lambda char: float(char["x0"]))
        expected = str(binding["start"] + index)
        actual = "".join(char["text"] for char in glyphs)
        if actual != expected or len(glyphs) != len(expected):
            raise UnsupportedPageField(f"page {index + 1}: bound footer value differs: expected {expected!r}, got {actual!r}")
        sizes = [float(char["size"]) for char in glyphs]
        if any(not 4 <= size <= 24 for size in sizes):
            raise UnsupportedPageField(f"page {index + 1}: footer glyph size is outside supported range")
        x0, x1 = min(float(c["x0"]) for c in glyphs), max(float(c["x1"]) for c in glyphs)
        top, bottom = min(float(c["top"]) for c in glyphs), max(float(c["bottom"]) for c in glyphs)
        if (abs((x0 + x1) / 2 - binding["center_x_pt"]) > 1
                or abs(bottom - binding["footer_bottom_pt"]) > max(sizes) / 2
                or max(float(c["bottom"]) for c in glyphs) - min(float(c["bottom"]) for c in glyphs) > 1):
            raise UnsupportedPageField(f"page {index + 1}: PAGE glyphs are outside the bound centered footer position")
        deductions.update(actual)
        evidence.append({"page": index + 1, "value": actual, "bbox_pt": [x0, top, x1, bottom],
                         "max_font_size_pt": max(sizes), "glyph_count": len(glyphs)})
    return deductions, evidence


def verify_page_fields(docx: Path, reference: Path, candidate: Path) -> tuple[dict, Counter, Counter]:
    """Return (independent verdict, exact reference deduction, cache deduction).

    A failed/unsupported proof returns zero deductions. Callers must AND the
    independent verdict with their other gates, and keep PDF-to-PDF text checks.
    """
    report = {"scope": "shared-footer decimal PAGE-only sections with identical page geometry; no general field evaluation",
              "applicable": False, "passed": True, "deductions_applied": False, "failures": []}
    try:
        binding = page_footer_binding(docx)
        report["applicable"] = binding["applicable"]
        if not binding["applicable"]:
            return report, Counter(), Counter()
        report["binding"] = binding
        def read(path):
            with pdfplumber.open(path) as pdf:
                return [{"width": page.width, "height": page.height, "chars": page.chars} for page in pdf.pages]
        ref_counts, ref_evidence = page_footer_glyphs(read(reference), binding)
        cand_counts, cand_evidence = page_footer_glyphs(read(candidate), binding)
        if len(ref_evidence) != len(cand_evidence):
            raise UnsupportedPageField("PAGE field PDF page counts differ")
        for ref, cand in zip(ref_evidence, cand_evidence):
            if any(abs(a - b) > max(ref["max_font_size_pt"], cand["max_font_size_pt"]) / 2
                   for a, b in zip(ref["bbox_pt"], cand["bbox_pt"])):
                raise UnsupportedPageField(f"page {ref['page']}: reference/target PAGE positions differ")
        if ref_counts != cand_counts:
            raise UnsupportedPageField("reference/target PAGE glyph counts differ")
        report.update({"passed": True, "deductions_applied": True, "reference_pages": ref_evidence,
                       "candidate_pages": cand_evidence, "reference_glyph_counts": dict(ref_counts),
                       "docx_cache_glyph_counts": dict(Counter(binding["cache"]))})
        return report, ref_counts, Counter(binding["cache"])
    except UnsupportedPageField as error:
        report.update({"applicable": True, "passed": False, "failures": [str(error)]})
        return report, Counter(), Counter()
