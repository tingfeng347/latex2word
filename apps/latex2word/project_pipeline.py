#!/usr/bin/env python3
"""Trusted local LaTeX project/ZIP -> DOCX -> target PDF -> measured acceptance.

This is a local evaluation harness, not a hostile-TeX sandbox or HTTP service.
Typography adjustments are reviewed by the current agent against measured exports.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import importlib.metadata
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import subprocess
import sys
import time

from pipeline import APP_DIR, ROOT, STAGES
from pipeline.native_bibliography import calibrate_bibliography
from pipeline.native_input import prepare_native_input, prepare_resolved_layout
from pipeline.native_layout import calibrate_layout
from pipeline.project import choose_engine, prepare, snapshot
from pipeline.reference import compile_reference, pdf_info
from pipeline.review import adjudicate, empty_review, review_inputs, review_passed, validate_review
from pipeline.runtime import DATE_POLICY, evaluation_environment, run_process
from run_files import file_info, sha256, utc_now, write_json


class PipelineInterrupted(BaseException):
    """Like KeyboardInterrupt, propagate through optional measurement fallbacks."""
    def __init__(self, signum):
        self.signum = signum
        super().__init__(f"pipeline interrupted by signal {signum}")


@contextmanager
def interruption_signals():
    """Unwind the active stage so its isolated subprocess can be reaped."""
    def interrupt(signum, _frame):
        raise PipelineInterrupted(signum)
    previous = {sig: signal.signal(sig, interrupt) for sig in (signal.SIGTERM, signal.SIGINT)}
    try:
        yield
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)


def renderer_command(args):
    if args.renderer_command:
        command = json.loads(args.renderer_command)
        if not isinstance(command, list) or not command or any(not isinstance(x, str) for x in command):
            raise ValueError("renderer command must be a JSON array of argument strings")
        label = args.renderer_label or "external-unverified"
    else:
        command = [sys.executable, str(APP_DIR / "export_wps_pdf.py"), "{input}", "{output}", "--timeout", str(args.timeout), "--report", "{report}"]
        label = "wps-macos-native-ui"
    if not any("{input}" in x for x in command) or not any("{output}" in x for x in command):
        raise ValueError("renderer argv requires {input} and {output}")
    return {"label": label, "argv_template": command, "provenance": "target-adapter-report-required" if not args.renderer_command else "user-configured-external-command"}


def write_progress(path, result, current_stage=None, completed=False):
    """Publish only JSON-safe stage state, never a partially built result."""
    if path is None:
        return
    value = {"schema_version": 1, "id": result["id"], "updated_at": utc_now(),
             "current_stage": current_stage, "status": "completed" if completed else "running",
             "stages": {name: {key: value for key, value in state.items()
                               if key in ("status", "seconds", "error", "reason")}
                        for name, state in result["stages"].items()}}
    if completed:
        value["finished_at"] = result.get("finished_at")
    write_json(path, value)


def stage(result, name, operation, progress_path=None):
    start = time.monotonic()
    result["stages"][name] = {"status": "running"}
    write_progress(progress_path, result, name)
    try:
        value = operation()
        result["stages"][name] = {"status": "passed", "seconds": round(time.monotonic() - start, 3), "result": value}
        return value
    except PipelineInterrupted as error:
        result["stages"][name] = {"status": "interrupted", "seconds": round(time.monotonic() - start, 3), "error": str(error)}
        raise
    except Exception as error:
        result["stages"][name] = {"status": "failed", "seconds": round(time.monotonic() - start, 3), "error": f"{type(error).__name__}: {error}"}
        return None
    finally:
        write_progress(progress_path, result)


def run_project(source, out, args, case=None, manual=None, exposure=None):
    case, out = case or {}, Path(out).resolve()
    if Path(source).is_dir() and out.is_relative_to(Path(source).resolve()):
        raise ValueError("output must be outside input project")
    out.mkdir(parents=True, exist_ok=False)
    result = {
        "schema_version": 1, "id": case.get("id", "project"), "started_at": utc_now(),
        "mode": args.mode, "source": str(Path(source).resolve()), "exposure": exposure,
        "stages": {name: {"status": "not_run"} for name in STAGES},
        "manual_review": {"status": "unreviewed", "repair_needed": None, "minutes": None},
        "acceptance": {"passed": False, "machine_passed": False},
    }
    write_progress(out / "progress.json", result)
    try:
        _run_project(source, out, args, case, manual, result)
    except PipelineInterrupted as error:
        result["pipeline_error"] = str(error)
        result["interrupted"] = True
        result["acceptance"] = {"passed": False, "machine_passed": False}
        raise
    except Exception as error:
        result["pipeline_error"] = f"{type(error).__name__}: {error}"
        result["acceptance"] = {"passed": False, "machine_passed": False}
    finally:
        for name in STAGES:
            if result["stages"][name]["status"] == "not_run":
                result["stages"][name] = {"status": "skipped", "reason": "required upstream artifact unavailable"}
        result["finished_at"] = utc_now()
        write_json(out / "result.json", result)
        write_progress(out / "progress.json", result, completed=True)
    return result


def validate_receipt(path, docx, exported, native_wps):
    if not path.is_file():
        return {"verified": False, "reason": "renderer did not provide an application receipt"}
    receipt = json.loads(path.read_text())
    app = receipt.get("application", {})
    valid = (receipt.get("schema_version") == 1 and receipt.get("status") == "passed"
             and receipt.get("method") in ("native-ui-export", "native-api-export")
             and bool(app.get("bundle_id")) and bool(app.get("version"))
             and receipt.get("input", {}).get("sha256") == sha256(docx)
             and receipt.get("output", {}).get("sha256") == sha256(exported)
             and receipt.get("output", {}).get("pages") == pdf_info(exported)["pages"])
    if native_wps:
        valid = valid and app.get("bundle_id") == "com.kingsoft.wpsoffice.mac"
    if not valid:
        raise ValueError("renderer receipt does not bind this input/output and target application")
    return {"verified": True, "receipt": file_info(path), "application": app, "method": receipt["method"], "trust": "local adapter report; not cryptographic attestation of the desktop application"}


def freeze_tooling(args, identity):
    args.converter_sha256 = identity["converter"].get("sha256")
    args.frozen_tooling = [identity[key] for key in ("runner", "verifier") if key in identity]
    args.frozen_tooling += list(identity.get("supporting_scripts", {}).values())


def assert_frozen_tooling(args):
    for item in getattr(args, "frozen_tooling", []):
        if sha256(item["path"]) != item["sha256"]:
            raise ValueError(f"evaluation script changed during this frozen run: {item['path']}")


FONT_OPTIONS = ("main_font", "cjk_main_font", "cjk_sans_font", "cjk_mono_font", "mono_font")
MATH_SYMBOL_OPTIONS = {"math_bold_style": ("tex", "iso"),
                       "math_sans_style": ("upright", "italic")}


def target_font_overrides(args):
    fonts = {}
    for name in FONT_OPTIONS:
        value = getattr(args, name, None)
        if value is not None:
            if not value.strip():
                raise ValueError(f"--{name.replace('_', '-')} must be a nonempty font family")
            fonts[name] = value.strip()
    return fonts


def math_symbol_overrides(args):
    choices = {}
    for name, allowed in MATH_SYMBOL_OPTIONS.items():
        value = getattr(args, name, None)
        if value is not None:
            if value not in allowed:
                raise ValueError(f"--{name.replace('_', '-')}: choose from {', '.join(allowed)}")
            choices[name] = value
    return choices


def _run_project(source, out, args, case, manual, result):
    assert_frozen_tooling(args)
    def run_stage(name, operation):
        return stage(result, name, operation, progress_path=out / "progress.json")
    project = out / "project"
    prepared = run_stage("prepare", lambda: prepare(source, project, case.get("main") or args.main, case.get("frozen_input")))
    if prepared:
        main, tree = prepared
        result["stages"]["prepare"]["result"] = {"main": main.relative_to(project).as_posix(), **tree}
        result["input_tree_sha256"] = tree["tree_sha256"]
        engine = case.get("engine") or args.engine or choose_engine(main)
        if case.get("reference_pdf"):
            def copy_reference():
                source_ref = ROOT / case["reference_pdf"]
                if not case.get("reference_sha256") or sha256(source_ref) != case["reference_sha256"]:
                    raise ValueError("provided reference requires matching reference_sha256")
                shutil.copyfile(source_ref, out / "reference.pdf")
                return {"provided_reference": True, "pdf": pdf_info(out / "reference.pdf")}
            reference = run_stage("reference", copy_reference)
        else:
            reference = run_stage("reference", lambda: compile_reference(project, main, out / "reference-build", engine, args.timeout))
        ref_pdf = Path(reference["pdf"]["path"]) if reference else None
        docx, report, exported = out / "converted.docx", out / "conversion-report.json", out / "target-export.pdf"
        def convert():
            expected = getattr(args, "converter_sha256", None)
            if args.mode == "native" and expected and sha256(args.converter) != expected:
                raise ValueError("converter binary changed since the run was frozen")
            conversion_main = main
            if args.mode == "native":
                input_record = result["conversion_input"] = {}
                conversion_main = prepare_native_input(
                    project, main, out / "reference-build", out / "conversion-project",
                    reference, tree, input_record)
                command = [args.converter, "convert", conversion_main, "-o", docx, "--report", report]
                font_overrides = target_font_overrides(args)
                input_record["font_overrides"] = font_overrides
                for name, family in font_overrides.items():
                    command += ["--" + name.replace("_", "-"), family]
                symbol_overrides = math_symbol_overrides(args)
                input_record["math_symbol_overrides"] = symbol_overrides
                for name, value in symbol_overrides.items():
                    command += ["--" + name.replace("_", "-"), value]
                if getattr(args, "lang", None):
                    command += ["--lang", args.lang]
                    input_record["language_override"] = args.lang
                layout = (reference or {}).get("resolved_layout", {})
                if layout.get("status") == "collected":
                    metadata = layout["metadata"]
                    input_record["resolved_layout"] = {"status": "validating", "original_metadata": metadata,
                                                        "converter_confirmed": False}
                    prepared_layout = prepare_resolved_layout(project, main, conversion_main, metadata,
                        tree, input_record, out / "conversion-resolved-layout.json")
                    command += ["--resolved-layout", prepared_layout["metadata"]["path"]]
                    input_record["resolved_layout"].update({"status": "provided", **prepared_layout})
                else:
                    input_record["resolved_layout"] = {
                        "status": "static-fallback", "converter_confirmed": False,
                        "reason": layout.get("error") or
                            ("provided reference PDF has no evaluated TeX layout provenance"
                             if (reference or {}).get("provided_reference") else
                             "reference build did not provide evaluated layout metadata")}
            else:
                if not ref_pdf:
                    raise ValueError("pdf-layout mode requires successful reference build")
                command = [sys.executable, APP_DIR / "pdf_to_positioned_docx.py", ref_pdf, docx, "--report", report, "--layout-profile", args.layout_profile, "--work-dir", out / "pdf-layout-build"]
                if args.pdftoppm:
                    command += ["--pdftoppm", args.pdftoppm]
            env = evaluation_environment()
            try:
                process = run_process(command, conversion_main.parent, out / "convert.log", args.timeout, env)
            finally:
                if args.mode == "native":
                    input_record["source_unchanged_after_conversion"] = snapshot(project) == tree
                    if not input_record["source_unchanged_after_conversion"]:
                        raise ValueError("converter modified the original staged input tree")
            if args.mode == "native" and expected and sha256(args.converter) != expected:
                raise ValueError("converter binary changed during conversion")
            if not docx.is_file() or not report.is_file():
                raise ValueError("converter did not create DOCX and report")
            if args.mode == "native" and input_record["resolved_layout"]["status"] == "provided":
                entries = json.loads(report.read_text())["entries"]
                confirmed = any(entry.get("construct") == "resolved-layout" and
                                entry.get("message", "").startswith("used validated TeX layout")
                                for entry in entries)
                input_record["resolved_layout"]["converter_confirmed"] = confirmed
                if not confirmed:
                    raise ValueError("converter did not confirm use of validated resolved-layout metadata")
            if args.mode == "native" and input_record["bibliography"]["status"] == "reference-bbl-injected":
                entries = json.loads(report.read_text())["entries"]
                bibliography = input_record["bibliography"]
                messages = {entry.get("message") for entry in entries
                            if entry.get("construct") == r"\bibliography"}
                sources = bibliography.get("sources", [{"relative_path": main.stem + ".bbl"}])
                confirmations = []
                for source in sources:
                    stem = Path(source["relative_path"]).stem
                    if stem == main.stem:
                        expected = "used the .bbl (formatted .bst output)"
                    else:
                        scope = stem[len(main.stem) + 1:] if stem.startswith(main.stem + "-appendix-") else stem
                        expected = f"used independent .bbl for scope {scope}"
                    confirmations.append({"relative_path": source["relative_path"],
                                          "converter_confirmed": expected in messages})
                bibliography["source_confirmations"] = confirmations
                confirmed = all(item["converter_confirmed"] for item in confirmations)
                input_record["bibliography"]["converter_confirmed"] = confirmed
                if not confirmed:
                    raise ValueError("converter did not confirm use of the injected reference bibliography")
            if args.mode == "native" and ref_pdf:
                if sha256(ref_pdf) != reference["pdf"]["sha256"]:
                    raise ValueError("reference PDF changed before native style measurement")
                input_record["bibliography_layout"] = calibrate_bibliography(docx, ref_pdf)
                if getattr(args, 'native_layout', 'reference') == 'reference':
                    input_record['native_layout'] = calibrate_layout(docx, ref_pdf, font_overrides=font_overrides)
                    if sha256(ref_pdf) != reference['pdf']['sha256']:
                        raise ValueError('reference PDF changed during native style measurement')
                else:
                    input_record['native_layout'] = {'status': 'skipped', 'reason': 'source layout requested'}
            return {"process": process, "docx": file_info(docx), "report": file_info(report)}
        converted = run_stage("convert", convert)
        rendered = None
        if converted:
            def render():
                nonlocal exported
                receipt = out / "renderer-report.json"
                renderer = renderer_command(args)
                replacements = {"{input}": str(docx), "{output}": str(exported),
                                "{report}": str(receipt)}
                command = []
                for token in renderer["argv_template"]:
                    for key, value in replacements.items():
                        token = token.replace(key, value)
                    command.append(token)
                before = sha256(docx)
                process = run_process(command, out, out / "render.log", args.timeout + 15)
                if sha256(docx) != before:
                    raise ValueError("renderer modified input DOCX")
                graphic_text = None
                if args.mode == "native" and ref_pdf:
                    from native_graphic_text import apply as apply_graphic_text

                    baseline = out / "native-before-graphic-text.docx"
                    shutil.copyfile(docx, baseline)
                    try:
                        graphic_text = apply_graphic_text(
                            docx, ref_pdf, exported, out / "graphic-text-layer.json")
                    except Exception as error:
                        graphic_text = {"status": "skipped",
                                        "reason": f"{type(error).__name__}: {error}"}
                        write_json(out / "graphic-text-layer.json", graphic_text)
                    if graphic_text.get("status") == "applied" and graphic_text.get("runs"):
                        graphic_exported = out / "target-export-graphic-text.pdf"
                        replacements["{output}"] = str(graphic_exported)
                        graphic_command = []
                        for token in renderer["argv_template"]:
                            for key, value in replacements.items():
                                token = token.replace(key, value)
                            graphic_command.append(token)
                        before = sha256(docx)
                        process = run_process(graphic_command, out, out / "render.log", args.timeout + 15)
                        if sha256(docx) != before:
                            raise ValueError("renderer modified input DOCX after graphic text binding")
                        exported = graphic_exported
                pdf = pdf_info(exported)
                evidence = validate_receipt(receipt, docx, exported, not args.renderer_command)
                rendered_pdf = {"renderer": renderer, "process": process, "pdf": pdf,
                                "target_evidence": evidence, "graphic_text": graphic_text}
                if not args.renderer_command and rendered_pdf["target_evidence"]["verified"]:
                    searchable = out / "target-searchable.pdf"
                    try:
                        from wps_math_pdf import write_searchable_copy

                        recovered = write_searchable_copy(exported, searchable)
                        if recovered:
                            rendered_pdf["searchable_pdf"] = {**file_info(searchable), "recovered_mappings": recovered}
                    except Exception as error:
                        rendered_pdf["searchable_pdf_error"] = f"{type(error).__name__}: {error}"
                return rendered_pdf
            rendered = run_stage("render", render)
        verified = None
        if reference and rendered:
            def verify():
                command = [sys.executable, APP_DIR / "verify_pdf_replica.py", ref_pdf, docx, exported, "--work-dir", out / "comparison", "--report", out / "acceptance-report.json"]
                if args.mode == "native":
                    command += ["--native-semantic-text"]
                if args.pdftoppm:
                    command += ["--pdftoppm", args.pdftoppm]
                process = run_process(command, out, out / "verify.log", args.timeout, allowed=(0, 1))
                acceptance = json.loads((out / "acceptance-report.json").read_text())
                return {"process": process, "report": file_info(out / "acceptance-report.json"), "passed": acceptance["passed"], "checks": acceptance["checks"], "mean_ink_f1": acceptance["mean_ink_f1"]}
            verified = run_stage("verify", verify)
        if converted:
            def metrics():
                from blind_metrics import summarize_conversion
                value = summarize_conversion(report, docx, ref_pdf) if args.mode == "native" else {"schema_version": 1, "mode": "pdf-layout", "conversion": json.loads(report.read_text()), "limitations": ["No native semantic formulas/tables or automatic reflow."]}
                if args.mode == 'native' and reference and rendered:
                    from pipeline.native_comparison import compare
                    comparison = compare(ref_pdf, exported)
                    comparison['inputs'] = {key: file_info(path) for key, path in (
                        ('reference', ref_pdf), ('docx', docx), ('exported_pdf', exported))}
                    path = out / 'native-comparison.json'
                    write_json(path, comparison)
                    value['native_comparison'] = {'report': file_info(path), 'anchors': comparison['anchors'],
                                                  'page_delta': comparison['page_delta']}
                write_json(out / "metrics.json", value)
                return value
            result["metrics"] = run_stage("metrics", metrics)
        identities = review_inputs(out, tree["tree_sha256"], ref_pdf)
        assert_frozen_tooling(args)
        result["toolchain_integrity"] = {"verified": bool(getattr(args, "frozen_tooling", [])), "checked_at": utc_now()}
        try:
            result["manual_review"] = validate_review(manual, identities)
        except ValueError as error:
            result["manual_review_error"] = str(error)
        result["review_template"] = {**empty_review(), "inputs": identities}
        machine = bool(verified and verified["passed"] and rendered["target_evidence"]["verified"] and all(result["stages"][n]["status"] == "passed" for n in STAGES))
        # Semantic degradation cannot be rescued by visual similarity.
        if args.mode == "native" and result.get("metrics"):
            converted_metrics = result["metrics"]["conversion"]
            cov, counts = converted_metrics["coverage"], converted_metrics["entry_counts"]
            degraded = bool(cov.get("math_raw", 0) or cov.get("math_image", 0) or counts["warning"] or counts["error"])
            result["acceptance"]["reported_semantic_degradation"] = degraded
            machine = machine and not degraded
        result["acceptance"]["machine_passed"] = machine
        result["acceptance"]["passed"] = review_passed(machine, result["manual_review"])


def supporting_scripts():
    """Freeze both conversion paths, excluding the HTTP UI and tests."""
    separate = {"project_pipeline.py", "project_server.py", "verify_pdf_replica.py"}
    paths = [p for p in APP_DIR.glob("*.py") if p.name not in separate]
    paths.extend((APP_DIR / "pipeline").rglob("*.py"))
    paths.append(APP_DIR / "wps_quality_capture.swift")
    paths.extend(p for p in (APP_DIR / "assets/wps-quality").glob("high-*")
                 if p.suffix in {".png", ".json"})
    return {p.relative_to(APP_DIR).as_posix(): file_info(p) for p in sorted(paths) if p.is_file()}


def provenance(args):
    def git(*argv):
        return subprocess.run(["git", *argv], cwd=ROOT, capture_output=True).stdout
    converter = Path(args.converter).resolve()
    versions = {}
    for package in ("fonttools", "lxml", "numpy", "pdfminer.six", "pdfplumber", "Pillow", "pypdf", "pypdfium2", "python-docx"):
        try:
            versions[package] = importlib.metadata.version(package)
        except importlib.metadata.PackageNotFoundError:
            versions[package] = None
    tool_versions = {}
    for tool in ("pdflatex", "xelatex", "lualatex", "bibtex", "biber", "makeindex", "makeglossaries", "epstopdf", "gs"):
        executable = shutil.which(tool)
        if executable:
            try:
                process = subprocess.run([executable, "--version"], capture_output=True, text=True, timeout=5)
                tool_versions[tool] = {"path": executable, "version": process.stdout.splitlines()[0] if process.stdout else None, "exit_code": process.returncode}
            except (OSError, subprocess.TimeoutExpired) as error:
                tool_versions[tool] = {"path": executable, "error": str(error)}
        else:
            tool_versions[tool] = None
    return {
        "created_at": utc_now(),
        "python": sys.version,
        "platform": platform.platform(),
        "python_packages": versions,
        "tex_tools": tool_versions,
        "date_policy": DATE_POLICY.copy(),
        "git_head": git("rev-parse", "HEAD").decode().strip(),
        "git_status": git("status", "--short").decode(),
        "tracked_diff_sha256": hashlib.sha256(git("diff", "HEAD")).hexdigest(),
        "converter": file_info(converter) if converter.is_file() else {"path": str(converter), "missing": True},
        "runner": file_info(Path(__file__)),
        "verifier": file_info(APP_DIR / "verify_pdf_replica.py"),
        "supporting_scripts": supporting_scripts(),
        "renderer": renderer_command(args),
        "mode": args.mode,
        "layout_profile": args.layout_profile,
        "native_layout": getattr(args, 'native_layout', 'reference') if args.mode == 'native' else None,
        "font_overrides": target_font_overrides(args),
        "language_override": getattr(args, "lang", None),
        "scope": "Trusted local projects through CLI or loopback-only workbench; no hostile-TeX sandbox or automatic engine repair.",
    }


@contextmanager
def corpus_lock(path):
    try:
        descriptor = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError:
        raise ValueError(f"corpus evaluation already locked: {path}; inspect owner before removing stale lock")
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as lock:
            json.dump({"pid": os.getpid(), "at": utc_now()}, lock)
        yield
    finally:
        Path(path).unlink(missing_ok=True)


def validate_manifest(manifest):
    if manifest.get("schema_version") != 1 or not manifest.get("cases") or not manifest.get("frozen_at"):
        raise ValueError("nonempty version-1 corpus frozen before conversion required")
    frozen_at = datetime.fromisoformat(manifest["frozen_at"].replace("Z", "+00:00"))
    if frozen_at.tzinfo is None or frozen_at > datetime.now(timezone.utc):
        raise ValueError("corpus freeze must be a timezone-aware past timestamp")
    ids = [case["id"] for case in manifest["cases"]]
    if len(set(ids)) != len(ids) or any(not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", name) for name in ids):
        raise ValueError("case ids must be unique safe directory names")
    for case in manifest["cases"]:
        frozen, exposure = case.get("frozen_input", {}), case.get("exposure", {})
        files = frozen.get("files")
        if not files or not re.fullmatch(r"[0-9a-f]{64}", frozen.get("tree_sha256", "")):
            raise ValueError(f"{case['id']}: complete frozen input hashes required")
        if exposure.get("frozen_before_first_conversion") is not True:
            raise ValueError(f"{case['id']}: pre-conversion freeze declaration required")
        if case.get("engine") not in (None, "pdflatex", "xelatex", "lualatex"):
            raise ValueError(f"{case['id']}: unsupported TeX engine")
    trees = [case["frozen_input"]["tree_sha256"] for case in manifest["cases"]]
    if len(set(trees)) != len(trees):
        raise ValueError("duplicate frozen project trees cannot count as distinct blind cases")
    return ids


def batch(manifest_path, out, args):
    (ROOT / "corpus").mkdir(exist_ok=True)
    with corpus_lock(ROOT / "corpus/.evaluation.lock"):
        return _batch(manifest_path, out, args)


def _batch(manifest_path, out, args):
    from blind_metrics import aggregate_cases
    manifest_path, out = Path(manifest_path).resolve(), Path(out).resolve()
    # The ledger, report and frozen file must describe the exact bytes parsed,
    # even if the caller edits the original manifest while tools are detected.
    manifest_bytes = manifest_path.read_bytes()
    manifest = json.loads(manifest_bytes)
    manifest_sha256 = hashlib.sha256(manifest_bytes).hexdigest()
    ids = validate_manifest(manifest)
    out.mkdir(parents=True, exist_ok=False)
    identity = provenance(args)
    freeze_tooling(args, identity)
    write_json(out / "run-provenance.json", identity)
    (out / "frozen-manifest.json").write_bytes(manifest_bytes)
    reviews = json.loads(Path(args.manual_review).read_text()) if args.manual_review else {"cases": {}}
    ledger_path = ROOT / "corpus/exposure-ledger.json"
    ledger = json.loads(ledger_path.read_text()) if ledger_path.exists() else {"schema_version": 1, "events": []}
    results = []
    for case in manifest["cases"]:
        tree_sha256 = case["frozen_input"]["tree_sha256"]
        previous = sum(
            event.get("input_tree_sha256") == tree_sha256
            or (event.get("manifest_sha256") == manifest_sha256 and event["id"] == case["id"])
            for event in ledger["events"]
        )
        eligible = not previous and not case.get("exposure", {}).get("debug_modified", True)
        exposure = {
            "blind_eligible_at_run_start": eligible,
            "absolute_unseen_claim": False,
            "reason": "first recorded run after freeze" if eligible else "previously exposed or not declared unmodified",
            "previous_events": previous,
        }
        ledger["events"].append({
            "id": case["id"], "input_tree_sha256": tree_sha256, "at": utc_now(), "run": str(out),
            "manifest_sha256": manifest_sha256, "converter": identity["converter"],
            "exposure": exposure, "event": "evaluation_started",
        })
        write_json(ledger_path, ledger)
        print(f"[{case['id']}] starting ({'first blind run' if eligible else 'retest'})", flush=True)
        try:
            result = run_project(ROOT / case["project_path"], out / case["id"], args, case, reviews.get("cases", {}).get(case["id"]), exposure)
        except Exception as error:
            result = {
                "id": case["id"], "exposure": exposure,
                "stages": {n: {"status": "failed" if n == "prepare" else "skipped"} for n in STAGES},
                "pipeline_error": f"{type(error).__name__}: {error}",
                "acceptance": {"passed": False, "machine_passed": False},
                "manual_review": {"status": "unreviewed", "repair_needed": None},
            }
            write_json(out / case["id"] / "result.json", result)
        results.append(result)
        write_json(out / "batch-report.json", {
            "schema_version": 1, "corpus_id": manifest["corpus_id"], "manifest_sha256": manifest_sha256,
            "planned_documents": len(ids), "complete": len(results) == len(ids), "mode": args.mode,
            "results": results, "aggregate": aggregate_cases(results),
        })
        print(f"[{case['id']}] machine={result['acceptance']['machine_passed']} accepted={result['acceptance']['passed']}", flush=True)
    write_json(out / "manual-review-template.json", {"schema_version": 1, "cases": {r["id"]: r.get("review_template", {"status": "unreviewed", "repair_needed": None}) for r in results}})
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("project", "batch", "review"))
    parser.add_argument("input", type=Path, help="complete directory/ZIP, or frozen corpus manifest")
    parser.add_argument("--out", type=Path, help="new run directory, never reused (not used with review)")
    parser.add_argument("--main", help="main .tex relative to project root; required if ambiguous")
    parser.add_argument("--reference-pdf", type=Path, help="use the supplied original PDF as the project comparison reference")
    parser.add_argument("--engine", choices=("pdflatex", "xelatex", "lualatex"))
    parser.add_argument("--converter", type=Path, default=ROOT / "target/debug/tex2word")
    parser.add_argument("--mode", choices=("native", "pdf-layout"), default="native")
    parser.add_argument('--native-layout', choices=('reference', 'source'), default='reference',
                        help='measure native layout against the reference PDF or retain the pre-layout DOCX')
    parser.add_argument("--layout-profile", choices=("portable", "wps-mac"), default="portable")
    for name in FONT_OPTIONS:
        parser.add_argument("--" + name.replace("_", "-"), help="explicit target font family override (native mode)")
    for name, choices in MATH_SYMBOL_OPTIONS.items():
        parser.add_argument("--" + name.replace("_", "-"), choices=choices,
                            help="explicit independent unicode-math symbol override (native mode); omitted peer uses TeX default")
    parser.add_argument("--lang", help="explicit target document language, e.g. ja-JP (native mode)")
    parser.add_argument("--renderer-command", help='JSON argv template containing {input}/{output}; no shell')
    parser.add_argument("--renderer-label", help="user-provided external renderer label")
    parser.add_argument("--pdftoppm", default=os.environ.get("PDFTOPPM") or shutil.which("pdftoppm"))
    parser.add_argument("--timeout", type=int, default=180, help="per-process timeout seconds")
    parser.add_argument("--manual-review", type=Path, help="review JSON bound to exact artifact hashes")
    args = parser.parse_args()
    if args.reference_pdf and args.kind != "project":
        parser.error("--reference-pdf requires project mode")
    try:
        fonts = target_font_overrides(args)
        symbols = math_symbol_overrides(args)
    except ValueError as error:
        parser.error(str(error))
    if args.mode != "native" and (fonts or args.lang):
        parser.error("font and language overrides require --mode native")
    if args.mode != "native" and symbols:
        parser.error("math symbol style overrides require --mode native")
    if args.mode != 'native' and args.native_layout != 'reference':
        parser.error('--native-layout source requires --mode native')
    if args.timeout <= 0:
        parser.error("timeout must be positive")
    args.converter = args.converter.resolve()
    try:
        if args.kind == "review":
            if not args.manual_review or args.out:
                raise ValueError("review requires --manual-review and takes an existing run as input, without --out")
            results = adjudicate(args.input, args.manual_review)
            args.out = args.input
        elif not args.out:
            raise ValueError("project/batch requires --out")
        elif args.kind == "batch":
            results = batch(args.input, args.out, args)
        else:
            args.out = args.out.resolve()
            if args.input.is_dir() and args.out.is_relative_to(args.input.resolve()):
                raise ValueError("output must be outside input project")
            args.out.mkdir(parents=True, exist_ok=False)
            identity = provenance(args)
            freeze_tooling(args, identity)
            write_json(args.out / "run-provenance.json", identity)
            reviews = json.loads(args.manual_review.read_text()) if args.manual_review else {}
            case = None
            if args.reference_pdf:
                original_pdf = args.reference_pdf.resolve()
                case = {"reference_pdf": str(original_pdf), "reference_sha256": sha256(original_pdf)}
            result = run_project(args.input, args.out / "result", args, case=case,
                                 manual=reviews.get("cases", {}).get("project"))
            write_json(args.out / "manual-review-template.json", {"schema_version": 1, "cases": {"project": result.get("review_template", {})}})
            results = [result]
        print(json.dumps({"documents": len(results), "machine_passed": sum(r["acceptance"]["machine_passed"] for r in results), "accepted": sum(r["acceptance"]["passed"] is True for r in results), "report_directory": str(args.out.resolve())}, ensure_ascii=False))
        return 0 if all(r["acceptance"]["passed"] is True for r in results) else 1
    except (ValueError, OSError, KeyError) as error:
        print(f"pipeline error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    try:
        with interruption_signals():
            exit_code = main()
    except PipelineInterrupted as error:
        print(str(error), file=sys.stderr)
        exit_code = 128 + error.signum
    raise SystemExit(exit_code)
