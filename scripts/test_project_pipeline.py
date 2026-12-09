"""Failure/accounting controls for the complete-project evaluation boundary."""
from argparse import Namespace
import copy
import json
import os
from pathlib import Path
import signal
import stat
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
import warnings
import zipfile
import xml.etree.ElementTree as ET

from pypdf import PdfReader, PdfWriter

import project_pipeline as pipeline


class ProjectPipelineTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.project = self.root / "source"
        self.project.mkdir()
        (self.project / "main.tex").write_text(r"\documentclass{article}\begin{document}A\end{document}")
        self.converter = self.root / "converter"
        self.converter.write_bytes(b"frozen converter")
        self.args = Namespace(mode="native", main=None, engine=None, timeout=3,
                              converter=self.converter, renderer_command=None,
                              renderer_label=None, pdftoppm=None, layout_profile="portable",
                              manual_review=None)

    def archive(self, entries):
        path = self.root / "input.zip"
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with zipfile.ZipFile(path, "w") as archive:
                for name, content in entries:
                    archive.writestr(name, content)
        return path

    def pdf(self, path):
        writer = PdfWriter()
        writer.add_blank_page(612, 792)
        writer.write(path)

    def identities(self):
        return {"input_tree_sha256": "a", "docx_sha256": "b",
                "reference_pdf_sha256": "c", "exported_pdf_sha256": "d"}

    def review(self, **changes):
        return {"status": "reviewed", "repair_needed": False, "reviewer": "test-reviewer",
                "minutes": None, "inputs": self.identities(), **changes}

    def manifest(self):
        return {"schema_version": 1, "corpus_id": "test", "frozen_at": "2020-01-01T00:00:00Z",
                "cases": [{"id": "one", "project_path": "source", "main": "main.tex",
                           "frozen_input": pipeline.snapshot(self.project),
                           "exposure": {"frozen_before_first_conversion": True, "debug_modified": False}}]}

    def test_directory_and_zip_preserve_the_same_complete_tree(self):
        (self.project / "part").mkdir()
        (self.project / "part/a.tex").write_text("included text")
        expected = pipeline.snapshot(self.project)
        archive = self.archive([(p.relative_to(self.project).as_posix(), p.read_bytes())
                                for p in self.project.rglob("*") if p.is_file()])
        main, actual = pipeline.prepare(archive, self.root / "staged")
        self.assertEqual(actual, expected)
        self.assertEqual(main.name, "main.tex")

    def test_zip_unsafe_paths_rejected_before_any_file_is_written(self):
        for unsafe in ("../escape", "/absolute", "C:/drive", "a\\b", "."):
            with self.subTest(unsafe=unsafe):
                archive = self.archive([("good.txt", "good"), (unsafe, "bad")])
                destination = self.root / "staged"
                with self.assertRaises(ValueError):
                    pipeline.extract_zip(archive, destination)
                self.assertFalse(destination.exists())

    def test_zip_duplicate_symlink_and_file_directory_conflict_rejected(self):
        link = zipfile.ZipInfo("link")
        link.create_system = 3
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        for entries in ([('a', '1'), ('a', '2')], [(link, '../outside')],
                        [('a', 'file'), ('a/b', 'nested')]):
            archive = self.archive(entries)
            with self.assertRaises(ValueError):
                pipeline.extract_zip(archive, self.root / "staged")
            self.assertFalse((self.root / "staged").exists())

    def test_multi_main_does_not_guess_and_explicit_main_stays_inside(self):
        (self.project / "other.tex").write_text(r"\documentclass{book}")
        with self.assertRaisesRegex(ValueError, "specify --main"):
            pipeline.detect_main(self.project)
        self.assertEqual(pipeline.detect_main(self.project, "other.tex").name, "other.tex")
        (self.root / "outside.tex").write_text("outside")
        with self.assertRaises(ValueError):
            pipeline.detect_main(self.project, "../outside.tex")

    def test_main_discovery_accepts_legacy_includes_and_unicode_bom(self):
        main = self.project / "main.tex"
        for encoding, declaration, phrase in (("cp1252", "ansinew", "Price € — test"),
                                               ("latin-1", "latin1", "Café")):
            text = (r"\documentclass{article}\usepackage[" + declaration +
                    r"]{inputenc}\begin{document}" + phrase + r"\end{document}")
            main.write_bytes(text.encode(encoding))
            (self.project / "chapter.tex").write_bytes(phrase.encode(encoding))
            self.assertEqual(pipeline.detect_main(self.project), main.resolve())
            self.assertEqual(pipeline.choose_engine(main), "pdflatex")
        text = r"\documentclass{article}\begin{document}中文\end{document}"
        main.write_bytes(text.encode("utf-16"))
        self.assertEqual(pipeline.read_tex(main), text)
        self.assertEqual(pipeline.detect_main(self.project), main.resolve())

    def test_changed_frozen_input_is_rejected(self):
        frozen = pipeline.snapshot(self.project)
        (self.project / "main.tex").write_text("changed")
        with self.assertRaisesRegex(ValueError, "frozen input identity"):
            pipeline.prepare(self.project, self.root / "staged", frozen=frozen)

    def test_symlinks_and_output_inside_source_are_rejected(self):
        (self.project / "link").symlink_to(self.converter)
        with self.assertRaisesRegex(ValueError, "symlink"):
            pipeline.snapshot(self.project)
        with self.assertRaisesRegex(ValueError, "outside input"):
            pipeline.prepare(self.project, self.project / "out")

    def test_manifest_requires_freeze_before_run_and_unique_trees(self):
        manifest = self.manifest()
        self.assertEqual(pipeline.validate_manifest(manifest), ["one"])
        for mutate in (lambda m: m['cases'][0].pop('frozen_input'),
                       lambda m: m.update(frozen_at='2099-01-01T00:00:00Z'),
                       lambda m: m.update(frozen_at='2020-01-01T00:00:00'),
                       lambda m: m['cases'][0]['exposure'].update(frozen_before_first_conversion=False)):
            invalid = copy.deepcopy(manifest)
            mutate(invalid)
            with self.assertRaises((ValueError, KeyError)):
                pipeline.validate_manifest(invalid)
        duplicate = copy.deepcopy(manifest['cases'][0])
        duplicate['id'] = 'renamed'
        manifest['cases'].append(duplicate)
        with self.assertRaisesRegex(ValueError, "duplicate frozen"):
            pipeline.validate_manifest(manifest)

    def test_pipeline_exception_persists_failure_and_skipped_stages(self):
        out = self.root / "run"
        with patch.object(pipeline, '_run_project', side_effect=RuntimeError('injected interruption')):
            result = pipeline.run_project(self.project, out, self.args)
        self.assertIn('injected interruption', result['pipeline_error'])
        self.assertEqual(json.loads((out / 'result.json').read_text()), result)
        self.assertFalse(result['acceptance']['machine_passed'])
        self.assertTrue(all(s['status'] == 'skipped' for s in result['stages'].values()))

    def test_stage_progress_reports_running_then_failure_without_faking_success(self):
        result = {"id": "progress-test", "stages": {name: {"status": "not_run"} for name in pipeline.STAGES}}
        progress = self.root / "progress.json"
        def fail():
            active = json.loads(progress.read_text())
            self.assertEqual(active["current_stage"], "reference")
            self.assertEqual(active["stages"]["reference"]["status"], "running")
            raise ValueError("missing project dependency")
        value = pipeline.stage(result, "reference", fail, progress_path=progress)
        self.assertIsNone(value)
        recorded = json.loads(progress.read_text())
        self.assertEqual(recorded["stages"]["reference"]["status"], "failed")
        self.assertIn("missing project dependency", recorded["stages"]["reference"]["error"])
        self.assertNotIn("result", recorded["stages"]["reference"])

    def test_final_progress_records_interrupted_pipeline_stages_as_skipped(self):
        out = self.root / "interrupted-progress"
        with patch.object(pipeline, "_run_project", side_effect=RuntimeError("interrupted")):
            pipeline.run_project(self.project, out, self.args)
        value = json.loads((out / "progress.json").read_text())
        self.assertEqual(value["status"], "completed")
        self.assertIsNone(value["current_stage"])
        self.assertTrue(all(s["status"] == "skipped" for s in value["stages"].values()))

    def test_signal_interruption_persists_current_stage_and_skips_following_work(self):
        out = self.root / "signal-interrupted"
        def interrupted(*args):
            pipeline.stage(args[-1], "reference",
                           lambda: (_ for _ in ()).throw(pipeline.PipelineInterrupted(signal.SIGTERM)),
                           progress_path=out / "progress.json")
        with patch.object(pipeline, "_run_project", side_effect=interrupted):
            with self.assertRaises(pipeline.PipelineInterrupted):
                pipeline.run_project(self.project, out, self.args)
        result = json.loads((out / "result.json").read_text())
        self.assertTrue(result["interrupted"])
        self.assertEqual(result["stages"]["reference"]["status"], "interrupted")
        self.assertEqual(result["stages"]["convert"]["status"], "skipped")
        self.assertFalse(result["acceptance"]["machine_passed"])
        self.assertEqual(json.loads((out / "progress.json").read_text())["status"], "completed")

    @unittest.skipIf(os.name == "nt", "POSIX process group regression")
    def test_sigterm_runner_reaps_its_isolated_active_command(self):
        pidfile = self.root / "child.pid"
        child = self.root / "child.py"
        child.write_text("import os, pathlib, time\n"
                         f"pathlib.Path({str(pidfile)!r}).write_text(str(os.getpid()))\n"
                         "time.sleep(60)\n")
        code = ("import sys\n"
                f"sys.path.insert(0, {str(Path(pipeline.__file__).parent)!r})\n"
                "import project_pipeline as p\n"
                "try:\n"
                "    with p.interruption_signals():\n"
                f"        p.run_process([sys.executable, {str(child)!r}], {str(self.root)!r}, {str(self.root / 'child.log')!r}, 60)\n"
                "except p.PipelineInterrupted as error:\n"
                "    raise SystemExit(128 + error.signum)\n")
        proc = subprocess.Popen([sys.executable, "-c", code])
        self.addCleanup(lambda: proc.poll() is None and proc.kill())
        deadline = time.monotonic() + 5
        while not pidfile.exists() and proc.poll() is None and time.monotonic() < deadline:
            time.sleep(0.02)
        self.assertTrue(pidfile.exists(), "active child did not start")
        child_pid = int(pidfile.read_text())
        proc.send_signal(signal.SIGTERM)
        self.assertEqual(proc.wait(timeout=5), 128 + signal.SIGTERM)
        with self.assertRaises(ProcessLookupError):
            os.kill(child_pid, 0)

    def test_missing_or_mismatched_receipt_never_verifies_target(self):
        docx, exported, receipt = (self.root / n for n in ('out.docx', 'out.pdf', 'receipt.json'))
        docx.write_bytes(b'docx')
        self.pdf(exported)
        self.assertFalse(pipeline.validate_receipt(receipt, docx, exported, True)['verified'])
        good = {'schema_version': 1, 'status': 'passed', 'method': 'native-ui-export',
                'application': {'bundle_id': 'com.kingsoft.wpsoffice.mac', 'version': '12'},
                'input': {'sha256': pipeline.sha(docx)},
                'output': {'sha256': pipeline.sha(exported), 'pages': 1}}
        receipt.write_text(json.dumps(good))
        self.assertTrue(pipeline.validate_receipt(receipt, docx, exported, True)['verified'])
        for key in ('input', 'output'):
            bad = copy.deepcopy(good)
            bad[key]['sha256'] = 'different'
            receipt.write_text(json.dumps(bad))
            with self.assertRaises(ValueError):
                pipeline.validate_receipt(receipt, docx, exported, True)
        good['application']['bundle_id'] = 'other.app'
        receipt.write_text(json.dumps(good))
        with self.assertRaises(ValueError):
            pipeline.validate_receipt(receipt, docx, exported, True)

    def test_review_rejects_wrong_identities_types_and_nonfinite_time(self):
        self.assertIsNone(pipeline.validate_review(None, self.identities())['repair_needed'])
        self.assertEqual(pipeline.validate_review(self.review(), self.identities())['status'], 'reviewed')
        for changes in ({'reviewer': 42}, {'reviewer': ' '}, {'repair_needed': 0},
                        {'inputs': {}}, {'minutes': float('nan')}, {'minutes': float('inf')},
                        {'minutes': True}, {'minutes': -1}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                pipeline.validate_review(self.review(**changes), self.identities())

    def test_review_import_does_not_render_or_override_machine_failure(self):
        run, base = self.root / 'existing', self.root / 'existing/result'
        base.mkdir(parents=True)
        pipeline.prepare(self.project, base / 'project')
        identities = {'input_tree_sha256': pipeline.snapshot(base / 'project')['tree_sha256'],
                      'docx_sha256': None, 'reference_pdf_sha256': None, 'exported_pdf_sha256': None}
        result = {'id': 'project', 'stages': {'reference': {'status': 'failed'}},
                  'acceptance': {'machine_passed': False, 'passed': False},
                  'review_template': {'inputs': identities}}
        pipeline.write_json(base / 'result.json', result)
        reviews = self.root / 'reviews.json'
        pipeline.write_json(reviews, {'cases': {'project': self.review(inputs=identities)}})
        with patch.object(pipeline, 'run_process', side_effect=AssertionError('must not render')):
            results = pipeline.adjudicate(run, reviews)
        self.assertEqual(results[0]['manual_review']['status'], 'reviewed')
        self.assertFalse(results[0]['acceptance']['passed'])
        (base / 'project/main.tex').write_text('mutated after run')
        results = pipeline.adjudicate(run, reviews)
        self.assertEqual(results[0]['manual_review']['status'], 'unreviewed')
        self.assertIn('changed since evaluation', results[0]['manual_review_error'])

    def test_batch_records_exception_and_global_ledger_survives_id_change(self):
        (self.root / 'corpus').mkdir()
        manifest = self.manifest()
        manifest_path = self.root / 'manifest.json'
        pipeline.write_json(manifest_path, manifest)
        fake_provenance = {'converter': pipeline.file_info(self.converter)}
        with patch.object(pipeline, 'ROOT', self.root), patch.object(pipeline, 'provenance', return_value=fake_provenance), patch.object(pipeline, 'run_project', side_effect=RuntimeError('bad conversion report')):
            first = pipeline.batch(manifest_path, self.root / 'batch-one', self.args)
            self.assertTrue(first[0]['exposure']['blind_eligible_at_run_start'])
            self.assertTrue((self.root / 'batch-one/one/result.json').is_file())
            manifest['cases'][0]['id'] = 'renamed'
            pipeline.write_json(manifest_path, manifest)
            second = pipeline.batch(manifest_path, self.root / 'batch-two', self.args)
            self.assertFalse(second[0]['exposure']['blind_eligible_at_run_start'])
            self.assertEqual(second[0]['exposure']['previous_events'], 1)
        self.assertTrue(json.loads((self.root / 'batch-one/batch-report.json').read_text())['complete'])

    def test_lock_conflict_is_explicit_and_owner_lock_is_preserved(self):
        lock = self.root / '.evaluation.lock'
        with pipeline.corpus_lock(lock):
            with self.assertRaisesRegex(ValueError, 'already locked'):
                with pipeline.corpus_lock(lock):
                    self.fail('second runner entered')
            self.assertTrue(lock.exists())
        self.assertFalse(lock.exists())

    def test_renderer_argv_requires_input_and_output_without_shell(self):
        self.args.renderer_command = json.dumps(['app', '{input}'])
        with self.assertRaises(ValueError):
            pipeline.renderer_command(self.args)
        self.args.renderer_command = json.dumps(['app', '{input}', '{output}', '{report}'])
        self.assertEqual(pipeline.renderer_command(self.args)['argv_template'][0], 'app')

    def simulated_run(self, *, report_broken=False, receipt=True, reference_failed=False,
                      generated_bbl=None, confirm_bbl=True, evaluated_layout=False,
                      confirm_layout=True, tamper_layout=False):
        """Exercise actual stage orchestration with controlled tool-boundary outputs."""
        commands = []

        def reference(project, main, build, engine, timeout):
            if reference_failed:
                raise RuntimeError('reference compilation failed')
            build.mkdir()
            path = build / 'main.pdf'
            self.pdf(path)
            if generated_bbl is not None:
                (build / 'main.bbl').write_text(generated_bbl)
            result = {'pdf': pipeline.pdf_info(path)}
            if evaluated_layout:
                metadata = build / 'resolved-layout.json'
                pipeline.write_json(metadata, {'schema_version': 1, 'source': {
                    'main_relative': main.relative_to(project).as_posix(), 'main_sha256': pipeline.sha(main),
                    'project_files': pipeline.resolved_layout.project_files(project),
                    'inputs': [{'path': main.relative_to(project).as_posix(), 'sha256': pipeline.sha(main)}]}})
                result['resolved_layout'] = {'status': 'collected', 'metadata': pipeline.file_info(metadata)}
                if tamper_layout:
                    metadata.write_text('{"schema_version": 999}')
            return result

        def process(argv, cwd, log, timeout, env=None, allowed=(0,)):
            argv = list(map(str, argv))
            commands.append(argv)
            out = Path(log).parent
            if argv[0] == str(self.converter):
                self.assertEqual(env['SOURCE_DATE_EPOCH'], '315532800')
                self.assertEqual(env['FORCE_SOURCE_DATE'], '1')
                self.assertEqual(env['TZ'], 'UTC')
                with zipfile.ZipFile(out / 'converted.docx', 'w') as archive:
                    archive.writestr('word/document.xml', '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:sectPr/></w:body></w:document>')
                entries = ([{'severity': 'info', 'construct': r'\bibliography',
                             'message': 'used the .bbl (formatted .bst output)'}]
                           if generated_bbl and confirm_bbl else [])
                if evaluated_layout and confirm_layout:
                    entries.append({'severity': 'info', 'construct': 'resolved-layout',
                                    'message': 'used validated TeX layout from test-boundary fixture'})
                content = '{broken' if report_broken else json.dumps({'coverage': {'math_total': 0, 'math_omml': 0, 'math_image': 0, 'math_raw': 0}, 'entries': entries})
                (out / 'conversion-report.json').write_text(content)
            elif argv[1].endswith('export_wps_pdf.py'):
                self.pdf(out / 'target-export.pdf')
                if receipt:
                    pipeline.write_json(out / 'renderer-report.json', {
                        'schema_version': 1, 'status': 'passed', 'method': 'native-ui-export',
                        'application': {'bundle_id': 'com.kingsoft.wpsoffice.mac', 'version': '12'},
                        'input': {'sha256': pipeline.sha(out / 'converted.docx')},
                        'output': {'sha256': pipeline.sha(out / 'target-export.pdf'), 'pages': 1}})
            elif argv[1].endswith('verify_pdf_replica.py'):
                self.assertIn('--native-semantic-text', argv)
                pipeline.write_json(out / 'acceptance-report.json', {'passed': True, 'checks': {}, 'mean_ink_f1': 1.0})
            else:
                raise AssertionError(argv)
            return {'exit_code': 0}

        with patch.object(pipeline, 'compile_reference', side_effect=reference), patch.object(pipeline, 'run_process', side_effect=process):
            result = pipeline.run_project(self.project, self.root / 'simulated', self.args)
        self.assertTrue((self.root / 'simulated/result.json').is_file())
        return result, commands

    def test_complete_machine_run_still_requires_manual_review(self):
        result, _ = self.simulated_run()
        self.assertTrue(result['acceptance']['machine_passed'])
        self.assertIsNone(result['acceptance']['passed'])
        self.assertEqual(result['manual_review']['status'], 'unreviewed')

    def test_explicit_font_overrides_are_forwarded_and_recorded_without_shell_splitting(self):
        self.args.main_font = "Times New Roman"
        self.args.cjk_main_font = "Hiragino Mincho ProN"
        self.args.mono_font = "Menlo"
        result, commands = self.simulated_run()
        command = next(argv for argv in commands if argv[0] == str(self.converter))
        self.assertIn('--main-font', command)
        self.assertEqual(command[command.index('--main-font') + 1], 'Times New Roman')
        self.assertEqual(command[command.index('--cjk-main-font') + 1], 'Hiragino Mincho ProN')
        self.assertEqual(command[command.index('--mono-font') + 1], 'Menlo')
        self.assertEqual(result['conversion_input']['font_overrides'], {
            'main_font': 'Times New Roman', 'cjk_main_font': 'Hiragino Mincho ProN',
            'mono_font': 'Menlo'})

    def test_evaluated_layout_is_passed_and_converter_must_confirm_consumption(self):
        result, commands = self.simulated_run(evaluated_layout=True)
        self.assertTrue(result['conversion_input']['resolved_layout']['converter_confirmed'])
        command = next(argv for argv in commands if argv[0] == str(self.converter))
        self.assertIn('--resolved-layout', command)

    def test_evaluated_layout_missing_confirmation_fails_conversion(self):
        result, _ = self.simulated_run(evaluated_layout=True, confirm_layout=False)
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('did not confirm', result['stages']['convert']['error'])
        self.assertFalse(result['conversion_input']['resolved_layout']['converter_confirmed'])

    def test_tampered_evaluated_layout_is_rejected_before_converter(self):
        result, commands = self.simulated_run(evaluated_layout=True, tamper_layout=True)
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('metadata changed', result['stages']['convert']['error'])
        self.assertEqual(commands, [])

    def test_missing_evaluated_layout_records_static_fallback_without_claimed_consumption(self):
        result, _ = self.simulated_run()
        record = result['conversion_input']['resolved_layout']
        self.assertEqual(record['status'], 'static-fallback')
        self.assertFalse(record['converter_confirmed'])

    def test_malformed_converter_report_is_not_lost_or_accepted(self):
        result, _ = self.simulated_run(report_broken=True)
        self.assertEqual(result['stages']['metrics']['status'], 'failed')
        self.assertIn('JSONDecodeError', result['stages']['metrics']['error'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_pdf_without_target_receipt_cannot_pass_even_with_perfect_diff(self):
        result, _ = self.simulated_run(receipt=False)
        self.assertTrue(result['stages']['verify']['result']['passed'])
        self.assertFalse(result['stages']['render']['result']['target_evidence']['verified'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_reference_failure_still_collects_conversion_metrics(self):
        result, _ = self.simulated_run(reference_failed=True)
        self.assertEqual(result['stages']['reference']['status'], 'failed')
        self.assertEqual(result['stages']['convert']['status'], 'passed')
        self.assertEqual(result['stages']['render']['status'], 'passed')
        self.assertEqual(result['stages']['verify']['status'], 'skipped')
        self.assertEqual(result['stages']['metrics']['status'], 'passed')
        self.assertIsNone(result['metrics']['reference_text_diagnostic'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_reference_bbl_is_derived_without_modifying_source_or_other_directories(self):
        paper = self.project / 'paper'
        paper.mkdir()
        main = paper / 'paper.tex'
        (self.project / 'main.tex').rename(main)
        for name in ('paper.bbl', 'stale.bbl', '.hidden.bbl'):
            (paper / name).write_text('stale ' + name)
        (self.project / 'other.bbl').write_text('not beside main')
        before = pipeline.snapshot(self.project)
        build = self.root / 'reference-build'
        build.mkdir()
        (build / 'paper.bbl').write_text(
            r'\begin{thebibliography}{1}\bibitem{current}Current printed entry.\end{thebibliography}')
        derived, record = self.root / 'conversion-project', {}
        selected = pipeline.prepare_native_input(self.project, main, build, derived,
                                                  {'pdf': {}}, before, record)
        self.assertEqual(selected, derived / 'paper/paper.tex')
        self.assertEqual(pipeline.snapshot(self.project), before)
        self.assertEqual((paper / 'paper.bbl').read_text(), 'stale paper.bbl')
        self.assertEqual((derived / 'other.bbl').read_text(), 'not beside main')
        self.assertEqual((derived / 'paper/.hidden.bbl').read_text(), 'stale .hidden.bbl')
        self.assertFalse((derived / 'paper/stale.bbl').exists())
        self.assertEqual(pipeline.sha(selected.with_suffix('.bbl')), pipeline.sha(build / 'paper.bbl'))
        self.assertEqual(record['tree'], pipeline.snapshot(derived))
        self.assertEqual(record['source_tree_sha256'], before['tree_sha256'])
        excluded = record['bibliography']['excluded_bbls']
        self.assertEqual([item['relative_path'] for item in excluded], ['paper/paper.bbl', 'paper/stale.bbl'])
        self.assertTrue(all(len(item['sha256']) == 64 and item['reason'] for item in excluded))

    def test_reference_failure_and_provided_pdf_never_inject_partial_bbl(self):
        main = self.project / 'main.tex'
        before = pipeline.snapshot(self.project)
        build = self.root / 'reference-build'
        build.mkdir()
        (build / 'main.bbl').write_text(
            r'\begin{thebibliography}{1}\bibitem{partial}Partial.\end{thebibliography}')
        for reference, reason in ((None, 'reference failed'),
                                  ({'provided_reference': True}, 'provided reference PDF')):
            with self.subTest(reference=reference):
                derived, record = self.root / 'conversion-project', {}
                selected = pipeline.prepare_native_input(self.project, main, build, derived,
                                                          reference, before, record)
                self.assertEqual(selected, main)
                self.assertFalse(derived.exists())
                self.assertIn(reason, record['bibliography']['reason'])
                self.assertEqual(record['bibliography']['status'], 'not_available')
                self.assertEqual(pipeline.snapshot(self.project), before)

    def test_independent_reference_bibliographies_use_recorded_aux_outputs_only(self):
        main = self.project / 'main.tex'
        build = self.root / 'reference-build'
        build.mkdir()
        entries = []
        for stem, title in [('main', 'Main'), ('main-appendix-a', 'Appendix')]:
            bbl = build / (stem + '.bbl')
            bbl.write_text(r'\begin{thebibliography}{1}\bibitem{same}' + title +
                           r'.\end{thebibliography}')
            entries.append({'kind': 'bibtex', 'aux_relative_path': stem + '.aux',
                            'relative_path': stem + '.bbl', 'source': pipeline.file_info(bbl)})
        probe = build / 'layout-probe'
        probe.mkdir()
        (probe / 'main-appendix-a.bbl').write_text('unrelated later probe copy')
        before = pipeline.snapshot(self.project)
        record, derived = {}, self.root / 'conversion-project'
        pipeline.prepare_native_input(self.project, main, build, derived,
                                      {'pdf': {}, 'bibliography_outputs': entries}, before, record)
        self.assertEqual((derived / 'main-appendix-a.bbl').read_text(),
                         (build / 'main-appendix-a.bbl').read_text())
        self.assertFalse((derived / 'layout-probe').exists())
        self.assertEqual(len(record['bibliography']['sources']), 2)
        self.assertEqual(record['bibliography']['sources'][1]['aux_relative_path'],
                         'main-appendix-a.aux')
        self.assertEqual(pipeline.snapshot(self.project), before)

    def test_multiple_existing_bbls_are_an_explicit_persisted_failure(self):
        for name in ('main.bbl', 'other.bbl'):
            (self.project / name).write_text('stale ' + name)
        result, commands = self.simulated_run()
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('multiple visible .bbl', result['stages']['convert']['error'])
        self.assertEqual(commands, [])
        bibliography = result['conversion_input']['bibliography']
        self.assertEqual(bibliography['status'], 'ambiguous-existing-bbls')
        self.assertEqual(len(bibliography['existing_bbls']), 2)
        self.assertTrue(all(item['sha256'] for item in bibliography['existing_bbls']))
        persisted = json.loads((self.root / 'simulated/result.json').read_text())
        self.assertEqual(persisted['conversion_input'], result['conversion_input'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_unsupported_reference_biblatex_bbl_cannot_claim_conversion_success(self):
        result, commands = self.simulated_run(generated_bbl=
            r'\datalist[entry]{none/global//global/global}\entry{one}{article}{}\endentry\enddatalist')
        self.assertEqual(result['stages']['reference']['status'], 'passed')
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('unsupported biblatex structured .bbl', result['stages']['convert']['error'])
        self.assertEqual(commands, [])
        self.assertTrue(result['conversion_input']['bibliography']['source']['sha256'])
        self.assertFalse((self.root / 'simulated/conversion-project').exists())
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_injected_bbl_requires_converter_confirmation(self):
        result, _ = self.simulated_run(generated_bbl=
            r'\begin{thebibliography}{1}\bibitem{one}Complete.\end{thebibliography}',
            confirm_bbl=False)
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('did not confirm use', result['stages']['convert']['error'])
        self.assertFalse(result['conversion_input']['bibliography']['converter_confirmed'])
        self.assertTrue(result['conversion_input']['source_unchanged_after_conversion'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_empty_or_commented_bbl_is_not_mistaken_for_supported_entries(self):
        for content in (r'\begin{thebibliography}{0}\end{thebibliography}',
                        '% \\begin{thebibliography}{1}\\bibitem{one}fake\n'):
            with self.subTest(content=content):
                path = self.root / 'unsupported.bbl'
                path.write_text(content)
                with self.assertRaisesRegex(ValueError, 'unsupported or empty .bbl'):
                    pipeline.inspect_bbl(path)

    def test_changed_converter_is_rejected_before_conversion(self):
        self.args.converter_sha256 = '0' * 64
        result, commands = self.simulated_run()
        self.assertEqual(result['stages']['convert']['status'], 'failed')
        self.assertIn('binary changed', result['stages']['convert']['error'])
        self.assertEqual(commands, [])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_page_field_helper_is_frozen_with_the_evaluation_scripts(self):
        with patch.object(pipeline.shutil, 'which', return_value=None):
            identity = pipeline.provenance(self.args)
        helper = identity['supporting_scripts']['docx_page_fields.py']
        self.assertEqual(Path(helper['path']), pipeline.ROOT / 'scripts/docx_page_fields.py')
        pipeline.freeze_tooling(self.args, identity)
        pipeline.assert_frozen_tooling(self.args)
        original_sha = pipeline.sha
        with patch.object(pipeline, 'sha', side_effect=lambda path:
                          '0' * 64 if Path(path) == Path(helper['path']) else original_sha(path)):
            result = pipeline.run_project(self.project, self.root / 'changed-page-helper', self.args)
        self.assertIn('docx_page_fields.py', result['pipeline_error'])
        self.assertIn('evaluation script changed', result['pipeline_error'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_changed_evaluation_script_cannot_receive_frozen_run_provenance(self):
        script = self.root / 'gate.py'
        script.write_text('initial')
        self.args.frozen_tooling = [pipeline.file_info(script)]
        pipeline.assert_frozen_tooling(self.args)
        script.write_text('changed')
        result = pipeline.run_project(self.project, self.root / 'changed-tooling', self.args)
        self.assertIn('evaluation script changed', result['pipeline_error'])
        self.assertFalse(result['acceptance']['machine_passed'])

    def test_heading_and_native_quality_inputs_cannot_change_after_freeze(self):
        with patch.object(pipeline.shutil, 'which', return_value=None):
            identity = pipeline.provenance(self.args)
        required = ('heading_layout.py', 'wps_quality_pixels.py', 'wps_quality_capture.swift',
                    'assets/wps-quality/high-12.1.29697-dark-2x.png',
                    'assets/wps-quality/high-12.1.29697-dark-2x.json',
                    'assets/wps-quality/high-12.1.29697-light-2x.png',
                    'assets/wps-quality/high-12.1.29697-light-2x.json')
        for name in required:
            with self.subTest(name=name):
                helper = identity['supporting_scripts'][name]
                pipeline.freeze_tooling(self.args, identity)
                pipeline.assert_frozen_tooling(self.args)
                original_sha = pipeline.sha
                with patch.object(pipeline, 'sha', side_effect=lambda path:
                                  '0' * 64 if Path(path) == Path(helper['path']) else original_sha(path)):
                    with self.assertRaisesRegex(ValueError, 'evaluation script changed'):
                        pipeline.assert_frozen_tooling(self.args)

    @unittest.skipUnless(shutil.which('pdflatex'), 'requires actual TeX for date-policy regression')
    def test_reference_today_uses_the_same_fixed_calendar_date_as_converter(self):
        main = self.project / 'main.tex'
        main.write_text(r'\documentclass{article}\begin{document}\today\end{document}')
        result = pipeline.compile_reference(self.project, main, self.root / 'date-reference', 'pdflatex', 20)
        text = ''.join(page.extract_text() for page in PdfReader(result['pdf']['path']).pages)
        self.assertIn('January 1, 1980', text)

    @unittest.skipUnless(shutil.which('pdflatex') and shutil.which('bibtex'),
                         'requires actual TeX and BibTeX for bibliography convergence regression')
    def test_reference_build_runs_child_bibliography_and_reprocesses_citations_from_bbl(self):
        main = self.project / 'main.tex'
        main.write_text(
            r'\documentclass{article}\usepackage{bibunits}\begin{document}Main citation \cite{first2026}.'
            r'\bibliographystyle{plain}\bibliography{references}'
            r'\begin{bibunit}[plain]Appendix citation \cite{appendix2026}.'
            r'\putbib[references]\end{bibunit}\end{document}')
        bibliography = "\n".join([
            "@misc{first2026, author={Example, Alice}, title={First entry}, year={2026},",
            r"note={See also \cite{indirect2026}}}",
            "@misc{indirect2026, author={Example, Bob}, title={Indirect entry}, year={2025}}",
            "@misc{appendix2026, author={Example, Carol}, title={Appendix entry}, year={2024}}",
        ])
        (self.project / 'references.bib').write_text(bibliography + "\n")

        result = pipeline.compile_reference(
            self.project, main, self.root / 'bibliography-convergence', 'pdflatex', 30)

        build = self.root / 'bibliography-convergence'
        self.assertTrue((build / 'bu1.bbl').is_file())
        outputs = result['bibliography_outputs']
        self.assertEqual({item['relative_path'] for item in outputs}, {'main.bbl', 'bu1.bbl'})
        self.assertTrue(all(item['relative_path'] == str(Path(item['aux_relative_path']).with_suffix('.bbl'))
                            and item['source']['sha256'] == pipeline.sha(build / item['relative_path'])
                            for item in outputs))
        self.assertIn(r'\citation{indirect2026}', (build / 'main.aux').read_text())
        self.assertGreaterEqual(sum(command['argv'][0].endswith('bibtex')
                                    for command in result['commands']), 3)
        text = ''.join(page.extract_text() for page in PdfReader(result['pdf']['path']).pages)
        self.assertIn('Indirect entry', text)
        self.assertIn('Appendix entry', text)

    @unittest.skipUnless(shutil.which('pdflatex') and shutil.which('bibtex') and
                         (pipeline.ROOT / 'target/debug/tex2word').is_file(),
                         'requires actual BibTeX, TeX, and built converter')
    def test_generated_bibtex_preserves_full_author_and_note_in_native_docx(self):
        (self.project / 'main.tex').write_text(
            r'\documentclass{article}\begin{document}Citation \cite{fixture2026}.'
            r'\bibliographystyle{plain}\bibliography{references}\end{document}')
        (self.project / 'references.bib').write_text(
            '@misc{fixture2026,\n  author = {Example, Test},\n'
            '  title = {Complete-project conversion fixture},\n  year = {2026},\n'
            '  note = {Synthetic development data, not an external publication}\n}\n')
        self.args.converter = pipeline.ROOT / 'target/debug/tex2word'
        self.args.timeout = 30
        out = self.root / 'actual-bibliography'
        with patch.object(pipeline, 'renderer_command',
                          side_effect=RuntimeError('test intentionally skips target GUI')):
            result = pipeline.run_project(self.project, out, self.args)
        self.assertEqual(result['stages']['reference']['status'], 'passed', result)
        self.assertEqual(result['stages']['convert']['status'], 'passed', result)
        with zipfile.ZipFile(out / 'converted.docx') as docx:
            document = ET.fromstring(docx.read('word/document.xml'))
        text = ''.join(document.itertext())
        self.assertIn('Synthetic development data, not an external publication', text)
        self.assertIn('Test Example', text)
        input_record = result['conversion_input']
        self.assertEqual(input_record['kind'], 'derived-project')
        self.assertEqual(input_record['tree'], pipeline.snapshot(out / 'conversion-project'))
        self.assertEqual(pipeline.snapshot(out / 'project'), pipeline.snapshot(self.project))
        self.assertTrue(input_record['source_unchanged_after_conversion'])
        self.assertTrue(input_record['bibliography']['converter_confirmed'])
        self.assertEqual(input_record['bibliography']['source']['sha256'],
                         pipeline.sha(out / 'reference-build/main.bbl'))


if __name__ == '__main__':
    unittest.main()
