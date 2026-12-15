"""Non-GUI controls for the native WPS adapter's acceptance boundaries."""
from argparse import Namespace
from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile
import time
import unittest
from unittest.mock import patch
import zipfile

from pypdf import PdfWriter

from export_wps_pdf import export, inspect_pdf, validate_input
from run_files import sha256
from export_wps_pdf_macos import (Accessibility, Node, close_owned_working_copy,
                                  cleanup_failed_owned_export, close_owned_instance,
                                  export_rows, one, run, select_wps_instance)


class WpsAdapterControls(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def pdf(self, name="candidate.pdf", pages=1, creator="WPS 文字"):
        path = self.root / name
        writer = PdfWriter()
        for _ in range(pages):
            writer.add_blank_page(width=612, height=792)
        writer.add_metadata({"/Creator": creator, "/Producer": "Quartz PDFContext"})
        with path.open("wb") as stream:
            writer.write(stream)
        return path

    def docx(self):
        path = self.root / "input.docx"
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("word/document.xml", "<document/>")
        return path

    def test_quartz_producer_is_valid_when_actual_creator_is_wps(self):
        path = self.pdf()
        result = inspect_pdf(path, 1, 0)
        self.assertEqual(result["pages"], 1)
        self.assertEqual(result["creator"], "WPS 文字")
        self.assertEqual(result["sha256"], sha256(path))

    def test_another_renderer_cannot_claim_wps_success(self):
        with self.assertRaisesRegex(ValueError, "does not identify WPS"):
            inspect_pdf(self.pdf(creator="Another renderer"), 1, 0)

    def test_stale_pdf_is_rejected(self):
        path = self.pdf()
        os.utime(path, (1, 1))
        with self.assertRaisesRegex(ValueError, "older"):
            inspect_pdf(path, 1, time.time_ns())

    def test_page_range_mismatch_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "do not match"):
            inspect_pdf(self.pdf(pages=2), 1, 0)

    def test_non_pdf_is_rejected(self):
        path = self.root / "wrong.pdf"
        path.write_text("not a real PDF file")
        with self.assertRaisesRegex(ValueError, "PDF header"):
            inspect_pdf(path, 1, 0)

    def test_invalid_docx_package_is_rejected(self):
        path = self.root / "bad.docx"
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr("unrelated.txt", "x")
        with self.assertRaisesRegex(ValueError, "not a Word document"):
            validate_input(path)

    def test_existing_output_fails_without_starting_a_gui_child(self):
        source = self.docx()
        output = self.pdf()
        before = sha256(output)
        report = self.root / "report.json"
        args = Namespace(input=str(source), output=str(output), report=str(report),
                         timeout=5, application="/Applications/wpsoffice.app")
        with patch("export_wps_pdf.subprocess.run") as process, redirect_stdout(io.StringIO()):
            self.assertEqual(export(args), 1)
        process.assert_not_called()
        receipt = json.loads(report.read_text())
        self.assertEqual(receipt["status"], "failed")
        self.assertTrue(receipt["input"]["unchanged"])
        self.assertEqual(sha256(output), before)

    def test_report_collision_never_overwrites_source(self):
        source = self.docx()
        before = sha256(source)
        args = Namespace(input=str(source), output=str(self.root / "out.pdf"), report=str(source),
                         timeout=5, application="/Applications/wpsoffice.app")
        with redirect_stdout(io.StringIO()):
            self.assertEqual(export(args), 1)
        self.assertEqual(sha256(source), before)

    def test_timed_out_worker_has_failed_receipt_and_no_published_pdf(self):
        source = self.docx()
        application = self.root / "wps.app"
        (application / "Contents").mkdir(parents=True)
        with (application / "Contents/Info.plist").open("wb") as stream:
            plistlib.dump({"CFBundleIdentifier": "com.kingsoft.wpsoffice.mac",
                          "CFBundleShortVersionString": "test"}, stream)
        output = self.root / "out.pdf"
        report = self.root / "receipt.json"
        args = Namespace(input=str(source), output=str(output), report=str(report),
                         timeout=5, application=str(application))
        with patch("export_wps_pdf.sys.platform", "darwin"), \
                patch("export_wps_pdf.subprocess.run", side_effect=subprocess.TimeoutExpired(["worker"], 5)), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(export(args), 1)
        receipt = json.loads(report.read_text())
        self.assertEqual(receipt["status"], "failed")
        self.assertFalse(receipt["success"])
        self.assertIn("TimeoutExpired", receipt["error"])
        self.assertFalse(output.exists())
        self.assertTrue(receipt["input"]["unchanged"])

    def test_worker_cleanup_failure_is_bound_into_outer_receipt(self):
        source = self.docx()
        application = self.root / "wps.app"
        (application / "Contents").mkdir(parents=True)
        with (application / "Contents/Info.plist").open("wb") as stream:
            plistlib.dump({"CFBundleIdentifier": "com.kingsoft.wpsoffice.mac",
                          "CFBundleShortVersionString": "test"}, stream)
        output = self.root / "out.pdf"
        report = self.root / "receipt.json"
        args = Namespace(input=str(source), output=str(output), report=str(report),
                         timeout=5, application=str(application))

        def failed_worker(command, **kwargs):
            request = json.loads(Path(command[-1]).read_text())
            Path(request["state_path"]).write_text(json.dumps({
                "stage": "working-copy-cleanup-failed",
                "success": False,
                "native_export_success": True,
                "working_copy_cleanup": {"status": "failed",
                                            "window_title": Path(request["working_copy"]).name,
                                            "error": "unknown modal"},
            }))
            return Namespace(returncode=1, stdout="{\"success\":false}", stderr="")

        with patch("export_wps_pdf.sys.platform", "darwin"), \
                patch("export_wps_pdf.subprocess.run", side_effect=failed_worker), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(export(args), 1)

        receipt = json.loads(report.read_text())
        self.assertEqual(receipt["status"], "failed")
        self.assertTrue(receipt["ui_evidence"]["native_export_success"])
        self.assertEqual(receipt["working_copy_cleanup"]["status"], "failed")
        self.assertIn("could not be safely closed", receipt["recovery"])
        self.assertFalse(output.exists())

    def test_worker_success_requires_closed_uuid_copy_and_records_receipt(self):
        source = self.docx()
        application = self.root / "wps.app"
        (application / "Contents").mkdir(parents=True)
        with (application / "Contents/Info.plist").open("wb") as stream:
            plistlib.dump({"CFBundleIdentifier": "com.kingsoft.wpsoffice.mac",
                          "CFBundleShortVersionString": "test"}, stream)
        output = self.root / "out.pdf"
        report = self.root / "receipt.json"
        args = Namespace(input=str(source), output=str(output), report=str(report),
                         timeout=5, application=str(application))

        def successful_worker(command, **kwargs):
            request = json.loads(Path(command[-1]).read_text())
            native_pdf = Path(request["working_copy"]).with_suffix(".pdf")
            writer = PdfWriter()
            writer.add_blank_page(width=612, height=792)
            writer.add_metadata({"/Creator": "WPS 文字", "/Producer": "Quartz PDFContext"})
            with native_pdf.open("wb") as stream:
                writer.write(stream)
            evidence = {"success": True, "normal_pdf": 1, "scanned_pdf": 0,
                        "expected_pages": 1, "native_output": str(native_pdf),
                        "owned_document_closed": True,
                        "working_copy_cleanup": {"status": "closed",
                                                    "window_title": Path(request["working_copy"]).name,
                                                    "save_prompt_dismissed": False}}
            return Namespace(returncode=0, stdout=json.dumps(evidence), stderr="")

        with patch("export_wps_pdf.sys.platform", "darwin"), \
                patch("export_wps_pdf.subprocess.run", side_effect=successful_worker), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(export(args), 0)

        receipt = json.loads(report.read_text())
        self.assertEqual(receipt["status"], "passed")
        self.assertTrue(receipt["ui_evidence"]["owned_document_closed"])
        self.assertEqual(receipt["working_copy_cleanup"]["status"], "closed")
        self.assertTrue(output.is_file())

    def test_fresh_export_requires_bound_process_exit_before_publishing(self):
        source = self.docx()
        application = self.root / "wps.app"
        (application / "Contents").mkdir(parents=True)
        with (application / "Contents/Info.plist").open("wb") as stream:
            plistlib.dump({"CFBundleIdentifier": "com.kingsoft.wpsoffice.mac"}, stream)
        for fault in (None, "missing-mode", "old-pid", "wrong-executable", "wrong-cleanup-pid",
                      "missing-exit", "retained-process"):
            with self.subTest(fault=fault):
                output = self.root / f"{fault}.pdf"
                report = self.root / f"{fault}.json"
                args = Namespace(input=str(source), output=str(output), report=str(report),
                                 timeout=5, application=str(application), fresh_instance=True)

                def worker(command, **kwargs):
                    request = json.loads(Path(command[-1]).read_text())
                    self.assertTrue(request["fresh_instance"])
                    native_pdf = Path(request["working_copy"]).with_suffix(".pdf")
                    native_pdf.write_bytes(self.pdf().read_bytes())
                    evidence = {
                        "success": True, "normal_pdf": 1, "scanned_pdf": 0,
                        "expected_pages": 1, "native_output": str(native_pdf),
                        "owned_document_closed": True, "working_copy_cleanup": {"status": "closed"},
                        "instance_mode": "fresh", "pid": 45652, "preexisting_pids": [24545],
                        "process": {"pid": 45652, "bundle": "com.kingsoft.wpsoffice.mac",
                                    "path": str(application.resolve()),
                                    "executable": str(application.resolve() / "Contents/MacOS/wpsoffice"),
                                    "launched_at": 123.0},
                        "instance_cleanup": {"status": "terminated", "pid": 45652, "exit_observed": True},
                    }
                    if fault == "missing-mode":
                        del evidence["instance_mode"]
                    elif fault == "old-pid":
                        evidence["preexisting_pids"].append(45652)
                    elif fault == "wrong-executable":
                        evidence["process"]["executable"] = "/other/app"
                    elif fault == "wrong-cleanup-pid":
                        evidence["instance_cleanup"]["pid"] = 24545
                    elif fault == "missing-exit":
                        del evidence["instance_cleanup"]["exit_observed"]
                    elif fault == "retained-process":
                        evidence["instance_cleanup"]["status"] = "failed"
                    return Namespace(returncode=0, stdout=json.dumps(evidence), stderr="")

                with patch("export_wps_pdf.sys.platform", "darwin"), \
                        patch("export_wps_pdf.subprocess.run", side_effect=worker), \
                        redirect_stdout(io.StringIO()):
                    result = export(args)
                self.assertEqual(result, 0 if fault is None else 1, report.read_text())
                receipt = json.loads(report.read_text())
                self.assertEqual(output.exists(), fault is None)
                self.assertTrue(receipt["input"]["unchanged"])
                if fault:
                    self.assertIn("bound fresh-instance cleanup", receipt["error"])

    def test_flat_qt_rows_bind_ranges_to_only_their_own_filename(self):
        def n(role, title="", value=None, description="", children=None):
            return Node(1, role, title, description, value, children=children or [])
        def row(number, filename, selected, pages):
            return [n("AXCheckBox", value=selected), n("AXStaticText", value=str(number)),
                    n("AXStaticText", value=filename),
                    n("AXGroup", description=f"当前文档共{pages}页", children=[
                        n("AXTextField", value="1"), n("AXTextField", value=str(pages))])]
        root = n("AXGroup", children=[n("AXCheckBox", "全选", 1)]
                 + row(1, "unrelated.docx", 0, 25) + row(2, "unique.docx", 1, 2))
        rows = export_rows(root)
        self.assertEqual([(r["name"], r["checkbox"].value, r["pages"], r["ranges"]) for r in rows],
                         [("unrelated.docx", 0, 25, [1, 25]), ("unique.docx", 1, 2, [1, 2])])

    def test_ambiguous_native_control_is_never_picked_arbitrarily(self):
        roots = [Node(1, "AXButton", "开始输出", "", None), Node(2, "AXButton", "开始输出", "", None)]
        with self.assertRaisesRegex(RuntimeError, "found 2"):
            one(roots, lambda n: n.title == "开始输出", "Start export button")


class WpsPreviewTransitionControls(unittest.TestCase):
    # Single-preview shape captured on WPS 12.1.29697. The total-page group
    # has no selected-range fields. 多文件输出 opens an add-file picker.
    filename = "tex2word-wps-a4affa771a2c40ca9852a13d64b64815.docx"

    @staticmethod
    def node(role, title="", value=None, description="", children=None, element=1):
        return Node(element, role, title, description, value, children=children or [])

    def preview(self):
        n = self.node
        return n("AXWindow", "输出为PDF", children=[
            n("AXCheckBox", value=0),
            n("AXGroup", children=[
                n("AXStaticText", value="效果预览"),
                n("AXButton", "多文件输出", element=9),
                n("AXStaticText", value=f"{self.filename} 9 页", description=self.filename),
                n("AXGroup", description="当前文档共9页"),
                n("AXStaticText", value="输出名称"),
                n("AXTextArea", value=Path(self.filename).stem),
            ]),
        ])

    def listing(self, pages=9, ranges=None, quality_value="高清品质（文件体积大）"):
        # The list/range hierarchy is captured. An explicit AXValue below
        # isolates the other guards; installed WPS has not demonstrated this
        # selected-quality value and is not certified by these unit tests.
        n = self.node
        children = []
        for filename, selected, page_count in (("unrelated.docx", 1, 25), (self.filename, 0, pages)):
            page_range = ranges if filename == self.filename and ranges is not None else [1, page_count]
            children.extend([
                n("AXCheckBox", value=selected), n("AXStaticText", value=filename),
                n("AXGroup", description=f"当前文档共{page_count}页" if page_count else "", children=[
                    n("AXTextField", value=str(v)) for v in page_range if v is not None]),
            ])
        children.extend([
            n("AXRadioButton", "PDF", 1), n("AXRadioButton", "扫描型 PDF", 0),
            n("AXPopUpButton", "高清品质（文件体积大）", quality_value), n("AXPopUpButton", "源文件夹"),
            n("AXStaticText", description=str(self.root)), n("AXButton", "开始输出"),
        ])
        return n("AXWindow", "输出为PDF", children=children)

    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def worker(self, initial, extra_dialog=None, pending_frames=()):
        case = self

        class StopBeforeExport(RuntimeError):
            pass

        class FakeAccessibility:
            def __init__(self):
                self.state = "document"
                self.pressed = []
                self.polls = 0
                self.frames = list(pending_frames)
                self.current = initial

            def check_time(self):
                if self.polls > 30:
                    raise TimeoutError("fake AX readiness deadline")

            def snapshot(self):
                self.polls += 1
                if self.state == "document":
                    return [case.node("AXWindow", case.filename), case.node("AXMenuBarItem", "文件")]
                if self.state == "menu":
                    return [case.node("AXMenuItem", "输出为PDF...")]
                if self.state == "export" and self.frames:
                    self.current = self.frames.pop(0)
                return [self.current] + ([extra_dialog] if extra_dialog else [])

            def press(self, node, action="AXPress"):
                self.pressed.append(node.title or node.role)
                if node.title == "文件":
                    self.state = "menu"
                elif node.title == "输出为PDF...":
                    self.state = "export"
                elif node.title == "多文件输出":
                    raise AssertionError("WPS add-file picker must not be used as a mode switch")
                elif node.role == "AXCheckBox":
                    node.value = 1 - node.value
                elif node.title == "开始输出":
                    raise StopBeforeExport("validated export boundary reached")

        ax = FakeAccessibility()
        request = {"working_copy": str(self.root / self.filename), "timeout": 5,
                   "state_path": str(self.root / "state.json"), "application_path": "/unused/wps.app"}

        def invoke():
            with patch("export_wps_pdf_macos.Accessibility", return_value=ax), \
                    patch("export_wps_pdf_macos.subprocess.run", return_value=Namespace(stdout="123\n")), \
                    patch("export_wps_pdf_macos.time.sleep"):
                return run(request)

        return ax, invoke, StopBeforeExport

    def test_captured_single_preview_does_not_open_an_add_file_picker(self):
        ax, invoke, _ = self.worker(self.preview())
        with self.assertRaisesRegex(RuntimeError, "does not expose verifiable output range"):
            invoke()
        self.assertNotIn("多文件输出", ax.pressed)
        self.assertNotIn("开始输出", ax.pressed)

    def test_preview_navigation_cannot_authorize_an_output_range(self):
        preview = self.preview()
        preview.children.extend([self.node("AXTextField", value="1"),
                                 self.node("AXStaticText", value="/ 9")])
        ax, invoke, _ = self.worker(preview)
        with self.assertRaisesRegex(RuntimeError, "does not expose verifiable output range"):
            invoke()
        self.assertNotIn("开始输出", ax.pressed)

    def test_list_with_explicit_quality_value_selects_only_the_owned_row(self):
        ax, invoke, stop = self.worker(self.listing())
        with self.assertRaises(stop):
            invoke()
        self.assertNotIn("多文件输出", ax.pressed)
        self.assertEqual([(r["name"], r["checkbox"].value) for r in export_rows(ax.current)],
                         [("unrelated.docx", 0), (self.filename, 1)])

    def test_quality_title_alone_cannot_claim_selected_high_quality(self):
        listing = self.listing()
        quality = next(n for n in listing.walk()
                       if n.role == "AXPopUpButton" and n.title == "高清品质（文件体积大）")
        quality.value = None
        ax, invoke, _ = self.worker(listing)
        with self.assertRaisesRegex(RuntimeError, "selected high quality"):
            invoke()
        self.assertNotIn("开始输出", ax.pressed)
        state = json.loads((self.root / "state.json").read_text())
        self.assertEqual(state["failure_stage"], "verify-pdf-settings")

    def test_non_high_or_unknown_quality_value_cannot_export(self):
        for value in ("标准品质（文件体积适中）", "低清品质（文件体积小）", "", 1, None):
            with self.subTest(value=value):
                ax, invoke, _ = self.worker(self.listing(quality_value=value))
                with self.assertRaisesRegex(RuntimeError, "selected high quality"):
                    invoke()
                self.assertNotIn("开始输出", ax.pressed)

    def test_captured_summary_and_range_total_must_agree(self):
        for pages, filename_only in ((9, False), (9, True), (8, False), (8, True)):
            with self.subTest(summary_pages=pages, filename_only=filename_only):
                preview = self.preview()
                if filename_only:
                    preview.children[1].children[2].value = self.filename
                preview.children[1].children.insert(3, self.node(
                    "AXStaticText", value=f"{pages} 页", description=f"当前文档共{pages}页"))
                ax, invoke, _ = self.worker(preview)
                error = "verifiable output range" if pages == 9 else "inconsistent"
                with self.assertRaisesRegex(RuntimeError, error):
                    invoke()
                self.assertNotIn("多文件输出", ax.pressed)

    def pending_preview(self, missing):
        preview = self.preview()
        if missing in {"filename", "both"}:
            preview.children[1].children[2].value = None
        if missing == "filename-only":
            preview.children[1].children[2].value = self.filename
        if missing in {"count", "both"}:
            preview.children[1].children[3].description = ""
        if missing == "zero":
            preview.children[1].children[2].value = f"{self.filename} 0 页"
            preview.children[1].children[3].description = "当前文档共0页"
        return preview

    def test_pending_metadata_polls_without_opening_the_picker(self):
        for missing in ("filename", "filename-only", "count", "both", "zero"):
            with self.subTest(missing=missing):
                pending = self.pending_preview(missing)
                ax, invoke, _ = self.worker(pending, pending_frames=[pending, pending, self.preview()])
                with self.assertRaisesRegex(RuntimeError, "verifiable output range"):
                    invoke()
                self.assertGreaterEqual(ax.polls, 5)
                self.assertNotIn("多文件输出", ax.pressed)
                self.assertNotIn("开始输出", ax.pressed)

    def test_permanently_missing_page_metadata_times_out_without_picker(self):
        ax, invoke, _ = self.worker(self.pending_preview("both"))
        with self.assertRaisesRegex(TimeoutError, "readiness deadline"):
            invoke()
        self.assertNotIn("多文件输出", ax.pressed)
        self.assertNotIn("开始输出", ax.pressed)

    def test_foreign_or_malformed_preview_is_never_exported(self):
        mutations = [
            lambda p: setattr(p.children[1].children[2], "description", "unrelated.docx"),
            lambda p: setattr(p.children[1].children[2], "description", "tex2word-wps-a4affa…docx"),
            lambda p: setattr(p.children[1].children[2], "value", "unrelated.docx 9 页"),
            lambda p: setattr(p.children[1].children[5], "value", "unrelated"),
            lambda p: setattr(p.children[1].children[3], "description", "当前文档共8页"),
            lambda p: setattr(p.children[1].children[3], "description", "当前文档共unknown页"),
            lambda p: p.children[1].children.append(self.node("AXGroup", description="当前文档共9页")),
        ]
        for index, mutate in enumerate(mutations):
            with self.subTest(mutation=index):
                preview = self.preview()
                mutate(preview)
                ax, invoke, _ = self.worker(preview)
                with self.assertRaises(RuntimeError):
                    invoke()
                self.assertNotIn("多文件输出", ax.pressed)
                self.assertNotIn("开始输出", ax.pressed)

    def test_single_preview_requires_a_generated_uuid_filename(self):
        self.filename = "ordinary.docx"
        ax, invoke, _ = self.worker(self.preview())
        with self.assertRaisesRegex(RuntimeError, "preview UUID"):
            invoke()
        self.assertNotIn("开始输出", ax.pressed)

    def test_another_dialog_blocks_preview_preparation(self):
        ax, invoke, _ = self.worker(self.preview(), extra_dialog=self.node("AXDialog", "unexpected"))
        with self.assertRaisesRegex(RuntimeError, "Unexpected WPS dialog"):
            invoke()
        self.assertNotIn("多文件输出", ax.pressed)

    def test_full_output_range_guard_rejects_subset_and_navigation_only(self):
        for bounds in ([2, 9], [1, 8], [1], []):
            with self.subTest(bounds=bounds):
                ax, invoke, _ = self.worker(self.listing(ranges=bounds))
                with self.assertRaisesRegex(RuntimeError, "not exactly all"):
                    invoke()
                self.assertNotIn("开始输出", ax.pressed)

    def test_unknown_export_shape_times_out_without_actions(self):
        ax, invoke, _ = self.worker(self.node("AXWindow", "输出为PDF"))
        with self.assertRaisesRegex(TimeoutError, "readiness deadline"):
            invoke()
        self.assertNotIn("多文件输出", ax.pressed)
        self.assertNotIn("开始输出", ax.pressed)

    def test_duplicate_owned_rows_are_not_selected(self):
        listing = self.listing()
        listing.children[1].value = self.filename
        ax, invoke, _ = self.worker(listing)
        with self.assertRaisesRegex(RuntimeError, "duplicate working-copy"):
            invoke()
        self.assertNotIn("AXCheckBox", ax.pressed)
        self.assertNotIn("开始输出", ax.pressed)

    def test_existing_native_uuid_pdf_is_not_overwritten(self):
        existing = self.root / Path(self.filename).with_suffix(".pdf")
        existing.write_bytes(b"existing owned-name output")
        ax, invoke, _ = self.worker(self.listing())
        with self.assertRaisesRegex(RuntimeError, "output unexpectedly exists"):
            invoke()
        self.assertEqual(existing.read_bytes(), b"existing owned-name output")
        self.assertNotIn("开始输出", ax.pressed)

    def test_worker_failure_preserves_original_error_and_records_safe_cleanup(self):
        ax, invoke, _ = self.worker(self.preview())
        cleanup = {"status": "closed", "window_title": self.filename,
                   "save_prompt_dismissed": False}
        with patch("export_wps_pdf_macos.cleanup_failed_owned_export", return_value=cleanup) as close:
            with self.assertRaisesRegex(RuntimeError, "verifiable output range"):
                invoke()
        close.assert_called_once_with(ax, self.root / self.filename, native_export_success=False)
        state = json.loads((self.root / "state.json").read_text())
        self.assertFalse(state["success"])
        self.assertTrue(state["owned_document_closed"])
        self.assertEqual(state["failure_stage"], "wait-owned-export-list")
        self.assertEqual(state["working_copy_cleanup"], cleanup)

    def test_transient_tooltip_requires_a_fresh_export_tree(self):
        ax = Accessibility.__new__(Accessibility)
        ax.deadline = time.monotonic() + 10
        tip = self.node("AXDialog", "KToolTipWidget")
        old, fresh = self.listing(), self.listing()
        with patch.object(ax, "_read_tree", side_effect=[[tip, old], [fresh]]) as read, \
                patch("export_wps_pdf_macos.time.sleep"):
            self.assertIs(ax.snapshot()[0], fresh)
            self.assertEqual(read.call_count, 2)

    def test_stuck_tooltip_never_bypasses_dialog_checks(self):
        reader = Accessibility.__new__(Accessibility)
        reader.deadline = time.monotonic() + 10
        tip = self.node("AXDialog", "KToolTipWidget")
        ax, invoke, _ = self.worker(self.listing())
        ax.snapshot = reader.snapshot
        with patch.object(reader, "_read_tree", return_value=[tip]) as read, \
                patch("export_wps_pdf_macos.time.sleep"), \
                self.assertRaisesRegex(RuntimeError, "existing dialog"):
            invoke()
        self.assertEqual(read.call_count, 4)
        self.assertEqual(ax.pressed, [])

    def input_source_window(self):
        button = self.node("AXButton", description="com.apple.inputmethod.SCIM.ITABC")
        button.identifier = "InputSource"
        window = self.node("AXWindow", children=[button])
        window.subrole = "AXDialog"
        window.modal = 0
        window.main = 0
        return window

    def test_captured_system_input_source_is_not_a_wps_dialog(self):
        ax, invoke, stop = self.worker(self.listing())
        window = self.input_source_window()
        snapshot = ax.snapshot
        ax.snapshot = lambda: snapshot() + [window]
        with self.assertRaises(stop):
            invoke()
        self.assertEqual(ax.pressed[-1], "开始输出")

    def test_input_source_exemption_requires_its_complete_observed_shape(self):
        mutations = [
            lambda w: setattr(w, "modal", 1),
            lambda w: setattr(w, "modal", None),
            lambda w: setattr(w, "main", 1),
            lambda w: setattr(w.children[0], "identifier", "SaveChanges"),
            lambda w: setattr(w.children[0], "description", "Unsaved document"),
            lambda w: w.children.append(self.node("AXButton", "保存")),
            lambda w: setattr(w, "title", "确认"),
            lambda w: w.children[0].children.append(self.node("AXTextField", value="user input")),
        ]
        for index, mutate in enumerate(mutations):
            with self.subTest(mutation=index):
                window = self.input_source_window()
                mutate(window)
                ax, invoke, _ = self.worker(self.listing())
                snapshot = ax.snapshot
                ax.snapshot = lambda: snapshot() + [window]
                with self.assertRaisesRegex(RuntimeError, "existing dialog"):
                    invoke()
                self.assertEqual(ax.pressed, [])


class WpsOwnedDocumentCleanupControls(unittest.TestCase):
    filename = "tex2word-wps-a4affa771a2c40ca9852a13d64b64815.docx"

    @staticmethod
    def node(role, title="", value=None, description="", children=None, element=1):
        return Node(element, role, title, description, value, children=children or [])

    def setUp(self):
        self.source = Path(tempfile.gettempdir()) / self.filename
        self.foreign = self.node("AXWindow", "unrelated.docx", children=[
            self.node("AXButton", "close", element=90),
        ], element=91)

    def owned_window(self):
        return self.node("AXWindow", self.filename, children=[
            self.close_button(10),
        ], element=11)

    def close_button(self, element):
        button = self.node("AXButton", "close", element=element)
        button.subrole = "AXCloseButton"
        return button

    class FakeAccessibility:
        def __init__(self, roots, transitions=None, errors=None):
            self.roots = roots
            self.transitions = transitions or {}
            self.errors = {key: list(value) for key, value in (errors or {}).items()}
            self.pressed = []

        def check_time(self):
            return None

        def snapshot(self):
            return self.roots

        def press(self, node, action="AXPress"):
            self.pressed.append(node)
            transition = self.transitions.get(node.element)
            if callable(transition):
                self.roots = transition(self.roots)
            elif transition is not None:
                self.roots = transition
            errors = self.errors.get(node.element, [])
            if errors:
                raise RuntimeError(errors.pop(0))

    def test_success_closes_only_uuid_window_and_preserves_foreign_document(self):
        owned = self.owned_window()
        ax = self.FakeAccessibility([owned, self.foreign], {10: [self.foreign]})

        result = close_owned_working_copy(ax, self.source)

        self.assertEqual(result, {"status": "closed", "window_title": self.filename,
                                 "save_prompt_dismissed": False})
        self.assertEqual([node.element for node in ax.pressed], [10])
        self.assertEqual(ax.snapshot(), [self.foreign])

    def test_cannot_complete_rechecks_then_retries_unique_close_button(self):
        owned = self.owned_window()
        attempts = 0

        def close_on_second_attempt(_roots):
            nonlocal attempts
            attempts += 1
            return [self.foreign] if attempts >= 2 else [owned, self.foreign]

        ax = self.FakeAccessibility(
            [owned, self.foreign],
            {10: close_on_second_attempt},
            {10: ["Accessibility action AXPress failed (-25204) for AXButton ''"]},
        )

        result = close_owned_working_copy(ax, self.source)

        self.assertEqual(result["status"], "closed")
        self.assertEqual([node.element for node in ax.pressed], [10, 10])
        self.assertEqual(ax.snapshot(), [self.foreign])

    def test_cannot_complete_counts_as_closed_only_after_window_disappears(self):
        owned = self.owned_window()
        ax = self.FakeAccessibility(
            [owned, self.foreign],
            {10: [self.foreign]},
            {10: ["Accessibility action AXPress failed (-25204) for AXButton ''"]},
        )

        result = close_owned_working_copy(ax, self.source)

        self.assertEqual(result["status"], "closed")
        self.assertEqual([node.element for node in ax.pressed], [10])
        self.assertEqual(ax.snapshot(), [self.foreign])

    def test_cannot_complete_can_still_open_a_bound_save_prompt(self):
        owned = self.owned_window()
        prompt = self.node("AXSheet", "保存更改", children=[
            self.node("AXStaticText", value=f"是否保存 {self.filename} 的更改？"),
            self.node("AXButton", "保存", element=20),
            self.node("AXButton", "不保存", element=21),
        ], element=23)
        ax = self.FakeAccessibility(
            [owned, self.foreign],
            {10: [prompt, owned, self.foreign], 21: [self.foreign]},
            {10: ["Accessibility action AXPress failed (-25204) for AXButton ''"]},
        )

        result = close_owned_working_copy(ax, self.source)

        self.assertTrue(result["save_prompt_dismissed"])
        self.assertEqual([node.element for node in ax.pressed], [10, 21])

    def failed_export_preview(self):
        return self.node("AXWindow", "输出为PDF", children=[
            self.close_button(30),
            self.node("AXStaticText", value="效果预览"),
            self.node("AXButton", "多文件输出"),
            self.node("AXStaticText", description=self.filename, value="page count pending"),
            self.node("AXStaticText", value="输出名称"),
            self.node("AXTextArea", value=self.source.stem),
        ], element=31)

    def test_failed_export_closes_only_bound_preview_then_uuid_copy(self):
        owned = self.owned_window()
        ax = self.FakeAccessibility(
            [self.failed_export_preview(), owned, self.foreign],
            {30: [owned, self.foreign], 10: [self.foreign]},
        )

        result = cleanup_failed_owned_export(ax, self.source)

        self.assertEqual(result["status"], "closed")
        self.assertEqual([node.element for node in ax.pressed], [30, 10])
        self.assertEqual(ax.snapshot(), [self.foreign])

    def test_failed_export_leaves_foreign_preview_and_all_documents_untouched(self):
        preview = self.failed_export_preview()
        preview.children[3].description = "unrelated.docx"
        ax = self.FakeAccessibility([preview, self.owned_window(), self.foreign])

        with self.assertRaisesRegex(RuntimeError, "identity"):
            cleanup_failed_owned_export(ax, self.source)

        self.assertEqual(ax.pressed, [])

    def test_failed_export_leaves_unknown_modal_untouched(self):
        ax = self.FakeAccessibility([self.failed_export_preview(), self.owned_window(),
                                     self.foreign, self.node("AXDialog", "未知提示")])

        with self.assertRaisesRegex(RuntimeError, "unknown WPS modal"):
            cleanup_failed_owned_export(ax, self.source)

        self.assertEqual(ax.pressed, [])

    def test_failed_export_leaves_list_selected_for_foreign_document_untouched(self):
        preview = self.node("AXWindow", "输出为PDF", children=[
            self.close_button(30),
            self.node("AXCheckBox", value=1),
            self.node("AXStaticText", value="unrelated.docx"),
            self.node("AXCheckBox", value=0),
            self.node("AXStaticText", value=self.filename),
        ])
        ax = self.FakeAccessibility([preview, self.owned_window(), self.foreign],
                                    {30: [self.owned_window(), self.foreign], 10: [self.foreign]})

        with self.assertRaisesRegex(RuntimeError, "foreign export selection"):
            cleanup_failed_owned_export(ax, self.source)

        self.assertEqual(ax.pressed, [])

    def test_duplicate_owned_titles_fail_without_pressing_any_window(self):
        ax = self.FakeAccessibility([self.owned_window(), self.owned_window(), self.foreign])

        with self.assertRaisesRegex(RuntimeError, "found 2 exact-title windows"):
            close_owned_working_copy(ax, self.source)

        self.assertEqual(ax.pressed, [])

    def test_unknown_modal_fails_without_closing_owned_or_foreign_windows(self):
        owned = self.owned_window()
        unknown = self.node("AXDialog", "Unexpected confirmation", element=30)
        ax = self.FakeAccessibility([owned, self.foreign, unknown])

        with self.assertRaisesRegex(RuntimeError, "unknown WPS modal"):
            close_owned_working_copy(ax, self.source)

        self.assertEqual(ax.pressed, [])

    def test_bound_save_prompt_uses_only_its_unique_no_save_button(self):
        owned = self.owned_window()
        save = self.node("AXButton", "保存", element=20)
        discard = self.node("AXButton", "不保存", element=21)
        prompt = self.node("AXSheet", "保存更改", children=[
            self.node("AXStaticText", value=f"是否保存 {self.filename} 的更改？", element=22),
            save, discard,
        ], element=23)
        prompt.modal = 1
        ax = self.FakeAccessibility([owned, self.foreign], {
            10: [prompt, owned, self.foreign], 21: [self.foreign],
        })

        result = close_owned_working_copy(ax, self.source)

        self.assertTrue(result["save_prompt_dismissed"])
        self.assertEqual([node.element for node in ax.pressed], [10, 21])
        self.assertEqual(ax.snapshot(), [self.foreign])

    def test_unbound_save_prompt_is_left_open_and_reported(self):
        owned = self.owned_window()
        save = self.node("AXButton", "保存", element=40)
        discard = self.node("AXButton", "不保存", element=41)
        prompt = self.node("AXDialog", "保存更改", children=[
            self.node("AXStaticText", value="是否保存更改？", element=42), save, discard,
        ], element=43)
        ax = self.FakeAccessibility([owned, self.foreign], {10: [prompt, self.foreign]})

        with self.assertRaisesRegex(RuntimeError, "unknown or unbound WPS modal"):
            close_owned_working_copy(ax, self.source)

        self.assertEqual([node.element for node in ax.pressed], [10])
        self.assertEqual(ax.snapshot(), [prompt, self.foreign])


class WpsInstanceControls(unittest.TestCase):
    def test_existing_mode_reuses_a_running_process_without_launching_another(self):
        commands = []
        def bounded(command):
            commands.append(command)
            return Namespace(stdout="24545\n45652\n")
        stages = []
        pid, identity = select_wps_instance(
            {"application_path": "/Applications/wpsoffice.app"},
            bounded,
            lambda stage, **values: stages.append((stage, values)),
        )
        self.assertEqual(pid, 24545)
        self.assertIsNone(identity)
        self.assertEqual(len(commands), 1)
        self.assertEqual(stages[0][1]["instance_mode"], "reuse")

    def test_fresh_mode_opens_owned_copy_in_the_new_process(self):
        filename = "tex2word-wps-0123456789abcdef0123456789abcdef.docx"
        source = Path(tempfile.gettempdir()) / filename
        pids = iter(({24545}, {24545, 45652}))
        commands = []
        identity = {"pid": 45652, "bundle": "com.kingsoft.wpsoffice.mac",
                    "path": "/Applications/wpsoffice.app",
                    "executable": "/Applications/wpsoffice.app/Contents/MacOS/wpsoffice",
                    "launched_at": 123.0}
        with patch("export_wps_pdf_macos.wps_pids", side_effect=lambda _: next(pids)), \
                patch("export_wps_pdf_macos.instance_identity", return_value=identity):
            def bounded(command):
                commands.append(command)
                return Namespace(stdout="")
            stages = []
            pid, selected = select_wps_instance(
                {"working_copy": str(source), "application_path": "/Applications/wpsoffice.app",
                 "fresh_instance": True},
                bounded,
                lambda stage, **values: stages.append((stage, values)),
            )
        self.assertEqual(pid, 45652)
        self.assertEqual(selected, identity)
        self.assertEqual(commands, [["/usr/bin/open", "-n", "-a",
                                     "/Applications/wpsoffice.app", str(source)]])
        self.assertEqual(stages[-1][0], "selected-fresh-instance")

    def test_fresh_mode_rejects_an_unbound_filename_before_launch(self):
        commands = []
        with patch("export_wps_pdf_macos.wps_pids", return_value=set()):
            with self.assertRaisesRegex(RuntimeError, "UUID working copy"):
                select_wps_instance(
                    {"working_copy": str(Path(tempfile.gettempdir()) / "other.docx"),
                     "application_path": "/Applications/wpsoffice.app", "fresh_instance": True},
                    lambda command: commands.append(command), lambda *args, **kwargs: None,
                )
        self.assertEqual(commands, [])

    def test_fresh_cleanup_refuses_any_additional_window(self):
        identity = {"pid": 45652, "bundle": "com.kingsoft.wpsoffice.mac",
                    "path": "/Applications/wpsoffice.app",
                    "executable": "/Applications/wpsoffice.app/Contents/MacOS/wpsoffice",
                    "launched_at": 123.0}
        ax = Namespace(snapshot=lambda: [Node(1, "AXWindow", "Home", "", None)])
        with patch("export_wps_pdf_macos.wps_pids", return_value={45652}), \
                patch("export_wps_pdf_macos.instance_identity") as identify:
            with self.assertRaisesRegex(RuntimeError, "leave it running"):
                close_owned_instance(ax, identity, lambda command: Namespace(stdout=""))
        identify.assert_not_called()


    @staticmethod
    def identity():
        return {"pid": 45652, "bundle": "com.kingsoft.wpsoffice.mac",
                "path": "/Applications/wpsoffice.app",
                "executable": "/Applications/wpsoffice.app/Contents/MacOS/wpsoffice",
                "launched_at": 123.0}

    def test_fresh_launch_rejects_ambiguous_new_processes(self):
        with patch("export_wps_pdf_macos.wps_pids", side_effect=({24545}, {24545, 45652, 46348})), \
                patch("export_wps_pdf_macos.instance_identity") as identify:
            with self.assertRaisesRegex(RuntimeError, "ambiguous"):
                select_wps_instance(
                    {"working_copy": "/tmp/tex2word-wps-0123456789abcdef0123456789abcdef.docx",
                     "application_path": "/Applications/wpsoffice.app", "fresh_instance": True},
                    lambda command: Namespace(stdout=""), lambda *args, **kwargs: None)
        identify.assert_not_called()

    def test_fresh_launch_rejects_a_different_application_identity(self):
        identity = {**self.identity(), "bundle": "other.app"}
        with patch("export_wps_pdf_macos.wps_pids", side_effect=({24545}, {24545, 45652})), \
                patch("export_wps_pdf_macos.instance_identity", return_value=identity):
            with self.assertRaisesRegex(RuntimeError, "does not match"):
                select_wps_instance(
                    {"working_copy": "/tmp/tex2word-wps-0123456789abcdef0123456789abcdef.docx",
                     "application_path": "/Applications/wpsoffice.app", "fresh_instance": True},
                    lambda command: Namespace(stdout=""), lambda *args, **kwargs: None)

    def test_fresh_cleanup_requests_only_its_exact_identity_and_observes_exit(self):
        ax = Namespace(snapshot=lambda: [Node(1, "AXMenuBar", "", "", None)])
        bounded = lambda command: Namespace(stdout="")
        with patch("export_wps_pdf_macos.wps_pids", side_effect=({24545, 45652}, {24545})), \
                patch("export_wps_pdf_macos.instance_identity",
                      return_value={"termination_requested": True}) as identify:
            result = close_owned_instance(ax, self.identity(), bounded)
        identify.assert_called_once_with(45652, bounded, expected=self.identity())
        self.assertEqual(result, {"status": "terminated", "pid": 45652, "exit_observed": True})

    def test_fresh_cleanup_accepts_an_already_exited_owned_process_without_quitting_another(self):
        with patch("export_wps_pdf_macos.wps_pids", return_value={24545}), \
                patch("export_wps_pdf_macos.instance_identity") as identify:
            result = close_owned_instance(None, self.identity(), None)
        identify.assert_not_called()
        self.assertEqual(result, {"status": "already-exited", "pid": 45652, "exit_observed": True})

    def test_fresh_cleanup_refuses_incomplete_window_state(self):
        with patch("export_wps_pdf_macos.wps_pids", return_value={45652}), \
                patch("export_wps_pdf_macos.instance_identity") as identify:
            with self.assertRaisesRegex(RuntimeError, "incomplete AX state"):
                close_owned_instance(Namespace(snapshot=lambda: []), self.identity(), None)
        identify.assert_not_called()

    def test_fresh_cleanup_requires_termination_acceptance_and_exit(self):
        ax = Namespace(snapshot=lambda: [Node(1, "AXMenuBar", "", "", None)])
        with patch("export_wps_pdf_macos.wps_pids", return_value={45652}), \
                patch("export_wps_pdf_macos.instance_identity", return_value={"termination_requested": False}):
            with self.assertRaisesRegex(RuntimeError, "did not accept"):
                close_owned_instance(ax, self.identity(), None)
        with patch("export_wps_pdf_macos.wps_pids", side_effect=({45652}, TimeoutError("exit deadline"))), \
                patch("export_wps_pdf_macos.instance_identity", return_value={"termination_requested": True}):
            with self.assertRaisesRegex(TimeoutError, "exit deadline"):
                close_owned_instance(ax, self.identity(), None)

    def test_fresh_initialization_failure_records_unverified_cleanup_without_touching_windows(self):
        with tempfile.TemporaryDirectory() as directory:
            request = {"timeout": 5, "state_path": str(Path(directory) / "state.json"), "fresh_instance": True}
            with patch("export_wps_pdf_macos.select_wps_instance", return_value=(45652, self.identity())), \
                    patch("export_wps_pdf_macos.Accessibility", side_effect=RuntimeError("AX unavailable")), \
                    patch("export_wps_pdf_macos.cleanup_failed_owned_export") as cleanup:
                with self.assertRaisesRegex(RuntimeError, "AX unavailable"):
                    run(request)
            state = json.loads(Path(request["state_path"]).read_text())
        cleanup.assert_not_called()
        self.assertFalse(state["success"])
        self.assertEqual(state["instance_cleanup"]["status"], "not-attempted")

    def test_failed_export_cleans_its_owned_instance_and_preserves_original_error(self):
        with tempfile.TemporaryDirectory() as directory:
            evidence = {"stage": "wait-native-success", "success": False}
            ax = Namespace()
            def save(stage, **values):
                evidence.update(stage=stage, **values)
            def fail(request, context):
                context.update(ax=ax, source=Path(directory) / "tex2word-wps-0123456789abcdef0123456789abcdef.docx",
                               save=save, evidence=evidence, instance=self.identity(), deadline=time.monotonic()+5)
                raise RuntimeError("native export failed")
            with patch("export_wps_pdf_macos._run", side_effect=fail), \
                    patch("export_wps_pdf_macos.cleanup_failed_owned_export", return_value={"status": "closed"}), \
                    patch("export_wps_pdf_macos.close_owned_instance",
                          return_value={"status": "terminated", "pid": 45652, "exit_observed": True}) as close:
                with self.assertRaisesRegex(RuntimeError, "native export failed"):
                    run({})
            self.assertEqual(close.call_count, 1)
            self.assertFalse(evidence["success"])
            self.assertEqual(evidence["failure_error"], "native export failed")
            self.assertTrue(evidence["instance_cleanup"]["exit_observed"])

    def test_successful_export_becomes_failed_when_instance_cannot_be_closed(self):
        evidence = {"stage": "native-success", "success": True, "owned_document_closed": True}
        def save(stage, **values):
            evidence.update(stage=stage, **values)
        def succeed(request, context):
            context.update(ax=Namespace(), save=save, evidence=evidence,
                           instance=self.identity(), deadline=time.monotonic()+5)
            return evidence
        with patch("export_wps_pdf_macos._run", side_effect=succeed), \
                patch("export_wps_pdf_macos.close_owned_instance", side_effect=RuntimeError("extra window")):
            with self.assertRaisesRegex(RuntimeError, "extra window"):
                run({})
        self.assertFalse(evidence["success"])
        self.assertEqual(evidence["instance_cleanup"]["status"], "failed")


if __name__ == "__main__":
    unittest.main()
