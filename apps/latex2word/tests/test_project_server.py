#!/usr/bin/env python3
"""HTTP/queue contract tests; these do not substitute for real WPS acceptance."""
import http.client
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import zipfile

from project_server import JobStore, ProjectHTTPServer, write_json


def project_zip():
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w") as archive:
        archive.writestr("paper/main.tex", r"\documentclass{article}\begin{document}Hello\end{document}")
        archive.writestr("paper/chapters/introduction.tex", "Hello")
    return stream.getvalue()


# Deliberately injected process fixture. It exercises the real persistent queue,
# subprocess invocation, HTTP status projection and download controls, not TeX.
FIXTURE = r'''
import json, sys, time
from pathlib import Path
folder=Path(sys.argv[1]); mode=sys.argv[2]
base=folder/'run/result'; base.mkdir(parents=True)
stages={key:{'status':'not_run'} for key in ('prepare','reference','convert','render','verify','metrics')}
stages['prepare']={'status':'passed'}
stages['reference']={'status':'running'}
(base/'progress.json').write_text(json.dumps({'schema_version':1,'current_stage':'reference','stages':stages}))
print('fixture process started',flush=True)
if mode=='exit': raise SystemExit(2)
time.sleep(0.45 if mode!='slow' else 30)
(base/'reference-build').mkdir()
ref=base/'reference-build/main.pdf'; ref.write_bytes(b'fixture reference')
(base/'converted.docx').write_bytes(b'fixture docx')
(base/'target-export.pdf').write_bytes(b'fixture candidate')
(base/'target-searchable.pdf').write_bytes(b'fixture searchable')
stages={key:{'status':'passed','seconds':0.01} for key in stages}
stages['reference']['result']={'pdf':{'path':str(ref)}}
if mode=='interrupted': stages['render']={'status':'interrupted','error':'interrupted by SIGTERM'}
result={'stages':stages,'acceptance':{'machine_passed':mode=='machine','passed':None if mode=='machine' else False},'manual_review':{'status':'unreviewed','repair_needed':None,'minutes':None},'metrics':{}}
(base/'result.json').write_text(json.dumps(result))
if mode=='interrupted': raise SystemExit(143)
raise SystemExit(1)
'''


class LocalProductHTTPTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.mode = "normal"
        self.store = JobStore(self.root / "jobs", command_factory=lambda job, folder:
                              [sys.executable, "-c", FIXTURE, str(folder), self.mode])
        self.server = ProjectHTTPServer(("127.0.0.1", 0), self.store, max_upload_bytes=4096)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.store.start()
        self.port = self.server.server_address[1]
        _, body, _ = self.request("GET", "/api/bootstrap")
        self.token = json.loads(body)["token"]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.store.close()
        self.thread.join(timeout=2)
        self.temp.cleanup()

    def request(self, method, path, data=None, headers=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        values = dict(headers or {})
        if data is not None:
            values.setdefault("Content-Type", "application/zip")
            values.setdefault("X-Project-Token", self.token)
            values.setdefault("X-Trusted-Project", "1")
            values.setdefault("X-Filename", "example.zip")
        conn.request(method, path, body=data, headers=values)
        response = conn.getresponse()
        result = response.status, response.read(), dict(response.getheaders())
        conn.close()
        return result

    def upload(self, query="", **kwargs):
        status, body, _ = self.request("POST", "/api/jobs" + query, project_zip(), **kwargs)
        self.assertEqual(status, 202, body)
        return json.loads(body)

    def wait(self, job_id, predicate=lambda job: job["status"] in ("completed", "failed", "interrupted")):
        end = time.monotonic() + 8
        while time.monotonic() < end:
            _, body, _ = self.request("GET", "/api/jobs/" + job_id)
            job = json.loads(body)
            if predicate(job):
                return job
            time.sleep(0.02)
        self.fail("job did not reach requested state")

    def test_upload_executes_queued_process_and_downloads_exact_artifacts(self):
        job = self.upload("?main=paper%2Fmain.tex&engine=pdflatex")
        self.assertEqual(job["main"], "paper/main.tex")
        active = self.wait(job["id"], lambda j: j.get("current_stage") == "reference")
        self.assertEqual(active["progress_basis"], "pipeline_events")
        self.assertEqual(active["stages"]["prepare"]["status"], "passed")
        done = self.wait(job["id"])
        self.assertEqual(done["status"], "completed")
        self.assertEqual(done["outcome"], "not_accepted")
        self.assertFalse(done["acceptance"]["machine_passed"])
        self.assertIsNone(done["manual_review"]["minutes"])
        keys = {a["key"] for a in done["artifacts"]}
        self.assertTrue({"docx", "reference_pdf", "target_pdf", "searchable_pdf", "result", "pipeline_log"} <= keys)
        status, raw, headers = self.request("GET", "/api/jobs/" + job["id"] + "/artifacts/docx")
        self.assertEqual((status, raw), (200, b"fixture docx"))
        self.assertIn("attachment", headers["Content-Disposition"])
        for key, expected in (("target_pdf", b"fixture candidate"), ("searchable_pdf", b"fixture searchable")):
            status, raw, _ = self.request("GET", f"/api/jobs/{job['id']}/artifacts/{key}")
            self.assertEqual((status, raw), (200, expected))
        status, raw, _ = self.request("GET", "/api/jobs/" + job["id"] + "/logs")
        self.assertEqual(status, 200)
        self.assertIn("fixture process started", raw.decode())

    def test_upload_rejects_removed_ai_layout_option(self):
        status, _, _ = self.request("POST", "/api/jobs?ai_layout=1", project_zip())
        self.assertEqual(status, 400)
        self.assertEqual(self.store.list(), [])

    def test_machine_pass_is_still_pending_human_review(self):
        self.mode = "machine"
        done = self.wait(self.upload()["id"])
        self.assertEqual(done["outcome"], "needs_review")
        self.assertTrue(done["acceptance"]["machine_passed"])
        self.assertIsNone(done["acceptance"]["passed"])
        self.assertEqual(done["manual_review"]["status"], "unreviewed")

    def test_second_job_waits_and_runs_after_first(self):
        first, second = self.upload(), self.upload()
        self.wait(first["id"], lambda j: j["status"] == "running")
        queued = self.store.snapshot(second["id"])
        self.assertEqual(queued["status"], "queued")
        a, b = self.wait(first["id"]), self.wait(second["id"])
        self.assertLessEqual(a["finished_at"], b["started_at"])

    def test_failed_process_does_not_become_success(self):
        self.mode = "exit"
        done = self.wait(self.upload()["id"])
        self.assertEqual(done["status"], "failed")
        self.assertEqual(done["outcome"], "pipeline_error")
        self.assertIsNone(done["acceptance"]["machine_passed"])
        self.assertTrue(done["error"])

    def test_closing_workbench_stops_running_process_and_marks_interrupted(self):
        self.mode = "slow"
        job = self.upload()
        self.wait(job["id"], lambda j: j.get("current_stage") == "reference")
        process = self.store.process
        self.store.close()
        self.assertIsNotNone(process.poll())
        interrupted = self.store.snapshot(job["id"])
        self.assertEqual(interrupted["status"], "interrupted")
        self.assertEqual(interrupted["outcome"], "pipeline_error")

    def test_pipeline_signal_result_is_preserved_as_interrupted(self):
        self.mode = "interrupted"
        done = self.wait(self.upload()["id"])
        self.assertEqual(done["status"], "interrupted")
        self.assertEqual(done["stages"]["render"]["status"], "interrupted")
        self.assertEqual(done["outcome"], "pipeline_error")

    def test_request_and_download_boundaries(self):
        cases = [
            ({"X-Project-Token": "wrong"}, 403),
            ({"Origin": "http://example.com"}, 403),
            ({"Host": "evil.example"}, 403),
            ({"X-Trusted-Project": "0"}, 400),
            ({"Content-Type": "text/plain"}, 415),
        ]
        for headers, expected in cases:
            with self.subTest(headers=headers):
                self.assertEqual(self.request("POST", "/api/jobs", project_zip(), headers)[0], expected)
        self.assertEqual(self.request("POST", "/api/jobs", b"X" * 4097)[0], 413)
        self.assertEqual(self.request("POST", "/api/jobs", b"not a zip")[0], 400)
        self.assertEqual(self.request("POST", "/api/jobs?main=..%2Fmain.tex", project_zip())[0], 400)
        self.assertEqual(self.request("POST", "/api/jobs?engine=evil", project_zip())[0], 400)
        self.assertEqual(self.request("POST", "/api/jobs?mode=pdf-layout", project_zip())[0], 400)
        self.assertEqual(self.request("GET", "/../../etc/passwd")[0], 404)
        self.assertEqual(self.request("GET", "/api/jobs/" + "a" * 32)[0], 404)

    def test_download_rejects_symlink_even_when_named_as_artifact(self):
        job = self.wait(self.upload()["id"])
        docx = self.root / "jobs" / job["id"] / "run/result/converted.docx"
        secret = self.root / "not-a-job-output"
        secret.write_bytes(b"not allowed")
        docx.unlink()
        docx.symlink_to(secret)
        self.assertEqual(self.request("GET", "/api/jobs/" + job["id"] + "/artifacts/docx")[0], 404)

    def test_page_is_self_contained_and_has_security_headers(self):
        for path, expected in (("/", b"project-file"), ("/app.js", b"X-Project-Token"), ("/styles.css", b"@media")):
            status, raw, headers = self.request("GET", path)
            self.assertEqual(status, 200)
            self.assertIn(expected, raw)
            self.assertIn("frame-ancestors 'none'", headers["Content-Security-Policy"])


class RecoveryTests(unittest.TestCase):
    @unittest.skipIf(os.name == 'nt', 'POSIX process-group shutdown regression')
    def test_concurrent_termination_has_one_signal_owner(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ready, signals = root / 'ready', root / 'signals'
            code = ('import pathlib, signal, time\n'
                    f'ready = pathlib.Path({str(ready)!r})\n'
                    f'signals = pathlib.Path({str(signals)!r})\n'
                    'def stop(signum, frame):\n'
                    '    with signals.open("a") as output: output.write("TERM\\n")\n'
                    '    time.sleep(0.2)\n'
                    '    raise SystemExit(0)\n'
                    'signal.signal(signal.SIGTERM, stop)\n'
                    'ready.write_text("ready")\n'
                    'time.sleep(30)\n')
            proc = subprocess.Popen([sys.executable, '-c', code], start_new_session=True)
            store = JobStore(root / 'jobs')
            try:
                deadline = time.monotonic() + 3
                while not ready.exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                self.assertTrue(ready.exists(), 'shutdown fixture did not become ready')
                barrier = threading.Barrier(3)
                def terminate():
                    barrier.wait(timeout=3)
                    store._terminate(proc)
                threads = [threading.Thread(target=terminate) for _ in range(2)]
                for thread in threads:
                    thread.start()
                barrier.wait(timeout=3)
                for thread in threads:
                    thread.join(timeout=4)
                    self.assertFalse(thread.is_alive(), 'termination owner did not return')
                self.assertEqual(proc.poll(), 0)
                self.assertEqual(signals.read_text().splitlines(), ['TERM'])
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=3)
                store.close()

    def test_restart_marks_running_interrupted_and_preserves_queued(self):
        with tempfile.TemporaryDirectory() as directory:
            first = JobStore(directory)
            a = first.create(io.BytesIO(project_zip()), len(project_zip()), "a.zip", None, None)
            b = first.create(io.BytesIO(project_zip()), len(project_zip()), "b.zip", None, None)
            first.jobs[a["id"]]["status"] = "running"
            write_json(Path(directory) / a["id"] / "job.json", first.jobs[a["id"]])
            first.close()
            recovered = JobStore(directory)
            try:
                self.assertEqual(recovered.snapshot(a["id"])["status"], "interrupted")
                self.assertEqual(recovered.snapshot(a["id"])["outcome"], "pipeline_error")
                self.assertEqual(recovered.snapshot(b["id"])["status"], "queued")
                self.assertEqual(recovered.pending.qsize(), 1)
            finally:
                recovered.close()

    def test_non_loopback_server_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            store = JobStore(directory)
            try:
                with self.assertRaises(ValueError):
                    ProjectHTTPServer(("0.0.0.0", 0), store)
            finally:
                store.close()

    def test_second_workbench_cannot_share_locked_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            first = JobStore(directory)
            try:
                with self.assertRaises(ValueError):
                    JobStore(directory)
            finally:
                first.close()

    def test_queue_limit_and_main_path_validation(self):
        with tempfile.TemporaryDirectory() as directory:
            store = JobStore(directory, max_queued=1)
            try:
                store.create(io.BytesIO(project_zip()), len(project_zip()), "a.zip", None, None)
                with self.assertRaises(OverflowError):
                    store.create(io.BytesIO(project_zip()), len(project_zip()), "b.zip", None, None)
                with self.assertRaises(ValueError):
                    store.create(io.BytesIO(project_zip()), len(project_zip()), "b.zip", "C:/x.tex", None)
            finally:
                store.close()


if __name__ == "__main__":
    unittest.main()
