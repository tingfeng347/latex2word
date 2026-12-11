#!/usr/bin/env python3
"""Export DOCX through the installed macOS WPS GUI, with a bound receipt.

Usage: export_wps_pdf.py INPUT.docx OUTPUT.pdf --timeout 120 --report RECEIPT.json
No alternate renderer or pre-existing PDF is accepted as a WPS export.
"""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid
import zipfile


BUNDLE_ID = "com.kingsoft.wpsoffice.mac"


def sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def timestamp():
    return datetime.now(timezone.utc).isoformat()


def write_json(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{uuid.uuid4().hex}.tmp")
    temporary.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")
    os.replace(temporary, path)


def validate_input(path):
    if not path.is_file() or path.suffix.lower() != ".docx":
        raise ValueError("Input must be an existing DOCX file")
    with zipfile.ZipFile(path) as archive:
        if "word/document.xml" not in archive.namelist():
            raise ValueError("Input is not a Word document package")
        if archive.testzip() is not None:
            raise ValueError("Input DOCX contains a corrupt ZIP member")


def inspect_pdf(path, expected_pages, started_ns):
    from pypdf import PdfReader
    path = Path(path)
    if not path.is_file() or path.stat().st_size < 8:
        raise ValueError("WPS did not create a nonempty native PDF")
    if path.stat().st_mtime_ns < started_ns:
        raise ValueError("Native PDF is older than this export attempt")
    with path.open("rb") as stream:
        if stream.read(5) != b"%PDF-":
            raise ValueError("Native output does not have a PDF header")
    reader = PdfReader(path)
    if reader.is_encrypted:
        raise ValueError("WPS output is encrypted")
    pages = len(reader.pages)
    if pages < 1 or pages != expected_pages:
        raise ValueError(f"PDF pages ({pages}) do not match the WPS export range ({expected_pages})")
    metadata = reader.metadata or {}
    producer = str(metadata.get("/Producer", ""))
    creator = str(metadata.get("/Creator", ""))
    if "wps" not in (producer + " " + creator).lower():
        raise ValueError("PDF metadata does not identify WPS; refusing unverified renderer provenance")
    return {"pages": pages, "bytes": path.stat().st_size, "sha256": sha256(path),
            "producer": producer, "creator": creator}


def wait_for_stable_pdf(path, deadline):
    previous = None
    stable_since = None
    while time.monotonic() < deadline:
        try:
            stat = path.stat()
            current = (stat.st_size, stat.st_mtime_ns)
        except FileNotFoundError:
            current = None
        now = time.monotonic()
        if current and current[0] > 8 and current == previous:
            stable_since = stable_since or now
            if now - stable_since >= 0.5:
                return
        else:
            stable_since = None
        previous = current
        time.sleep(0.1)
    raise TimeoutError("Native WPS PDF did not finish writing before the deadline")


def validate_fresh_instance(ui, application):
    process = ui.get("process", {})
    cleanup = ui.get("instance_cleanup", {})
    before = ui.get("preexisting_pids")
    pid = ui.get("pid")
    if (ui.get("instance_mode") != "fresh"
            or type(pid) is not int or pid <= 0
            or not isinstance(before, list)
            or any(type(value) is not int or value <= 0 for value in before)
            or pid in before
            or process.get("pid") != pid
            or process.get("bundle") != BUNDLE_ID
            or process.get("path") != str(application)
            or process.get("executable") != str(application / "Contents/MacOS/wpsoffice")
            or type(process.get("launched_at")) not in (float, int)
            or cleanup.get("pid") != pid
            or cleanup.get("status") not in {"terminated", "already-exited"}
            or cleanup.get("exit_observed") is not True):
        raise ValueError("WPS UI worker did not confirm bound fresh-instance cleanup")


@contextmanager
def desktop_lock():
    import fcntl
    path = Path(tempfile.gettempdir()) / f"tex2word-wps-export-{os.getuid()}.lock"
    with path.open("a+") as stream:
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise RuntimeError("Another WPS export adapter is using the desktop") from error
        yield


def export(args):
    started = time.monotonic()
    started_ns = time.time_ns()
    deadline = started + args.timeout
    source = Path(args.input).expanduser().resolve()
    output = Path(args.output).expanduser().resolve()
    report_path = Path(args.report).expanduser().resolve() if args.report else output.with_suffix(output.suffix + ".wps.json")
    receipt = {"schema_version": 1, "status": "failed", "success": False,
               "method": "native-ui-export", "application": {"bundle_id": BUNDLE_ID},
               "input": {"path": str(source)}, "output": {"path": str(output)},
               "started_at": timestamp(), "stage": "preflight"}
    state_path = None
    previous_alarm = None
    try:
        if args.timeout < 5:
            raise ValueError("--timeout must be at least 5 seconds")
        if sys.platform == "darwin":
            def timed_out(_signum, _frame):
                raise TimeoutError("WPS adapter total deadline exceeded")
            previous_alarm = signal.signal(signal.SIGALRM, timed_out)
            signal.setitimer(signal.ITIMER_REAL, args.timeout)
        if source == output or report_path in {source, output}:
            raise ValueError("Input, output and report must use different paths")
        validate_input(source)
        receipt["input"]["sha256"] = sha256(source)
        if output.exists():
            raise ValueError("Output already exists; choose a fresh path (stale PDFs are never accepted)")
        if output.suffix.lower() != ".pdf":
            raise ValueError("Output must have a .pdf extension")
        # Fail before opening WPS if PDF validation is unavailable.
        import pypdf  # noqa: F401
        if sys.platform != "darwin":
            raise RuntimeError("This adapter supports macOS WPS only")
        application = Path(args.application).expanduser().resolve()
        with (application / "Contents/Info.plist").open("rb") as stream:
            info = plistlib.load(stream)
        if info.get("CFBundleIdentifier") != BUNDLE_ID:
            raise ValueError("Configured application is not the WPS bundle")
        receipt["application"].update(path=str(application), version=str(info.get("CFBundleShortVersionString", "")),
                                         build=str(info.get("CFBundleVersion", "")))
        output.parent.mkdir(parents=True, exist_ok=True)
        with desktop_lock():
            working_directory = Path(tempfile.mkdtemp(prefix="tex2word-wps-"))
            copy = working_directory / f"tex2word-wps-{uuid.uuid4().hex}.docx"
            shutil.copyfile(source, copy)
            receipt["working_copy"] = {"path": str(copy), "sha256": sha256(copy)}
            request_path = working_directory / "request.json"
            state_path = working_directory / "ui-state.json"
            request = {"working_copy": str(copy), "application_path": str(application),
                       "state_path": str(state_path), "timeout": max(0.1, deadline - time.monotonic() - 1)}
            if getattr(args, "fresh_instance", False):
                request["fresh_instance"] = True
            write_json(request_path, request)
            receipt["stage"] = "native-ui-export"
            worker = Path(__file__).with_name("export_wps_pdf_macos.py")
            process = subprocess.run([sys.executable, str(worker), str(request_path)],
                                     capture_output=True, text=True, timeout=max(0.1, deadline - time.monotonic() - 1))
            if state_path.exists():
                receipt["ui_evidence"] = json.loads(state_path.read_text())
                if "working_copy_cleanup" in receipt["ui_evidence"]:
                    receipt["working_copy_cleanup"] = receipt["ui_evidence"]["working_copy_cleanup"]
            if process.returncode != 0:
                raise RuntimeError(f"WPS UI worker failed: {(process.stdout or process.stderr).strip()[:2000]}")
            ui = json.loads(process.stdout)
            receipt["ui_evidence"] = ui
            if "working_copy_cleanup" in ui:
                receipt["working_copy_cleanup"] = ui["working_copy_cleanup"]
            if (not ui.get("success") or ui.get("normal_pdf") != 1 or ui.get("scanned_pdf") != 0
                    or ui.get("owned_document_closed") is not True
                    or ui.get("working_copy_cleanup", {}).get("status") != "closed"):
                raise ValueError("WPS UI worker did not confirm ordinary PDF export and UUID working-copy closure")
            if request.get("fresh_instance"):
                validate_fresh_instance(ui, application)
            native_pdf = Path(ui["native_output"])
            if native_pdf.name != copy.with_suffix(".pdf").name:
                raise ValueError("Native output is not bound to the unique working copy")
            receipt["stage"] = "validate-native-pdf"
            wait_for_stable_pdf(native_pdf, deadline)
            details = inspect_pdf(native_pdf, ui["expected_pages"], started_ns)
            if sha256(source) != receipt["input"]["sha256"] or sha256(copy) != receipt["working_copy"]["sha256"]:
                raise ValueError("Input or working DOCX changed during export")
            if output.exists():
                raise ValueError("Output appeared during export; refusing to overwrite it")
            receipt["stage"] = "publish-pdf"
            # The native output uses a UUID basename; publish only the validated
            # bytes. Keep native output and copy as recovery evidence.
            with output.open("xb") as destination, native_pdf.open("rb") as original:
                shutil.copyfileobj(original, destination)
                destination.flush()
                os.fsync(destination.fileno())
            if sha256(output) != details["sha256"]:
                raise ValueError("Published PDF checksum differs from native WPS output")
            receipt["output"].update(details)
            receipt.update(status="passed", success=True, stage="complete")
    except Exception as error:
        if state_path and state_path.exists():
            receipt["ui_evidence"] = json.loads(state_path.read_text())
            if "working_copy_cleanup" in receipt["ui_evidence"]:
                receipt["working_copy_cleanup"] = receipt["ui_evidence"]["working_copy_cleanup"]
        receipt.update(status="failed", success=False)
        receipt["error"] = f"{type(error).__name__}: {error}"
        cleanup = receipt.get("working_copy_cleanup", {})
        if cleanup.get("status") == "failed":
            receipt["recovery"] = ("The export failed and the owned working-copy window could not be"
                                      " safely closed. Resolve only the listed WPS dialog; other documents were"
                                      " left untouched. Retry with a fresh output path.")
        elif cleanup.get("status") == "closed":
            receipt["recovery"] = ("The export failed, and its UUID working copy was safely closed."
                                      " The source DOCX was not saved. Inspect the recorded failure and retry"
                                      " with a fresh output path.")
        else:
            receipt["recovery"] = ("The source DOCX was not saved. If the worker opened the UUID working copy,"
                                      " inspect ui_evidence and close only that named copy before retrying"
                                      " with a fresh output path.")
    finally:
        if previous_alarm is not None:
            signal.setitimer(signal.ITIMER_REAL, 0)
            signal.signal(signal.SIGALRM, previous_alarm)
        if source.is_file() and "sha256" in receipt["input"]:
            receipt["input"]["sha256_after"] = sha256(source)
            receipt["input"]["unchanged"] = receipt["input"]["sha256_after"] == receipt["input"]["sha256"]
            if not receipt["input"]["unchanged"]:
                receipt.update(status="failed", success=False, error="Input DOCX changed during export")
        receipt.update(finished_at=timestamp(), elapsed_seconds=round(time.monotonic() - started, 3))
        # A path-collision failure must never overwrite the DOCX or PDF.
        if report_path not in {source, output}:
            write_json(report_path, receipt)
    print(json.dumps(receipt, ensure_ascii=False))
    return 0 if receipt["status"] == "passed" else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input")
    parser.add_argument("output")
    parser.add_argument("--timeout", type=float, default=120, help="Total export deadline in seconds (default: 120)")
    parser.add_argument("--report", help="JSON receipt path (default: OUTPUT.pdf.wps.json)")
    parser.add_argument("--application", default="/Applications/wpsoffice.app")
    parser.add_argument("--fresh-instance", action="store_true",
                        help="Launch a separate WPS process to load newly installed fonts; close it after export")
    return export(parser.parse_args())


if __name__ == "__main__":
    sys.exit(main())
