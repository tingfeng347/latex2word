"""Bind manual judgments to the exact evaluated input and output files."""
import hashlib
import json
import math
from pathlib import Path

from run_files import sha256, utc_now, write_json
from .project import snapshot


def review_inputs(base, tree_sha256, reference):
    docx = base / "converted.docx"
    exported = base / "target-export.pdf"
    return {
        "input_tree_sha256": tree_sha256,
        "docx_sha256": sha256(docx) if docx.exists() else None,
        "reference_pdf_sha256": sha256(reference) if reference else None,
        "exported_pdf_sha256": sha256(exported) if exported.exists() else None,
    }


def review_passed(machine_passed, review):
    if not machine_passed:
        return False
    if review["status"] != "reviewed":
        return None
    return not review["repair_needed"]


def empty_review():
    return {"status": "unreviewed", "repair_needed": None, "minutes": None, "reviewer": None, "notes": ""}


def validate_review(review, identities):
    if not review or review.get("status") == "unreviewed":
        return empty_review()
    reviewer = review.get("reviewer")
    if (review.get("status") != "reviewed" or type(review.get("repair_needed")) is not bool
            or not isinstance(reviewer, str) or not reviewer.strip()):
        raise ValueError("reviewed record requires named reviewer and boolean repair_needed")
    if review.get("inputs") != identities:
        raise ValueError("manual review does not match these exact input/DOCX/PDF hashes")
    minutes = review.get("minutes")
    if minutes is not None and (not isinstance(minutes, (int, float)) or isinstance(minutes, bool)
                                or not math.isfinite(minutes) or minutes < 0):
        raise ValueError("review minutes must be non-negative or null")
    return {**empty_review(), **review}


def adjudicate(run_dir, review_path):
    """Import review into an existing run, never rerendering/reconverting its artifacts."""
    from blind_metrics import aggregate_cases
    run_dir, review_path = Path(run_dir).resolve(), Path(review_path).resolve()
    raw = review_path.read_bytes()
    reviews = json.loads(raw)
    review_file = {"path": str(review_path), "sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw)}
    report_path = run_dir / "batch-report.json"
    report = json.loads(report_path.read_text()) if report_path.exists() else None
    case_paths = [run_dir / row["id"] / "result.json" for row in report["results"]] if report else [run_dir / "result/result.json"]
    results = []
    for path in case_paths:
        result = json.loads(path.read_text())
        review = reviews.get("cases", {}).get(result["id"])
        if review is not None:
            try:
                base = path.parent
                reference = result["stages"]["reference"].get("result", {}).get("pdf", {}).get("path")
                identities = review_inputs(base, snapshot(base / "project")["tree_sha256"], reference)
                if identities != result.get("review_template", {}).get("inputs"):
                    raise ValueError("stored run artifacts changed since evaluation")
                result["manual_review"] = validate_review(review, identities)
                result.pop("manual_review_error", None)
            except (ValueError, OSError, KeyError) as error:
                result["manual_review"] = {"status": "unreviewed", "repair_needed": None, "minutes": None}
                result["manual_review_error"] = str(error)
            machine = result["acceptance"]["machine_passed"]
            result["acceptance"]["passed"] = review_passed(machine, result["manual_review"])
            result["review_import"] = {"at": utc_now(), "source": review_file}
            write_json(path, result)
        results.append(result)
    if report:
        report.update({"results": results, "aggregate": aggregate_cases(results), "reviewed_at": utc_now()})
        write_json(report_path, report)
    return results
