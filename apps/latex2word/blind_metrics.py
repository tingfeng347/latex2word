"""Conservative metrics for project conversion runs and frozen blind corpora.

These metrics separate reported fallbacks, XML structure, character-count
diagnostics, target-renderer acceptance, and human review. None is silently
substituted for another. In particular, an unreviewed case is not zero repair.
"""

from __future__ import annotations

from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import re
from typing import Any
import zipfile

from lxml import etree

from verify_pdf_replica import coverage, normalized, pdf_counts


NS = {
    "w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "m": "http://schemas.openxmlformats.org/officeDocument/2006/math",
}
STORY_PART = re.compile(r"word/(?:document|footnotes|endnotes|header\d*|footer\d*)\.xml$")
DEGRADATION = re.compile(
    r"unknown|unsupported|not supported|not rendered|not found|missing|"
    r"fallback|raw latex|treated as|skipp(?:ed|ing)|dropped|degrad(?:ed|ation|ing)\b|"
    r"rendered .*?(?:to|as) an? image|rasteri[sz]ed|glyph shapes may differ",
    re.IGNORECASE,
)


def _identity(path: Path) -> dict[str, Any]:
    return {
        "path": str(path),
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        "bytes": path.stat().st_size,
    }


def _nonnegative_integer(value: Any, field: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise ValueError(f"{field} must be a non-negative integer, got {value!r}")
    return value


def _conversion_report(path: Path) -> dict[str, Any]:
    report = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(report, dict) or not isinstance(report.get("coverage"), dict):
        raise ValueError("conversion report must contain a coverage object")
    raw_coverage = report["coverage"]
    counts = {
        key: _nonnegative_integer(raw_coverage.get(key), f"coverage.{key}")
        for key in ("math_total", "math_omml", "math_image", "math_raw")
    }
    if counts["math_total"] != sum(counts[key] for key in ("math_omml", "math_image", "math_raw")):
        raise ValueError("conversion report math_total does not equal its three paths")
    entries = report.get("entries")
    if not isinstance(entries, list) or any(
        not isinstance(entry, dict)
        or any(not isinstance(entry.get(key), str) for key in ("severity", "construct", "message"))
        for entry in entries
    ):
        raise ValueError("conversion report entries must have string severity/construct/message")
    severities = Counter(entry["severity"] for entry in entries)
    degradations = [
        {"entry_index": index, **entry}
        for index, entry in enumerate(entries)
        if DEGRADATION.search(entry["message"])
    ]
    fallback = counts["math_image"] + counts["math_raw"]
    return {
        "coverage": {
            **counts,
            "math_fallback_count": fallback,
            "math_fallback_rate": fallback / counts["math_total"] if counts["math_total"] else None,
            "math_native_rate": counts["math_omml"] / counts["math_total"] if counts["math_total"] else None,
        },
        "entry_counts": {
            **{severity: severities[severity] for severity in ("info", "warning", "error")},
            **dict(sorted(severities.items())), "total": len(entries),
        },
        "warnings": [entry for entry in entries if entry["severity"] == "warning"],
        "errors": [entry for entry in entries if entry["severity"] == "error"],
        "reported_degradations": {
            "entry_count": len(degradations),
            "entries": degradations,
            "classification": "message-pattern diagnostic; entries are not distinct lost source objects",
        },
        "source_construct_loss_rate": None,
        "source_construct_loss_status": "unknown: no complete source-object oracle",
        "unreported_degradation_status": "unknown",
    }


def _docx_structure(path: Path) -> tuple[dict[str, Any], Counter]:
    parser = etree.XMLParser(resolve_entities=False, no_network=True)
    with zipfile.ZipFile(path) as archive:
        bad_member = archive.testzip()
        if bad_member:
            raise ValueError(f"DOCX CRC failure: {bad_member}")
        names = archive.namelist()
        if "word/document.xml" not in names:
            raise ValueError("DOCX has no word/document.xml")
        parts = sorted(name for name in names if STORY_PART.fullmatch(name))
        totals: Counter = Counter()
        strings = []
        part_details = []
        for name in parts:
            root = etree.fromstring(archive.read(name), parser)
            word = root.xpath("//w:t/text()", namespaces=NS)
            math = root.xpath("//m:t/text()", namespaces=NS)
            ordered_text = "".join(root.xpath("//w:t/text() | //m:t/text()", namespaces=NS))
            strings.append(ordered_text)
            detail = {
                "part": name,
                "word_text_characters": sum(map(len, word)),
                "math_text_characters": sum(map(len, math)),
                "omml_equations": len(root.xpath("//m:oMath", namespaces=NS)),
                "native_tables": len(root.xpath("//w:tbl", namespaces=NS)),
                "paragraphs": len(root.xpath("//w:p", namespaces=NS)),
                "text_boxes": len(root.xpath("//w:txbxContent", namespaces=NS)),
                "sections": len(root.xpath("//w:sectPr", namespaces=NS)),
            }
            totals.update({key: value for key, value in detail.items() if key != "part"})
            part_details.append(detail)
        combined = "".join(strings)
        native = Counter(normalized(combined))
        result = {
            "zip_valid": True,
            **dict(totals),
            "normalized_native_characters": sum(native.values()),
            "cid_literal_count": len(re.findall(r"\(cid:\d+\)", combined)),
            "embedded_media": sum(name.startswith("word/media/") and not name.endswith("/") for name in names),
            "embedded_fonts": sum(name.startswith("word/fonts/") and not name.endswith("/") for name in names),
            "story_parts": part_details,
            "text_scope": "w:t and m:t in document, footnotes, endnotes, headers and footers; excludes comments and field instructions",
            "visibility_status": "XML text presence only; hidden/inherited formatting and actual rendered visibility are not certified",
        }
    return result, native


def summarize_conversion(
    report_path: Path, docx_path: Path, reference_pdf: Path | None = None
) -> dict[str, Any]:
    """Read actual outputs. Missing/malformed inputs raise; they never become zero loss."""
    report_path, docx_path = Path(report_path), Path(docx_path)
    result: dict[str, Any] = {
        "schema_version": 1,
        "inputs": {"conversion_report": _identity(report_path), "docx": _identity(docx_path)},
        "conversion": _conversion_report(report_path),
    }
    result["docx"], native = _docx_structure(docx_path)
    result["reference_text_diagnostic"] = None
    if reference_pdf is not None:
        reference_pdf = Path(reference_pdf)
        result["inputs"]["reference_pdf"] = _identity(reference_pdf)
        counts, _ = pdf_counts(reference_pdf)
        diagnostic = coverage(sum(counts, Counter()), native)
        result["reference_text_diagnostic"] = {
            **diagnostic,
            "reference_pages": len(counts),
            "kind": "normalized_character_multiset_only",
            "loss_rate_diagnostic": 1.0 - diagnostic["coverage"],
            "certifies_reading_order_or_semantics": False,
            "notes": [
                "OMML m:t is included, so native mathematics is not omitted merely for using OMML.",
                "Printed repeated headers, dynamic field results, text inside images and alternate equation representations can change character counts.",
                "Character deficits are not an exact count of lost source constructs or proof of rendered missing glyphs.",
            ],
        }
    result["limitations"] = [
        "Reported math paths count only math nodes recognized by the converter; unsupported/unparsed source objects may not have a known denominator.",
        "Reported degradation entries are retained evidence, not a complete oracle of every visual or semantic degradation.",
        "ZIP/XML structure and text presence do not certify target-renderer layout, editable drawing semantics or correct formula meaning.",
        "Human repair need remains unknown until a separate explicit review record is supplied.",
    ]
    return result


def _stage_status(value: Any) -> str:
    if isinstance(value, dict):
        value = value.get("status")
    if value in ("passed", "success", "succeeded", "ok"):
        return "passed"
    if value in ("failed", "error", "timeout", "timed_out"):
        return "failed"
    if value in ("skipped", "blocked"):
        return "skipped"
    if value in (None, "not_run", "pending"):
        return "not_run"
    return "unknown"


def _legacy_acceptance_passed(case: dict[str, Any]) -> bool | None:
    for key in ("acceptance", "acceptance_report", "verification"):
        value = case.get(key)
        if isinstance(value, dict) and isinstance(value.get("passed"), bool):
            return value["passed"]
    return None


def _machine_acceptance_passed(case: dict[str, Any]) -> bool | None:
    acceptance = case.get("acceptance")
    if isinstance(acceptance, dict) and "machine_passed" in acceptance:
        value = acceptance["machine_passed"]
        return value if isinstance(value, bool) else None
    return _legacy_acceptance_passed(case)


def _final_product_acceptance_passed(case: dict[str, Any]) -> bool | None:
    acceptance = case.get("acceptance")
    if isinstance(acceptance, dict) and isinstance(acceptance.get("passed"), bool):
        return acceptance["passed"]
    return None


def _review(case: dict[str, Any]) -> tuple[bool | None, float | None]:
    review = case.get("manual_review")
    if not isinstance(review, dict) or review.get("status") != "reviewed":
        return None, None
    if not isinstance(review.get("repair_needed"), bool):
        return None, None
    if not isinstance(review.get("reviewer"), str) or not review["reviewer"].strip():
        return None, None
    minutes = review.get("minutes")
    if (isinstance(minutes, bool) or not isinstance(minutes, (int, float))
            or not math.isfinite(minutes) or minutes < 0):
        minutes = None
    return review["repair_needed"], minutes


def _aggregate_character_diagnostics(case_results: list[dict[str, Any]]) -> dict[str, Any]:
    """Weight known character multisets; missing diagnostics remain unknown."""
    keys = ("reference_characters", "candidate_characters", "missing_characters", "extra_characters")
    counts: Counter = Counter()
    known = deficit_documents = extra_documents = 0
    for case in case_results:
        metrics = case.get("metrics")
        diagnostic = metrics.get("reference_text_diagnostic") if isinstance(metrics, dict) else None
        if not isinstance(diagnostic, dict) or diagnostic.get("kind") != "normalized_character_multiset_only":
            continue
        if any(isinstance(diagnostic.get(key), bool) or not isinstance(diagnostic.get(key), int) or diagnostic[key] < 0 for key in keys):
            continue
        reference, candidate, missing, extra = (diagnostic[key] for key in keys)
        if missing > reference or extra > candidate or reference - missing != candidate - extra:
            continue
        counts.update({key: diagnostic[key] for key in keys})
        known += 1
        deficit_documents += missing > 0
        extra_documents += extra > 0
    total = len(case_results)
    reference, candidate = counts["reference_characters"], counts["candidate_characters"]
    return {
        "kind": "normalized_character_multiset_only",
        "documents_known": known,
        "documents_unknown": total - known,
        "known_document_rate_all_documents": known / total if total else None,
        **{f"{key}_known_documents": counts[key] for key in keys},
        "documents_with_character_deficit": deficit_documents,
        "documents_with_extra_characters": extra_documents,
        "weighted_missing_rate_reference_characters": counts["missing_characters"] / reference if reference else None,
        "weighted_extra_rate_candidate_characters": counts["extra_characters"] / candidate if candidate else None,
        "source_construct_loss_rate": None,
        "certifies_reading_order_or_semantics": False,
        "note": ("Character-multiset proxy over known diagnostics only, weighted by reference/candidate character totals, not mean document rates. "
                 "Missing and extra characters are counted separately and cannot cancel. Failed/missing/invalid diagnostics remain unknown; "
                 "this is not a source-construct loss rate or proof of rendered visibility."),
    }


def aggregate_cases(case_results: list[dict[str, Any]]) -> dict[str, Any]:
    """Aggregate all supplied cases, including compile/conversion/export failures.

    A conclusive human review requires status=reviewed, a Boolean repair_needed,
    and a nonempty reviewer. Rates are assertions in those records, not an
    automatic proof that a human actually performed the review.
    """
    total = len(case_results)
    stage_names = sorted({stage for case in case_results for stage in case.get("stages", {})})
    stage_counts = {}
    for stage in stage_names:
        counts = Counter(_stage_status(case.get("stages", {}).get(stage)) for case in case_results)
        stage_counts[stage] = {
            **{status: counts[status] for status in ("passed", "failed", "skipped", "not_run", "unknown")},
            "passed_rate_all_documents": counts["passed"] / total if total else None,
        }
    acceptance = Counter(
        "passed" if _machine_acceptance_passed(case) is True else
        "failed" if _machine_acceptance_passed(case) is False else "unknown"
        for case in case_results
    )
    product_acceptance = Counter(
        "passed" if _final_product_acceptance_passed(case) is True else
        "failed" if _final_product_acceptance_passed(case) is False else "unknown"
        for case in case_results
    )
    reviewed = [_review(case) for case in case_results]
    repair = sum(needed is True for needed, _ in reviewed)
    no_repair = sum(needed is False for needed, _ in reviewed)
    reviewed_count = repair + no_repair
    unknown = total - reviewed_count
    known_minutes = [minutes for _, minutes in reviewed if minutes is not None]
    math_counts: Counter = Counter()
    reported_metrics = 0
    for case in case_results:
        metrics = case.get("metrics")
        conversion = metrics.get("conversion") if isinstance(metrics, dict) else None
        values = conversion.get("coverage") if isinstance(conversion, dict) else None
        if not isinstance(values, dict):
            continue
        keys = ("math_total", "math_omml", "math_image", "math_raw")
        if any(isinstance(values.get(key), bool) or not isinstance(values.get(key), int) or values[key] < 0 for key in keys):
            continue
        if values["math_total"] != sum(values[key] for key in keys[1:]):
            continue
        math_counts.update({key: values[key] for key in keys})
        reported_metrics += 1
    math_total = math_counts["math_total"]
    return {
        "schema_version": 1,
        "documents_total": total,
        "stage_counts": stage_counts,
        "machine_acceptance": {
            **{status: acceptance[status] for status in ("passed", "failed", "unknown")},
            "passed_rate_all_documents": acceptance["passed"] / total if total else None,
            "note": "Machine checks are not equivalent to human semantic/layout acceptance.",
        },
        "final_product_acceptance": {
            **{status: product_acceptance[status] for status in ("passed", "failed", "unknown")},
            "passed_rate_all_documents": product_acceptance["passed"] / total if total else None,
            "note": "Only explicit acceptance.passed is counted here; machine_passed and unreviewed outcomes remain separate.",
        },
        "reported_math": {
            "documents_with_metrics": reported_metrics,
            "documents_without_metrics": total - reported_metrics,
            **{key: math_counts[key] for key in ("math_total", "math_omml", "math_image", "math_raw")},
            "fallback_rate_recognized_math": (math_counts["math_image"] + math_counts["math_raw"]) / math_total if math_total else None,
            "note": "Only converter-recognized math in available valid reports; failed/missing reports are not zero-fallback documents.",
        },
        "reference_text_diagnostic": _aggregate_character_diagnostics(case_results),
        "manual_review": {
            "reviewed_conclusive": reviewed_count,
            "unreviewed_or_incomplete": unknown,
            "review_coverage_rate": reviewed_count / total if total else None,
            "repair_needed": repair,
            "repair_not_needed": no_repair,
            "repair_rate_reviewed_only": repair / reviewed_count if reviewed_count else None,
            "repair_rate_all_documents_lower_bound": repair / total if total else None,
            "repair_rate_all_documents_upper_bound": (repair + unknown) / total if total else None,
            "recorded_repair_minutes_total": sum(known_minutes) if known_minutes else None,
            "documents_with_recorded_minutes": len(known_minutes),
            "note": "Failures remain in documents_total. Unknown reviews are not treated as no repair; bounds range over their unknown outcomes.",
        },
        "machine_passed_and_reviewed_no_repair": sum(
            _machine_acceptance_passed(case) is True and _review(case)[0] is False for case in case_results
        ),
        "certifies_general_conversion_reliability": False,
    }
