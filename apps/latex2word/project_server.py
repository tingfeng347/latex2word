#!/usr/bin/env python3
"""Local, loopback-only upload workbench for trusted LaTeX project ZIPs.

The worker runs the real project_pipeline.py in a serial queue. This program is
not an untrusted-TeX sandbox and must not be exposed as a public upload service.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import ipaddress
import json
import mimetypes
import os
from pathlib import Path, PurePosixPath
import queue
import re
import secrets
import signal
import socket
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs, unquote, urlsplit
import uuid
import zipfile

try:
    import fcntl
except ImportError:  # Windows uses the same local UI but has no WPS adapter here.
    fcntl = None

APP_DIR = Path(__file__).resolve().parent
ROOT = APP_DIR.parents[1]
WEB = APP_DIR / "project_web"
STAGES = ("prepare", "reference", "convert", "render", "verify", "metrics")
JOB_ID = re.compile(r"^[0-9a-f]{32}$")
TERMINAL = {"completed", "failed", "interrupted"}
ARTIFACTS = {
    "docx": ("result/converted.docx", "converted.docx"),
    "target_pdf": ("result/target-export.pdf", "target-export.pdf"),
    "searchable_pdf": ("result/target-searchable.pdf", "target-searchable.pdf"),
    "result": ("result/result.json", "result.json"),
    "conversion_report": ("result/conversion-report.json", "conversion-report.json"),
    "acceptance_report": ("result/acceptance-report.json", "acceptance-report.json"),
    "metrics": ("result/metrics.json", "metrics.json"),
    "renderer_receipt": ("result/renderer-report.json", "renderer-report.json"),
    "provenance": ("run-provenance.json", "run-provenance.json"),
    "review_template": ("manual-review-template.json", "manual-review-template.json"),
    "convert_log": ("result/convert.log", "convert.log"),
    "render_log": ("result/render.log", "render.log"),
    "verify_log": ("result/verify.log", "verify.log"),
}


def utc_now():
    return datetime.now(timezone.utc).isoformat()


def read_json(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def write_json(path, data):
    path = Path(path)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def safe_file(root, path):
    """Only serve real files inside the job; reject symlink path components."""
    root, path = Path(root).resolve(), Path(path)
    try:
        relative = path.relative_to(root)
    except ValueError:
        return None
    current = root
    for part in relative.parts:
        current = current / part
        if current.is_symlink():
            return None
    try:
        return path if path.resolve().is_relative_to(root) and path.is_file() else None
    except OSError:
        return None


def check_main(value):
    if not value:
        return None
    p = PurePosixPath(value)
    if (len(value) > 500 or "\\" in value or "\x00" in value or p.is_absolute()
            or ".." in p.parts or re.match(r"^[A-Za-z]:", value)
            or p.suffix.lower() != ".tex"):
        raise ValueError("主文件须为 ZIP 内的相对 .tex 路径，例如 paper/main.tex。")
    return p.as_posix()


class JobStore:
    def __init__(self, directory, *, converter=None, pdftoppm=None, timeout=180,
                 job_timeout=1800, max_queued=8, command_factory=None):
        if Path(directory).is_symlink():
            raise ValueError("job directory cannot be a symlink")
        self.directory = Path(directory).resolve()
        self.directory.mkdir(parents=True, exist_ok=True)
        if self.directory.is_symlink():
            raise ValueError("job directory cannot be a symlink")
        self.converter = Path(converter or ROOT / "target/debug/tex2word").resolve()
        self.pdftoppm = pdftoppm
        self.timeout, self.job_timeout = timeout, job_timeout
        self.max_queued, self.command_factory = max_queued, command_factory
        self.token = secrets.token_urlsafe(32)
        self.lock = threading.RLock()
        self.termination_lock = threading.Lock()
        self.pending = queue.Queue()
        self.stop_event = threading.Event()
        self.jobs = {}
        self.process = None
        self.worker = None
        self.directory_lock = (self.directory / ".server.lock").open("a+")
        if fcntl:
            try:
                fcntl.flock(self.directory_lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                self.directory_lock.close()
                raise ValueError("该作业目录已由另一工作台使用。")
        self._recover()

    def _recover(self):
        for folder in sorted(self.directory.iterdir()):
            if not JOB_ID.fullmatch(folder.name) or folder.is_symlink() or not folder.is_dir():
                continue
            job = read_json(folder / "job.json")
            if not isinstance(job, dict) or job.get("id") != folder.name:
                continue
            if job.get("status") == "running":
                job.update(status="interrupted", finished_at=utc_now(),
                           error="应用已停止，原作业中断。请重新上传；未自动重试目标应用导出。")
                write_json(folder / "job.json", job)
            if job.get("status") == "queued":
                if not safe_file(folder, folder / "upload.zip"):
                    job.update(status="failed", finished_at=utc_now(), error="上传文件不可用，请重新上传。")
                    write_json(folder / "job.json", job)
                else:
                    self.pending.put(job["id"])
            self.jobs[job["id"]] = job

    def start(self):
        self.worker = threading.Thread(target=self._work, name="project-queue", daemon=True)
        self.worker.start()

    def close(self):
        self.stop_event.set()
        with self.lock:
            proc = self.process
        if proc and proc.poll() is None:
            self._terminate(proc)
        self.pending.put(None)
        if self.worker:
            self.worker.join(timeout=8)
        self.directory_lock.close()

    def _terminate(self, proc):
        # close() and the queue worker can observe the same shutdown. Let one
        # owner unwind the pipeline, including its finally/persistence path.
        with self.termination_lock:
            if proc.poll() is not None:
                return
            try:
                if os.name == "nt":
                    proc.kill()
                else:
                    os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                if os.name == "nt":
                    proc.kill()
                else:
                    os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=3)
            except (ProcessLookupError, OSError):
                pass

    def create(self, stream, length, filename, main, engine):
        main = check_main(main)
        if engine not in (None, "pdflatex", "xelatex", "lualatex"):
            raise ValueError("不支持的编译引擎。")
        with self.lock:
            if sum(j["status"] == "queued" for j in self.jobs.values()) >= self.max_queued:
                raise OverflowError("队列已满，请等待当前项目完成后再上传。")
            job_id = uuid.uuid4().hex
            folder = self.directory / job_id
            folder.mkdir(mode=0o700)
            upload = folder / "upload.zip"
            digest = hashlib.sha256()
            try:
                with upload.open("xb") as out:
                    remaining = length
                    while remaining:
                        chunk = stream.read(min(1024 * 1024, remaining))
                        if not chunk:
                            raise ValueError("上传未完成，请重新选择 ZIP 上传。")
                        out.write(chunk)
                        digest.update(chunk)
                        remaining -= len(chunk)
                if not zipfile.is_zipfile(upload):
                    raise ValueError("文件不是有效 ZIP，请上传包含完整 LaTeX 项目的 ZIP。")
            except Exception:
                upload.unlink(missing_ok=True)
                folder.rmdir()
                raise
            filename = Path(filename.replace("\\", "/")).name[:180] or "project.zip"
            job = {"id": job_id, "filename": filename, "main": main, "engine": engine,
                   "mode": "native", "status": "queued", "created_at": utc_now(),
                   "upload_bytes": length, "upload_sha256": digest.hexdigest(),
                   "human_review": "unreviewed", "error": None}
            write_json(folder / "job.json", job)
            self.jobs[job_id] = job
            self.pending.put(job_id)
            return self.snapshot(job_id)

    def command(self, job, folder):
        if self.command_factory:
            return self.command_factory(job, folder)
        argv = [sys.executable, str(APP_DIR / "project_pipeline.py"), "project",
                str(folder / "upload.zip"), "--out", str(folder / "run"),
                "--converter", str(self.converter), "--mode", "native",
                "--timeout", str(self.timeout)]
        if job.get("main"):
            argv.extend(["--main", job["main"]])
        if job.get("engine"):
            argv.extend(["--engine", job["engine"]])
        if self.pdftoppm:
            argv.extend(["--pdftoppm", str(self.pdftoppm)])
        return argv

    def _work(self):
        while not self.stop_event.is_set():
            job_id = self.pending.get()
            if job_id is None:
                break
            folder = self.directory / job_id
            with self.lock:
                job = self.jobs[job_id]
                job.update(status="running", started_at=utc_now())
                write_json(folder / "job.json", job)
            error, code = None, None
            try:
                with (folder / "pipeline.log").open("wb") as log:
                    proc = subprocess.Popen(self.command(job, folder), cwd=ROOT,
                                            stdout=log, stderr=subprocess.STDOUT,
                                            start_new_session=os.name != "nt")
                    with self.lock:
                        self.process = proc
                    deadline = time.monotonic() + self.job_timeout
                    while proc.poll() is None:
                        if self.stop_event.wait(0.15):
                            self._terminate(proc)
                            error = "应用已停止，作业中断。请重新上传。"
                            break
                        if time.monotonic() >= deadline:
                            self._terminate(proc)
                            error = "项目超过总时限，已停止。请检查日志并缩小项目后重试。"
                            break
                    code = proc.wait()
            except Exception as exc:
                error = f"无法运行转换流程：{type(exc).__name__}: {exc}"
            result = read_json(folder / "run/result/result.json")
            with self.lock:
                self.process = None
                interrupted = (isinstance(result, dict) and any(
                    value.get("status") == "interrupted" for value in result.get("stages", {}).values()))
                if self.stop_event.is_set() or interrupted or code in (130, 143, -2, -15):
                    job["status"] = "interrupted"
                elif error or code not in (0, 1) or not isinstance(result, dict):
                    job["status"] = "failed"
                else:
                    job["status"] = "completed"
                job.update(finished_at=utc_now(), exit_code=code, error=error)
                if job["status"] == "failed" and not error:
                    job["error"] = ("转换进程异常退出，请查看阶段与运行日志。" if isinstance(result, dict)
                                    else "转换流程未生成完整结果。请查看运行日志中的具体错误。")
                write_json(folder / "job.json", job)

    def artifacts(self, job_id, result=None):
        folder = self.directory / job_id
        run = folder / "run"
        artifacts = {}
        with self.lock:
            terminal = self.jobs.get(job_id, {}).get("status") in TERMINAL
        if terminal:
            for key, (relative, download) in ARTIFACTS.items():
                path = safe_file(folder, run / relative)
                if path:
                    artifacts[key] = {"path": path, "filename": download}
        log = safe_file(folder, folder / "pipeline.log")
        if log:
            artifacts["pipeline_log"] = {"path": log, "filename": "pipeline.log"}
        result = result or read_json(run / "result/result.json") or {}
        reference = result.get("stages", {}).get("reference", {}).get("result", {}).get("pdf", {}).get("path")
        if reference and terminal:
            path = safe_file(run / "result", Path(reference))
            if path and path.suffix.lower() == ".pdf":
                artifacts["reference_pdf"] = {"path": path, "filename": "reference.pdf"}
        return artifacts

    def snapshot(self, job_id):
        with self.lock:
            if job_id not in self.jobs:
                return None
            job = dict(self.jobs[job_id])
        folder = self.directory / job_id
        result = read_json(folder / "run/result/result.json")
        if isinstance(result, dict):
            job["stages"] = {name: {k: v for k, v in result.get("stages", {}).get(name, {}).items()
                                    if k in ("status", "seconds", "error", "reason")} for name in STAGES}
            job["acceptance"] = result.get("acceptance", {})
            job["manual_review"] = result.get("manual_review", {"status": "unreviewed"})
            job["pipeline_error"] = result.get("pipeline_error")
            metrics = result.get("metrics") or {}
            conversion = metrics.get("conversion") or {}
            job["conversion_summary"] = {"coverage": conversion.get("coverage"),
                                          "entry_counts": conversion.get("entry_counts")}
            # A completed process or generated file does not certify quality.
            if job["acceptance"].get("passed") is True:
                job["outcome"] = "accepted"
            elif job["acceptance"].get("machine_passed") is True:
                job["outcome"] = "needs_review"
            else:
                job["outcome"] = "not_accepted"
        else:
            job["stages"] = {name: {"status": "not_run"} for name in STAGES}
            job["acceptance"] = {"passed": None, "machine_passed": None}
            job["manual_review"] = {"status": "unreviewed", "repair_needed": None, "minutes": None}
            job["outcome"] = "pending" if job["status"] not in TERMINAL else "pipeline_error"
        if job["status"] in ("failed", "interrupted"):
            job["outcome"] = "pipeline_error"
        job["current_stage"] = None
        if job["status"] == "running" and not result:
            progress = read_json(folder / "run/result/progress.json")
            base = folder / "run/result"
            if isinstance(progress, dict) and progress.get("schema_version") == 1:
                job["current_stage"] = progress.get("current_stage")
                job["stages"] = {name: {k: v for k, v in progress.get("stages", {}).get(name, {}).items()
                                        if k in ("status", "seconds", "error", "reason")} for name in STAGES}
                job["progress_basis"] = "pipeline_events"
            else:
                candidates = [("prepare", base / "project"), ("reference", base / "reference-build"),
                              ("convert", base / "convert.log"), ("render", base / "render.log"),
                              ("verify", base / "verify.log"), ("metrics", base / "metrics.json")]
                job["current_stage"] = next((name for name, p in reversed(candidates) if p.exists()), "prepare")
                job["progress_basis"] = "log_presence_only"
        job["artifacts"] = [{"key": k, "filename": a["filename"], "bytes": a["path"].stat().st_size,
                             "url": f"/api/jobs/{job_id}/artifacts/{k}"}
                            for k, a in self.artifacts(job_id, result).items()]
        return job

    def list(self):
        with self.lock:
            ids = sorted(self.jobs, key=lambda key: self.jobs[key]["created_at"], reverse=True)[:50]
        return [self.snapshot(key) for key in ids]

    def logs(self, job_id):
        folder = self.directory / job_id
        paths = [("运行", folder / "pipeline.log"),
                 ("转换", folder / "run/result/convert.log"),
                 ("WPS 导出", folder / "run/result/render.log"),
                 ("差异检查", folder / "run/result/verify.log")]
        references = folder / "run/result/reference-build"
        paths += [("参考编译 " + p.name, p) for p in sorted(references.glob("pass-*.log"))[-3:]]
        texts = []
        for title, path in paths:
            if safe_file(folder, path):
                with path.open("rb") as stream:
                    stream.seek(max(0, path.stat().st_size - 6000))
                    texts.append({"title": title, "text": stream.read(6000).decode("utf-8", errors="replace")})
        return texts


class ProjectHTTPServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address, store, max_upload_bytes=128 * 1024 * 1024):
        if not ipaddress.ip_address(address[0]).is_loopback:
            raise ValueError("Only loopback addresses are supported; do not expose trusted TeX execution.")
        if ":" in address[0]:
            self.address_family = socket.AF_INET6
        self.store, self.max_upload_bytes = store, max_upload_bytes
        super().__init__(address, Handler)


class Handler(BaseHTTPRequestHandler):
    server_version = "LaTeXProjectLocal/1.0"
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        self.connection.settimeout(30)

    def log_message(self, format, *args):
        sys.stderr.write(f"{self.log_date_time_string()} {format % args}\n")

    def _host_allowed(self):
        host = self.headers.get("Host", "")
        port = self.server.server_address[1]
        return host in (f"127.0.0.1:{port}", f"localhost:{port}", f"[::1]:{port}")

    def _headers(self, status, content_type, length, filename=None):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
        if filename:
            self.send_header("Content-Disposition", f'attachment; filename="{filename}"')
        self.end_headers()

    def _json(self, data, status=200):
        raw = (json.dumps(data, ensure_ascii=False) + "\n").encode("utf-8")
        self._headers(status, "application/json; charset=utf-8", len(raw))
        self.wfile.write(raw)

    def _error(self, status, message):
        self.close_connection = True
        self._json({"error": message}, status)

    def do_GET(self):
        if not self._host_allowed():
            return self._error(403, "仅允许从本机地址访问。")
        path = urlsplit(self.path).path
        if path in ("/", "/app.js", "/styles.css"):
            file = WEB / {"/": "index.html", "/app.js": "app.js", "/styles.css": "styles.css"}[path]
            raw = file.read_bytes()
            mime = {"/": "text/html", "/app.js": "text/javascript", "/styles.css": "text/css"}[path]
            self._headers(200, mime + "; charset=utf-8", len(raw))
            return self.wfile.write(raw)
        if path == "/api/bootstrap":
            return self._json({"token": self.server.store.token, "max_upload_bytes": self.server.max_upload_bytes,
                               "mode": "native", "target": "本机 WPS", "scope": "trusted_local_projects",
                               "jobs": self.server.store.list()})
        if path == "/api/jobs":
            return self._json({"jobs": self.server.store.list()})
        match = re.fullmatch(r"/api/jobs/([0-9a-f]{32})(?:/(logs|artifacts/([a-z_]+)))?", path)
        if match:
            job_id, action, artifact = match.groups()
            job = self.server.store.snapshot(job_id)
            if job is None:
                return self._error(404, "作业不存在。")
            if action is None:
                return self._json(job)
            if action == "logs":
                return self._json({"logs": self.server.store.logs(job_id)})
            item = self.server.store.artifacts(job_id).get(artifact)
            if not item:
                return self._error(404, "该产物尚未生成或不可下载。")
            mime = mimetypes.guess_type(item["filename"])[0] or "application/octet-stream"
            with item["path"].open("rb") as stream:
                self._headers(200, mime, os.fstat(stream.fileno()).st_size, item["filename"])
                while chunk := stream.read(1024 * 1024):
                    self.wfile.write(chunk)
            return
        return self._error(404, "页面不存在。")

    def do_POST(self):
        if not self._host_allowed():
            return self._error(403, "仅允许从本机地址访问。")
        origin = self.headers.get("Origin")
        if origin and origin != "http://" + self.headers.get("Host", ""):
            return self._error(403, "拒绝跨站上传。")
        if not secrets.compare_digest(self.headers.get("X-Project-Token", ""), self.server.store.token):
            return self._error(403, "页面会话已失效，请刷新后再上传。")
        url = urlsplit(self.path)
        if url.path != "/api/jobs":
            return self._error(404, "页面不存在。")
        if self.headers.get("X-Trusted-Project") != "1":
            return self._error(400, "请先确认该项目来自可信来源。")
        if self.headers.get("Transfer-Encoding"):
            return self._error(400, "上传需要明确文件大小。")
        try:
            length = int(self.headers.get("Content-Length", ""))
        except ValueError:
            return self._error(411, "上传需要 Content-Length。")
        if length <= 0 or length > self.server.max_upload_bytes:
            return self._error(413, "ZIP 大小超过限制或文件为空。")
        if self.headers.get("Content-Type", "").split(";", 1)[0] not in ("application/zip", "application/octet-stream"):
            return self._error(415, "请上传 ZIP 文件。")
        try:
            query = parse_qs(url.query, keep_blank_values=True, max_num_fields=4)
            if set(query) - {"main", "engine"} or any(len(v) != 1 for v in query.values()):
                raise ValueError("上传选项无效。")
            job = self.server.store.create(self.rfile, length,
                    unquote(self.headers.get("X-Filename", "project.zip")),
                    query.get("main", [None])[0] or None,
                    query.get("engine", [None])[0] or None)
        except OverflowError as exc:
            return self._error(429, str(exc))
        except (ValueError, OSError, TimeoutError) as exc:
            return self._error(400, str(exc))
        return self._json(job, 202)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1", choices=("127.0.0.1", "::1"))
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--jobs-dir", type=Path, default=ROOT / "output/local-product/jobs")
    parser.add_argument("--converter", type=Path, default=ROOT / "target/debug/tex2word")
    parser.add_argument("--pdftoppm", default=os.environ.get("PDFTOPPM"))
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--job-timeout", type=int, default=1800)
    parser.add_argument("--max-upload-mib", type=int, default=128)
    args = parser.parse_args()
    if not 0 <= args.port <= 65535 or min(args.timeout, args.job_timeout, args.max_upload_mib) <= 0:
        parser.error("端口、时限或上传限制无效。")
    store = JobStore(args.jobs_dir, converter=args.converter, pdftoppm=args.pdftoppm,
                     timeout=args.timeout, job_timeout=args.job_timeout)
    server = ProjectHTTPServer((args.host, args.port), store, args.max_upload_mib * 1024 * 1024)
    store.start()
    host = "[::1]" if args.host == "::1" else args.host
    print(f"LaTeX 项目转换工作台：http://{host}:{server.server_address[1]}", flush=True)
    print("仅运行可信本地项目；会操作本机 WPS。关闭时按 Ctrl+C。", flush=True)
    def terminate(_signal, _frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, terminate)
    try:
        server.serve_forever(poll_interval=0.2)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
        store.close()


if __name__ == "__main__":
    main()
