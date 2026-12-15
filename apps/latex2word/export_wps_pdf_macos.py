"""macOS Accessibility worker for export_wps_pdf.py (no System Events).

This module is deliberately run as a bounded child process. It exports only
the unique working-copy row and closes only that UUID document after export.
"""
from __future__ import annotations

import ctypes as C
from dataclasses import dataclass, field
import json
from pathlib import Path
import re
import subprocess
import sys
import time

from run_files import write_json


@dataclass
class Node:
    element: int
    role: str
    title: str
    description: str
    value: object
    subrole: str = ""
    children: list["Node"] = field(default_factory=list)
    identifier: str = ""
    modal: int | None = None
    main: int | None = None
    position: tuple = ()
    size: tuple = ()

    @property
    def text(self):
        return self.title or (self.value if isinstance(self.value, str) else "")

    def walk(self):
        yield self
        for child in self.children:
            yield from child.walk()


class Accessibility:
    def __init__(self, pid: int, deadline: float):
        self.pid = pid
        self.deadline = deadline
        self.cf = C.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        self.ax = C.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
        signatures = {
            "CFStringCreateWithCString": ([C.c_void_p, C.c_char_p, C.c_uint32], C.c_void_p),
            "CFStringGetCString": ([C.c_void_p, C.c_char_p, C.c_long, C.c_uint32], C.c_bool),
            "CFStringGetLength": ([C.c_void_p], C.c_long),
            "CFArrayGetCount": ([C.c_void_p], C.c_long),
            "CFArrayGetValueAtIndex": ([C.c_void_p, C.c_long], C.c_void_p),
            "CFGetTypeID": ([C.c_void_p], C.c_ulong),
            "CFBooleanGetValue": ([C.c_void_p], C.c_bool),
            "CFNumberGetValue": ([C.c_void_p, C.c_int, C.c_void_p], C.c_bool),
            "CFRelease": ([C.c_void_p], None),
        }
        for name, (args, result) in signatures.items():
            getattr(self.cf, name).argtypes, getattr(self.cf, name).restype = args, result
        for name in ["CFStringGetTypeID", "CFNumberGetTypeID", "CFBooleanGetTypeID"]:
            getattr(self.cf, name).restype = C.c_ulong
        signatures = {
            "AXUIElementCreateApplication": ([C.c_int], C.c_void_p),
            "AXUIElementCopyAttributeValue": ([C.c_void_p, C.c_void_p, C.POINTER(C.c_void_p)], C.c_int),
            "AXUIElementPerformAction": ([C.c_void_p, C.c_void_p], C.c_int),
            "AXUIElementSetMessagingTimeout": ([C.c_void_p, C.c_float], C.c_int),
            "AXIsProcessTrusted": ([], C.c_bool),
            "AXValueGetValue": ([C.c_void_p, C.c_int, C.c_void_p], C.c_bool),
        }
        for name, (args, result) in signatures.items():
            getattr(self.ax, name).argtypes, getattr(self.ax, name).restype = args, result
        if not self.ax.AXIsProcessTrusted():
            raise RuntimeError("Accessibility permission is unavailable for this Python process")
        self.app = self.ax.AXUIElementCreateApplication(pid)
        self.ax.AXUIElementSetMessagingTimeout(self.app, 1.0)
        self.strings = {}
        self.owned = []

    def pair(self, element, attribute, kind):
        pointer = self.get(element, attribute)
        pair = (C.c_double * 2)()
        if pointer and self.ax.AXValueGetValue(pointer, kind, C.byref(pair)):
            return tuple(pair)
        return ()

    def click(self, node):
        """Target only the center of a freshly read, positive native AX frame."""
        from wps_quality_pixels import frame
        bounds = frame(node)
        class Point(C.Structure):
            _fields_ = [("x", C.c_double), ("y", C.c_double)]
        point = Point(bounds["x"] + bounds["width"] / 2, bounds["y"] + bounds["height"] / 2)
        cg = C.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        cg.CGEventCreateMouseEvent.argtypes = [C.c_void_p, C.c_uint32, Point, C.c_uint32]
        cg.CGEventCreateMouseEvent.restype = C.c_void_p
        cg.CGEventPost.argtypes = [C.c_uint32, C.c_void_p]
        self.check_time()
        if self.value(self.get(self.app, "AXFrontmost")) != 1:
            raise RuntimeError("Refusing native WPS mouse input while WPS is not frontmost")
        for event_type in (1, 2):
            event = cg.CGEventCreateMouseEvent(None, event_type, point, 0)
            if not event:
                raise RuntimeError("Cannot create the bounded WPS native mouse event")
            try:
                cg.CGEventPost(0, event)
                # Give Qt a normal mouse-down interval before releasing the
                # bounded native control click.
                if event_type == 1:
                    time.sleep(0.15)
            finally:
                self.cf.CFRelease(event)

    def check_time(self):
        if time.monotonic() >= self.deadline:
            raise TimeoutError("WPS accessibility deadline exceeded")

    def string(self, text):
        if text not in self.strings:
            self.strings[text] = self.cf.CFStringCreateWithCString(None, text.encode(), 0x08000100)
        return self.strings[text]

    def get(self, element, attribute):
        self.check_time()
        result = C.c_void_p()
        error = self.ax.AXUIElementCopyAttributeValue(element, self.string(attribute), C.byref(result))
        if error or not result.value:
            return None
        self.owned.append(result.value)
        return result.value

    def value(self, pointer):
        if not pointer:
            return None
        kind = self.cf.CFGetTypeID(pointer)
        if kind == self.cf.CFStringGetTypeID():
            size = max(64, self.cf.CFStringGetLength(pointer) * 4 + 1)
            buffer = C.create_string_buffer(size)
            if self.cf.CFStringGetCString(pointer, buffer, size, 0x08000100):
                return buffer.value.decode("utf-8")
        elif kind == self.cf.CFBooleanGetTypeID():
            return int(self.cf.CFBooleanGetValue(pointer))
        elif kind == self.cf.CFNumberGetTypeID():
            result = C.c_longlong()
            if self.cf.CFNumberGetValue(pointer, 4, C.byref(result)):
                return result.value
        return None

    def array(self, pointer):
        if not pointer:
            return []
        return [self.cf.CFArrayGetValueAtIndex(pointer, i) for i in range(self.cf.CFArrayGetCount(pointer))]

    def snapshot(self):
        # A transient Qt tooltip can appear as an AXDialog between opening
        # the export list and reading its rows. Never discard a dialog from a
        # snapshot. Wait for a clean, freshly read tree before using any node.
        roots = self._read_tree()
        for _ in range(3):
            if not any(root.title == "KToolTipWidget" and is_blocking_dialog(root)
                       for root in roots):
                break
            self.check_time()
            time.sleep(0.25)
            self.check_time()
            roots = self._read_tree()
        return roots

    def _read_tree(self):
        for pointer in self.owned:
            self.cf.CFRelease(pointer)
        self.owned = []
        count = 0

        def read(element, depth=0):
            nonlocal count
            count += 1
            if count > 6000 or depth > 30:
                raise RuntimeError("WPS accessibility tree exceeded the safe inspection bound")
            attrs = [self.value(self.get(element, name)) for name in
                     ["AXRole", "AXTitle", "AXDescription", "AXValue", "AXSubrole",
                      "AXIdentifier", "AXModal", "AXMain"]]
            return Node(element, attrs[0] or "", attrs[1] or "", attrs[2] or "", attrs[3], attrs[4] or "",
                        [read(child, depth + 1) for child in self.array(self.get(element, "AXChildren"))],
                        identifier=attrs[5] or "", modal=attrs[6], main=attrs[7],
                        position=self.pair(element, "AXPosition", 1),
                        size=self.pair(element, "AXSize", 2))

        windows = [read(window) for window in self.array(self.get(self.app, "AXWindows"))]
        menu = self.get(self.app, "AXMenuBar")
        if menu:
            windows.append(read(menu))
        return windows

    def press(self, node, action="AXPress"):
        self.check_time()
        error = self.ax.AXUIElementPerformAction(node.element, self.string(action))
        if error:
            raise RuntimeError(f"Accessibility action {action} failed ({error}) for {node.role} {node.text!r}")


def one(nodes, predicate, label):
    matches = [node for root in nodes for node in root.walk() if predicate(node)]
    if len(matches) != 1:
        raise RuntimeError(f"Expected one {label}, found {len(matches)}")
    return matches[0]


def is_blocking_dialog(root):
    if not ("Dialog" in root.subrole or root.role == "AXDialog"):
        return False
    if (root.title == "Window" and root.children
            and all(child.title == "WindowSharingSessionButton" for child in root.children)):
        return False
    # macOS exposes its input-source indicator as an untitled AXDialog owned
    # by the host application. Exempt only the observed non-modal leaf shape;
    # an unknown empty dialog or incomplete AX metadata must still block.
    if (root.role == "AXWindow" and root.subrole == "AXDialog"
            and not root.title and not root.description and root.value is None
            and root.modal == 0 and root.main == 0 and len(root.children) == 1):
        button = root.children[0]
        if (button.role == "AXButton" and not button.title
                and button.identifier == "InputSource"
                and re.fullmatch(r"com\.apple\.inputmethod\.[A-Za-z0-9_.-]+", button.description)
                and button.value is None and not button.children):
            return False
    return True


def _is_modal_node(node):
    return (is_blocking_dialog(node) or node.role == "AXSheet"
            or "Sheet" in node.subrole or node.modal == 1)


def _modal_nodes(roots):
    """Return the most specific visible modal nodes, without duplicate ancestors."""
    candidates = [node for root in roots for node in root.walk() if _is_modal_node(node)]
    return [node for node in candidates
            if not any(other is not node and _is_descendant(other, node) for other in candidates)]


def _is_descendant(node, ancestor):
    return any(child is node for child in ancestor.walk() if child is not ancestor)


def _save_prompt_buttons(prompt):
    buttons = [node for node in prompt.walk() if node.role == "AXButton"]
    save = [node for node in buttons if node.title in {"保存", "Save"}]
    discard = [node for node in buttons if node.title in {"不保存", "Don't Save", "Do Not Save"}]
    if len(save) == 1 and len(discard) == 1:
        return save[0], discard[0]
    return None


def _contains_owned_filename(node, filename):
    return any(filename in text for item in node.walk()
               for text in (item.title, item.description, item.text) if text)


def close_owned_working_copy(ax, source):
    """Close only the uniquely titled UUID copy and dismiss its bound save prompt."""
    if not re.fullmatch(r"tex2word-wps-[0-9a-f]{32}\.docx", source.name):
        raise RuntimeError("Cannot close a working copy without its generated UUID filename")

    close_requested = False
    close_attempts = 0
    max_close_attempts = 3
    discard_clicked = False
    while True:
        ax.check_time()
        roots = ax.snapshot()
        owned = [root for root in roots if root.role == "AXWindow" and root.title == source.name]
        if len(owned) > 1:
            raise RuntimeError(f"Working-copy cleanup became ambiguous: found {len(owned)} exact-title windows")

        modals = _modal_nodes(roots)
        if modals:
            if not close_attempts:
                raise RuntimeError("Cannot close the owned working copy while an unknown WPS modal is present")
            prompts = [(prompt, _save_prompt_buttons(prompt)) for prompt in modals]
            prompts = [(prompt, buttons) for prompt, buttons in prompts if buttons is not None]
            bound = []
            for prompt, buttons in prompts:
                attached_to_owned = bool(owned) and _is_descendant(prompt, owned[0])
                named_for_owned = _contains_owned_filename(prompt, source.name)
                if attached_to_owned or named_for_owned:
                    bound.append((prompt, buttons))
            if len(modals) != 1 or len(bound) != 1:
                raise RuntimeError("Working-copy cleanup stopped at an unknown or unbound WPS modal")
            if discard_clicked:
                time.sleep(0.15)
                continue
            ax.press(bound[0][1][1])
            discard_clicked = True
            continue

        if not owned:
            return {"status": "closed", "window_title": source.name,
                    "save_prompt_dismissed": discard_clicked}
        if not close_requested:
            if close_attempts >= max_close_attempts:
                raise RuntimeError("Cannot confirm the owned working copy closed after bounded AX retries")
            close_buttons = [node for node in owned[0].children
                             if node.role == "AXButton" and node.subrole == "AXCloseButton"]
            if len(close_buttons) != 1:
                raise RuntimeError(f"Cannot close the owned working copy safely: found {len(close_buttons)} window close buttons")
            # AX can time out after WPS has already opened the save prompt.
            # Record the request before pressing, then authorize only a prompt
            # explicitly bound to this same UUID on the following snapshot.
            close_attempts += 1
            try:
                ax.press(close_buttons[0])
            except RuntimeError as error:
                # kAXErrorCannotComplete (-25204) means the request was not
                # confirmed. WPS may still be processing the close callback;
                # re-read the tree before deciding whether a retry is safe.
                if "-25204" not in str(error):
                    raise
                time.sleep(0.15)
                continue
            close_requested = True
            continue
        # A successful AXPress can complete asynchronously. If the window is
        # still present after a bounded wait, reacquire the unique close button
        # and retry; any modal is handled by the branch above.
        time.sleep(0.15)
        close_requested = False


def export_rows(dialog):
    """Return flat Qt export rows without guessing screen positions."""
    rows = []
    for parent in dialog.walk():
        children = parent.children
        for index, child in enumerate(children):
            if child.role != "AXCheckBox" or child.title:
                continue
            following = []
            for sibling in children[index + 1:]:
                if sibling.role == "AXCheckBox":
                    break
                following.append(sibling)
            labels = [node.text for node in following if re.fullmatch(r".+\.docx", node.text, re.I)]
            if len(labels) == 1:
                pages = [node.description for root in following for node in root.walk()
                         if re.fullmatch(r"当前文档共\d+页", node.description)]
                rows.append({"name": re.sub(r"^\d+ ", "", labels[0]), "checkbox": child,
                             "pages": int(re.search(r"\d+", pages[0]).group()) if pages else None,
                             "ranges": [int(n.value) for r in following for n in r.walk()
                                        if n.role == "AXTextField" and isinstance(n.value, str) and n.value.isdigit()]})
    return rows


def _owned_preview_identity(dialog, source):
    filenames = [n for n in dialog.walk() if re.fullmatch(r".+\.docx", n.description, re.I)]
    if len(filenames) != 1 or filenames[0].description != source.name:
        raise RuntimeError("The single-document preview identity does not match the owned working copy")
    names = [parent.children[index + 1]
             for parent in dialog.walk() for index, child in enumerate(parent.children[:-1])
             if child.text == "输出名称"]
    if len(names) != 1 or names[0].role not in {"AXTextArea", "AXTextField"} or names[0].value != source.stem:
        raise RuntimeError("The single-document preview output name does not match the owned working copy")
    return filenames[0]


def cleanup_failed_owned_export(ax, source, native_export_success=False):
    """Cancel only this run's identified export UI, then close its UUID copy.

    Page-count validation is irrelevant to cancelling an owned preview. Its
    exact filename and editable output name must both still identify the copy.
    Unknown prompts and foreign export windows remain untouched.
    """
    if not re.fullmatch(r"tex2word-wps-[0-9a-f]{32}\.docx", source.name):
        raise RuntimeError("Cannot clean up an export without its generated UUID filename")
    attempts = {}
    while True:
        ax.check_time()
        roots = ax.snapshot()
        exports = [root for root in roots if root.title == "输出为PDF"]
        completions = [root for root in roots if root.title == "完成提示"]
        allowed = exports + (completions if native_export_success else [])
        if any(not any(node is known for known in allowed) for node in _modal_nodes(roots)):
            raise RuntimeError("Failed-export cleanup stopped at an unknown WPS modal")
        if completions and not native_export_success:
            raise RuntimeError("Failed-export cleanup cannot identify the completion dialog")
        if not exports:
            if completions:
                raise RuntimeError("Failed-export cleanup cannot bind the completion dialog to its export")
            return close_owned_working_copy(ax, source)
        if len(exports) != 1 or len(completions) > 1:
            raise RuntimeError("Failed-export cleanup found ambiguous export windows")
        dialog = exports[0]
        rows = export_rows(dialog)
        if rows:
            if len([row for row in rows if row["name"] == source.name]) != 1:
                raise RuntimeError("Failed-export cleanup could not verify the export-list identity")
            if any(row["checkbox"].value not in (0, 1) for row in rows):
                raise RuntimeError("Failed-export cleanup cannot read the export selection")
            if any(row["name"] != source.name and row["checkbox"].value == 1 for row in rows):
                raise RuntimeError("Failed-export cleanup stopped at a foreign export selection")
        else:
            _owned_preview_identity(dialog, source)
        target = completions[0] if completions else dialog
        attempts[target.title] = attempts.get(target.title, 0) + 1
        if attempts[target.title] > 3:
            raise RuntimeError("Failed-export cleanup could not confirm its dialog closed")
        buttons = [node for node in target.children
                   if node.role == "AXButton" and node.subrole == "AXCloseButton"]
        if len(buttons) != 1:
            raise RuntimeError("Failed-export cleanup could not identify one dialog close button")
        try:
            ax.press(buttons[0])
        except RuntimeError as error:
            if "-25204" not in str(error):
                raise
        time.sleep(0.15)


def owned_preview_pages(dialog, source):
    """Validate the observed UUID preview without opening its add-file picker."""
    if not re.fullmatch(r"tex2word-wps-[0-9a-f]{32}\.docx", source.name):
        raise RuntimeError("Cannot identify an owned single-document preview UUID")
    one([dialog], lambda n: n.text == "效果预览", "single-document preview marker")
    preview_value = _owned_preview_identity(dialog, source).value
    preview = re.fullmatch(re.escape(source.name) + r" (0|[1-9]\d*) 页", str(preview_value))
    # Captured on real WPS: the filename appears first, then WPS appends
    # the rendered page count. Exact identity without a count is pending.
    if preview_value not in (None, "", source.name) and not preview:
        raise RuntimeError(f"The owned single-document preview filename or page count is malformed: {preview_value!r}")
    count_nodes = [n for n in dialog.walk() if n.description.startswith("当前文档共")]
    ranges = [n for n in count_nodes if n.role == "AXGroup"]
    summaries = [n for n in count_nodes if n.role == "AXStaticText"]
    if len(ranges) > 1 or len(summaries) > 1 or len(ranges) + len(summaries) != len(count_nodes):
        raise RuntimeError("The owned single-document preview has duplicate page counts")
    counts = []
    for node in count_nodes:
        match = re.fullmatch(r"当前文档共(0|[1-9]\d*)页", node.description)
        if not match or (node.role == "AXStaticText" and node.value != f"{match[1]} 页"):
            raise RuntimeError("The owned single-document preview page count is malformed")
        counts.append(int(match[1]))
    if len(set(counts)) > 1:
        raise RuntimeError("The owned single-document preview page count is inconsistent")
    total = re.fullmatch(r"当前文档共(0|[1-9]\d*)页", ranges[0].description) if ranges else None
    # WPS also exposes the filename and its adjacent page summary as
    # separate AXStaticText nodes. Require that exact observed pair; a
    # filename-only node without the summary remains pending.
    pages = int(preview[1]) if preview else (counts[0] if preview_value == source.name and summaries else None)
    if pages and total and int(total[1]) > 0 and pages != int(total[1]):
        raise RuntimeError("The owned single-document preview page count is inconsistent")
    # WPS can expose the verified owned preview before either page label is
    # populated. Keep polling under the worker's existing deadline; identity,
    # malformed metadata, and conflicting positive counts still fail closed.
    if not pages or not total or total[1] == "0":
        return None
    return pages


def wait_for_export_rows(source, wait_for):
    """Await real export rows; a preview's navigation is not an output range."""
    def ready(roots):
        dialog = one(roots, lambda n: n.title == "输出为PDF" and n.role in {"AXWindow", "AXDialog"},
                     "PDF export dialog")
        foreign = [root.title for root in roots if root is not dialog
                   and is_blocking_dialog(root)]
        if foreign:
            raise RuntimeError(f"Unexpected WPS dialog during owned export preparation: {foreign}")
        rows = export_rows(dialog)
        owned = [row for row in rows if row["name"] == source.name]
        if len(owned) > 1:
            raise RuntimeError("The export list contains duplicate working-copy rows")
        if owned and owned[0]["pages"]:
            return dialog, rows
        if any(n.text == "效果预览" for n in dialog.walk()):
            pages = owned_preview_pages(dialog, source)
            if pages is None:
                return None
            # On real WPS this button adds files; it is not a display-mode
            # switch. The range group exposes only the document's page count,
            # not its selected bounds. Never substitute preview navigation.
            raise RuntimeError("The owned single-document preview does not expose verifiable output range fields")
        return None

    return wait_for(ready, "wait-owned-export-list")


def selected_high_quality(dialog):
    """Require a selected value; WPS may label an entire popup by its first item.

    The installed single-preview UI exposes the high label even while its
    visible selection is standard. That title and a successful AXPress are
    therefore insufficient evidence. Unsupported value-less controls fail.
    """
    labels = {"高清品质（文件体积大）", "标准品质（文件体积适中）", "低清品质（文件体积小）"}
    quality = one([dialog], lambda n: n.role == "AXPopUpButton"
                  and (n.title in labels or isinstance(n.value, str) and n.value in labels),
                  "PDF quality popup")
    if quality.value != "高清品质（文件体积大）":
        raise RuntimeError("Cannot verify selected high quality from the PDF quality popup value")
    return {"attribute": "AXValue", "value": quality.value}


def ensure_high_quality(ax, dialog, request, deadline):
    """Verify native selected content, then select and reverify when supported.

    An explicit unknown accessibility value still fails. The exact-image path
    is limited to its observed WPS build/theme/scale and includes fresh capture
    evidence. No click or constant popup title certifies selection.
    """
    from wps_quality_pixels import frame, verify_native_quality
    labels = {"高清品质（文件体积大）", "标准品质（文件体积适中）", "低清品质（文件体积小）"}
    quality = one([dialog], lambda n: n.role == "AXPopUpButton" and n.title in labels, "PDF quality popup")
    if quality.value is not None or not getattr(ax, "pid", None) or not dialog.position or not quality.position:
        return selected_high_quality(dialog)
    parent = Path(request["state_path"]).parent
    def verify(current_dialog, current_quality):
        return verify_native_quality(ax, current_dialog, current_quality, parent,
                                     max(0.1, deadline - time.monotonic()), request["application_path"])
    try:
        return verify(dialog, quality)
    except ValueError as error:
        # Only an exact-content mismatch authorizes a selection attempt.
        # Capture, version, frame and identity failures remain fatal.
        if "native control pixels differ" not in str(error):
            raise
    before = frame(quality)
    ax.click(quality)
    menu = None
    for _ in range(20):
        roots = ax.snapshot()
        candidates = []
        for root in roots:
            if not (root.role == "AXWindow" and root.subrole == "AXDialog" and not root.title):
                continue
            items = [n for n in root.walk() if n.role == "AXMenuItem"]
            if len(items) != 3:
                continue
            frames = [frame(n) for n in items]
            if (all(f["x"] == before["x"] and f["width"] == before["width"] for f in frames)
                    and frames[0]["y"] >= before["y"] + before["height"]
                    and frames[0]["y"] <= before["y"] + before["height"] + 10
                    and frames[0]["y"] < frames[1]["y"] < frames[2]["y"]):
                candidates.append((root, items))
        if len(candidates) == 1:
            menu = candidates[0]
            break
        if len(candidates) > 1:
            raise RuntimeError("WPS quality selection menu became ambiguous")
        time.sleep(0.05)
    if menu is None:
        raise RuntimeError("Cannot identify the native WPS quality selection menu")
    ax.click(menu[1][0])
    time.sleep(0.15)
    roots = ax.snapshot()
    current = one(roots, lambda n: n.title == "输出为PDF" and n.role in {"AXWindow", "AXDialog"}, "PDF export dialog")
    quality = one([current], lambda n: n.role == "AXPopUpButton" and n.title in labels, "PDF quality popup")
    evidence = verify(current, quality)
    return {**evidence, "selection": "native-menu-first-item-followed-by-exact-visible-content-verification"}


def wps_pids(bounded):
    try:
        output = bounded(["/usr/bin/pgrep", "-x", "wpsoffice"]).stdout
    except subprocess.CalledProcessError as error:
        if error.returncode == 1:
            return set()
        raise
    lines = output.splitlines()
    if any(not line.strip().isdigit() or int(line) <= 0 for line in lines):
        raise RuntimeError("Invalid WPS process inventory")
    return {int(line) for line in lines}


def instance_identity(pid, bounded, expected=None):
    # NSRunningApplication targets one PID. Launch Services' open -a can
    # instead route a document to an older instance with stale font caches.
    script = (
        'ObjC.import("AppKit"); '
        f'var a = $.NSRunningApplication.runningApplicationWithProcessIdentifier({int(pid)}); '
        'var result = null; '
        'if (!a.isNil()) { '
        'result = {pid: Number(a.processIdentifier), bundle: ObjC.unwrap(a.bundleIdentifier), '
        'path: ObjC.unwrap(a.bundleURL.path), executable: ObjC.unwrap(a.executableURL.path), '
        'launched_at: a.launchDate.timeIntervalSince1970}; '
    )
    if expected is not None:
        script += (f'var expected = {json.dumps(expected)}; '
                   'if (Object.keys(expected).some(function(k) { return result[k] !== expected[k]; })) '
                   '{ throw Error("Owned WPS process identity changed"); } '
                   # JXA invokes zero-argument Objective-C selectors through
                   # property access; calling the returned BOOL would fail.
                   'result.termination_requested = Boolean(a.terminate); ')
    script += '} JSON.stringify(result);'
    return json.loads(bounded(["/usr/bin/osascript", "-l", "JavaScript", "-e", script]).stdout)


def select_wps_instance(request, bounded, save):
    before = wps_pids(bounded)
    if not request.get("fresh_instance"):
        if not before:
            bounded(["/usr/bin/open", "-a", request["application_path"]])
            before = wps_pids(bounded)
        if not before:
            raise RuntimeError("WPS did not start")
        pid = min(before)
        save("select-existing-instance", instance_mode="reuse", pid=pid)
        return pid, None

    source = Path(request["working_copy"])
    if not re.fullmatch(r"tex2word-wps-[0-9a-f]{32}\.docx", source.name):
        raise RuntimeError("Fresh WPS instance requires a UUID working copy")
    save("launch-fresh-instance", instance_mode="fresh", preexisting_pids=sorted(before),
         working_copy=str(source))
    # Pass the document in this same launch. A later open -a can send it to
    # another instance even after the new process has already been selected.
    bounded(["/usr/bin/open", "-n", "-a", request["application_path"], str(source)])
    while True:
        created = wps_pids(bounded) - before
        save("wait-fresh-instance", candidate_pids=sorted(created))
        if len(created) > 1:
            raise RuntimeError("Fresh WPS launch is ambiguous; no process selected")
        if created:
            pid = created.pop()
            identity = instance_identity(pid, bounded)
            application = Path(request["application_path"]).resolve()
            if (not identity or identity.get("pid") != pid
                    or identity.get("bundle") != "com.kingsoft.wpsoffice.mac"
                    or identity.get("path") != str(application)
                    or identity.get("executable") != str(application / "Contents/MacOS/wpsoffice")
                    or not isinstance(identity.get("launched_at"), (float, int))):
                raise RuntimeError("Fresh WPS process identity does not match the configured application")
            save("selected-fresh-instance", pid=pid, process=identity)
            return pid, identity
        time.sleep(0.15)


def close_owned_instance(ax, identity, bounded):
    pid = identity["pid"]
    if pid not in wps_pids(bounded):
        return {"status": "already-exited", "pid": pid, "exit_observed": True}
    # Never quit a process after a user has opened another document in it.
    # Even an unknown home window or dialog is retained for inspection.
    roots = ax.snapshot()
    if not roots or any(root.role != "AXMenuBar" for root in roots):
        raise RuntimeError("Owned WPS instance has windows or incomplete AX state; leave it running")
    result = instance_identity(pid, bounded, expected=identity)
    if not result or not result.get("termination_requested"):
        raise RuntimeError("Owned WPS instance did not accept graceful termination")
    while pid in wps_pids(bounded):
        time.sleep(0.15)
    return {"status": "terminated", "pid": pid, "exit_observed": True}


def finish_owned_instance(context):
    identity = context.get("instance")
    if identity is None:
        return
    evidence, save = context["evidence"], context["save"]
    ax = context["ax"]
    ax.deadline = context["deadline"]

    def bounded(command):
        ax.check_time()
        return subprocess.run(command, check=True, capture_output=True, text=True,
                              timeout=max(0.1, min(5, context["deadline"] - time.monotonic())))

    try:
        if not evidence.get("owned_document_closed"):
            raise RuntimeError("Working copy is not confirmed closed; leave the owned WPS instance running")
        cleanup = close_owned_instance(ax, identity, bounded)
    except Exception as error:
        save("instance-cleanup-failed", success=False, instance_cleanup={
            "status": "failed", "pid": identity["pid"], "error": str(error)})
        raise
    save(evidence["stage"], instance_cleanup=cleanup)


def _run(request, cleanup_context):
    cleanup_deadline = time.monotonic() + request["timeout"]
    # Leave time for safe cancellation/closure even when readiness times out.
    deadline = cleanup_deadline - min(10, request["timeout"] * 0.2)
    state_path = Path(request["state_path"])
    evidence = {"stage": "start", "success": False}

    def save(stage, **values):
        evidence.update(stage=stage, **values)
        write_json(state_path, evidence)

    def bounded(command):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("WPS worker deadline exceeded")
        return subprocess.run(command, check=True, capture_output=True, text=True, timeout=min(10, remaining))

    try:
        pid, instance = select_wps_instance(request, bounded, save)
        ax = Accessibility(pid, deadline)
    except Exception as error:
        if request.get("fresh_instance"):
            save("instance-initialization-failed", success=False,
                 failure_stage=evidence["stage"], failure_error=str(error),
                 instance_cleanup={"status": "not-attempted",
                                   "reason": "Process ownership or window state could not be verified"})
        raise
    source = Path(request["working_copy"])
    if instance is not None:
        cleanup_context.update(ax=ax, source=source, save=save, evidence=evidence,
                               deadline=cleanup_deadline, instance=instance)

    def wait_for(predicate, stage):
        save(stage)
        while True:
            ax.check_time()
            roots = ax.snapshot()
            result = predicate(roots)
            if result:
                return result
            time.sleep(0.15)

    roots = ax.snapshot()
    dialogs = [root.title for root in roots if is_blocking_dialog(root)]
    if dialogs:
        raise RuntimeError(f"WPS has an existing dialog; leave it untouched and resolve it first: {dialogs}")
    cleanup_context.update(ax=ax, source=source, save=save, evidence=evidence,
                           deadline=cleanup_deadline, instance=instance)
    save("open-working-copy", working_copy=str(source))
    if instance is None:
        bounded(["/usr/bin/open", "-a", request["application_path"], str(source)])
    wait_for(lambda roots: any(root.title == source.name for root in roots), "wait-owned-document")
    roots = ax.snapshot()
    file_menu = one(roots, lambda node: node.role == "AXMenuBarItem" and node.title == "文件", "File menu")
    ax.press(file_menu)
    roots = ax.snapshot()
    export_item = one(roots, lambda node: node.role == "AXMenuItem" and node.title == "输出为PDF...", "native PDF export menu item")
    save("open-pdf-export")
    ax.press(export_item)
    wait_for(lambda roots: any(root.title == "输出为PDF" for root in roots), "wait-pdf-export")
    dialog, rows = wait_for_export_rows(source, wait_for)
    for row in rows:
        desired = int(row["name"] == source.name)
        if row["checkbox"].value not in (0, 1):
            raise RuntimeError("An export-row selection has an unsupported accessibility value")
        if row["checkbox"].value != desired:
            ax.press(row["checkbox"])
    roots = ax.snapshot()
    dialog = one(roots, lambda node: node.title == "输出为PDF" and node.role in {"AXWindow", "AXDialog"}, "PDF export dialog")
    rows = export_rows(dialog)
    selected = [row for row in rows if row["checkbox"].value == 1]
    if len(selected) != 1 or selected[0]["name"] != source.name or not selected[0]["pages"]:
        raise RuntimeError("Refusing export: selected files or page count do not match the working copy")
    save("verify-pdf-settings")
    normal = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "PDF", "ordinary PDF radio")
    scanned = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "扫描型 PDF", "scanned PDF radio")
    if normal.value != 1 or scanned.value != 0:
        ax.press(normal)
        roots = ax.snapshot()
        dialog = one(roots, lambda n: n.title == "输出为PDF" and n.role in {"AXWindow", "AXDialog"}, "PDF export dialog")
        normal = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "PDF", "ordinary PDF radio")
        scanned = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "扫描型 PDF", "scanned PDF radio")
    if normal.value != 1 or scanned.value != 0:
        raise RuntimeError("Ordinary PDF was not selected; refusing scanned-image export")
    quality_evidence = ensure_high_quality(ax, dialog, request, deadline)
    # Quality selection can refresh the native AX tree and release the old
    # element references. Rebind all settings and the export action to its
    # current dialog rather than pressing a stale Start button.
    roots = ax.snapshot()
    dialog = one(roots, lambda n: n.title == "输出为PDF" and n.role in {"AXWindow", "AXDialog"}, "PDF export dialog")
    rows = export_rows(dialog)
    selected = [row for row in rows if row["checkbox"].value == 1]
    if len(selected) != 1 or selected[0]["name"] != source.name or not selected[0]["pages"]:
        raise RuntimeError("Export selection changed during high-quality verification")
    normal = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "PDF", "ordinary PDF radio")
    scanned = one([dialog], lambda n: n.role == "AXRadioButton" and n.title == "扫描型 PDF", "scanned PDF radio")
    if normal.value != 1 or scanned.value != 0:
        raise RuntimeError("Ordinary PDF selection changed during high-quality verification")
    one([dialog], lambda n: n.role == "AXPopUpButton" and n.title in {"源文件夹", "自定义文件夹"}, "local output location")
    directories = {n.description for n in dialog.walk() if n.description.startswith("/") and Path(n.description).is_dir()}
    if len(directories) != 1:
        raise RuntimeError(f"Could not identify one actual local output directory: {sorted(directories)}")
    native_pdf = Path(directories.pop()) / source.with_suffix(".pdf").name
    if native_pdf.exists():
        raise RuntimeError(f"Unique native output unexpectedly exists: {native_pdf}")
    target = selected[0]
    # Only this row's range fields may authorize the export; other open
    # documents remain in the dialog as unselected rows.
    ranges = target["ranges"]
    if ranges != [1, target["pages"]]:
        raise RuntimeError(f"Export range is not exactly all working-copy pages: {ranges}")
    save("export-ordinary-pdf", selected_files=[source.name], expected_pages=target["pages"],
         normal_pdf=normal.value, scanned_pdf=scanned.value, quality="high",
         quality_evidence=quality_evidence, page_range=ranges, native_output=str(native_pdf))
    button = one([dialog], lambda n: n.role == "AXButton" and n.title == "开始输出", "Start export button")
    ax.press(button)
    def succeeded(roots):
        for root in roots:
            if root.title == "完成提示":
                return any(n.text == "成功输出 1 个 PDF 文档" for n in root.walk())
        return False
    wait_for(succeeded, "wait-native-success")
    save("native-success", success=True, native_export_success=True,
         success_message="成功输出 1 个 PDF 文档", native_output=str(native_pdf))
    # Close only the owned completion dialog and export window.
    roots = ax.snapshot()
    completion = one(roots, lambda n: n.title == "完成提示" and n.role in {"AXWindow", "AXDialog"}, "owned completion dialog")
    close = [n for n in completion.children if n.role == "AXButton" and n.subrole == "AXCloseButton"]
    if len(close) != 1:
        raise RuntimeError("Cannot close the owned completion dialog safely")
    ax.press(close[0])
    roots = ax.snapshot()
    exports = [root for root in roots if root.title == "输出为PDF"]
    if exports:
        if len(exports) != 1:
            raise RuntimeError("Unexpected export dialogs after successful export")
        own_rows = [row for row in export_rows(exports[0]) if row["checkbox"].value == 1]
        # WPS clears all selections after its completion notice. A still
        # selected foreign row indicates concurrent user interaction.
        if any(row["name"] != source.name for row in own_rows):
            raise RuntimeError("Export selection changed before cleanup; leave the dialog untouched")
        close = [n for n in exports[0].children if n.role == "AXButton" and n.subrole == "AXCloseButton"]
        if len(close) != 1:
            raise RuntimeError("Cannot close the owned export dialog safely")
        ax.press(close[0])
    wait_for(lambda roots: not any(root.title in {"输出为PDF", "完成提示"} for root in roots),
             "wait-owned-dialogs-closed")
    save("close-working-copy", success=False, native_export_success=True,
         owned_dialogs_closed=True, owned_document_closed=False,
         working_copy_cleanup={"status": "pending", "window_title": source.name})
    try:
        cleanup = close_owned_working_copy(ax, source)
    except Exception as error:
        save("working-copy-cleanup-failed", success=False, native_export_success=True,
             owned_dialogs_closed=True, owned_document_closed=False,
             working_copy_cleanup={"status": "failed", "window_title": source.name,
                                   "error": f"{type(error).__name__}: {error}"})
        raise RuntimeError(f"Native PDF exported, but safe working-copy cleanup failed: {error}") from error
    save("native-success", success=True, native_export_success=True,
         owned_dialogs_closed=True, owned_document_closed=True, working_copy_cleanup=cleanup)
    return evidence


def run(request):
    cleanup_context = {}
    try:
        result = _run(request, cleanup_context)
    except Exception as error:
        if cleanup_context:
            ax, source = cleanup_context["ax"], cleanup_context["source"]
            evidence, save = cleanup_context["evidence"], cleanup_context["save"]
            failure_stage = evidence["stage"]
            ax.deadline = cleanup_context["deadline"]
            try:
                cleanup = cleanup_failed_owned_export(
                    ax, source, native_export_success=evidence.get("native_export_success", False))
            except Exception as cleanup_error:
                save("failed-export-cleanup-failed", success=False,
                     failure_stage=failure_stage, failure_error=str(error),
                     owned_document_closed=False, working_copy_cleanup={
                         "status": "failed", "window_title": source.name,
                         "error": f"{type(cleanup_error).__name__}: {cleanup_error}"})
            else:
                save("failed-export-cleaned-up", success=False,
                     failure_stage=failure_stage, failure_error=str(error),
                     owned_document_closed=True, working_copy_cleanup=cleanup)
            try:
                finish_owned_instance(cleanup_context)
            except Exception:
                pass  # Keep the original export failure and the cleanup evidence.
        raise
    finish_owned_instance(cleanup_context)
    return result


if __name__ == "__main__":
    request = json.loads(Path(sys.argv[1]).read_text())
    try:
        print(json.dumps(run(request), ensure_ascii=False))
    except Exception as error:
        print(json.dumps({"success": False, "error": str(error)}, ensure_ascii=False))
        sys.exit(1)
