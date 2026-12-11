"""Fail-closed recognition of a native WPS quality control by exact RGB pixels.

The template is an observed complete control with a reviewed visible label,
bound to one WPS release and pixel scale, with audited light/dark captures. Other appearances fail; an
AXTitle, click outcome, OCR substring or similarity score never certifies it.
"""
from __future__ import annotations

import hashlib
import json
import math
from pathlib import Path
import plistlib
import subprocess
import tempfile

from PIL import Image


HIGH = "高清品质（文件体积大）"
ASSETS = Path(__file__).with_name("assets") / "wps-quality"


def exact_high_quality(path, version):
    if version != "12.1.29697":
        raise ValueError("Cannot verify selected high quality for this WPS version")
    templates = []
    for theme in ("dark", "light"):
        metadata = json.loads((ASSETS / f"high-12.1.29697-{theme}-2x.json").read_text())
        template = ASSETS / metadata["template"]
        if hashlib.sha256(template.read_bytes()).hexdigest() != metadata["template_sha256"]:
            raise ValueError("WPS selected-quality template integrity check failed")
        templates.append((theme, metadata, template))
    with Image.open(path) as actual:
        for theme, metadata, template in templates:
            with Image.open(template) as expected:
                if (actual.size == expected.size and actual.mode == expected.mode
                        and actual.convert("RGB").tobytes() == expected.convert("RGB").tobytes()):
                    return {"attribute": "native-control-exact-rgb", "value": HIGH,
                            "application_version": version, "theme": theme,
                            "template_sha256": metadata["template_sha256"],
                            "pixel_comparison": "exact", "size_px": metadata["size_px"]}
    raise ValueError("Cannot verify selected high quality: native control pixels differ")


def frame(node):
    values = (*getattr(node, "position", ()), *getattr(node, "size", ()))
    if (len(values) != 4 or any(type(v) not in (int, float) or not math.isfinite(v) for v in values)
            or values[2] <= 0 or values[3] <= 0):
        raise ValueError("Cannot verify selected high quality without exact native AX frames")
    return dict(zip(("x", "y", "width", "height"), values))


def capture_quality(ax, dialog, quality, parent, timeout):
    window, control = frame(dialog), frame(quality)
    if (control["x"] < window["x"] or control["y"] < window["y"]
            or control["x"] + control["width"] > window["x"] + window["width"]
            or control["y"] + control["height"] > window["y"] + window["height"]):
        raise ValueError("WPS quality control is outside the owned export window")
    directory = Path(tempfile.mkdtemp(prefix="quality-evidence-", dir=parent))
    request_path, report_path = directory / "request.json", directory / "capture.json"
    request = {"pid": ax.pid, "window": window, "control": control,
               "image": str(directory / "export-window.png"),
               "crop": str(directory / "quality-control.png"), "report": str(report_path)}
    request_path.write_text(json.dumps(request, ensure_ascii=False) + "\n")
    helper = Path(__file__).with_name("wps_quality_capture.swift")
    result = subprocess.run(["/usr/bin/swift", str(helper), str(request_path)],
                            capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        raise ValueError("Cannot capture selected WPS quality: " + (result.stderr or result.stdout)[-2000:])
    report = json.loads(report_path.read_text())
    if (report.get("pid") != ax.pid or report.get("window") != window or report.get("control") != control
            or report.get("windowName") != "输出为PDF" or not report.get("windowStable")
            or type(report.get("windowId")) is not int or report.get("pixelScale") != 2):
        raise ValueError("Native WPS capture did not bind the exact window and control")
    artifacts = {}
    for key in ("image", "crop"):
        path = Path(request[key])
        if report.get(key) != str(path) or path.is_symlink() or not path.is_file():
            raise ValueError("Missing fresh native WPS quality evidence")
        artifacts[key] = {"path": str(path), "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
    return {"report": report, "artifacts": artifacts,
            "capture_report": str(report_path), "capture_report_sha256": hashlib.sha256(report_path.read_bytes()).hexdigest(),
            "capture_helper_sha256": hashlib.sha256(helper.read_bytes()).hexdigest()}


def verify_native_quality(ax, dialog, quality, parent, timeout, application):
    if quality.value is not None:
        raise ValueError("Cannot override an explicit non-high WPS quality value")
    with (Path(application) / "Contents/Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    if info.get("CFBundleIdentifier") != "com.kingsoft.wpsoffice.mac":
        raise ValueError("Native selected-quality evidence requires the WPS bundle")
    evidence = capture_quality(ax, dialog, quality, parent, timeout)
    selected = exact_high_quality(evidence["artifacts"]["crop"]["path"], info.get("CFBundleShortVersionString"))
    return {**selected, **evidence}
