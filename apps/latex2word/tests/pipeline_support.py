"""Temporary project and simulated tool outputs shared by pipeline tests."""
from argparse import Namespace
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from pypdf import PdfWriter

import project_pipeline as pipeline
import resolved_layout


class PipelineTestCase(unittest.TestCase):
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

    def pdf(self, path):
        writer = PdfWriter()
        writer.add_blank_page(612, 792)
        writer.write(path)

    def simulated_run(self, *, report_broken=False, receipt=True, reference_failed=False,
                      generated_bbl=None, confirm_bbl=True, evaluated_layout=False,
                      confirm_layout=True, tamper_layout=False, run_name='simulated'):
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
                    'main_relative': main.relative_to(project).as_posix(), 'main_sha256': pipeline.sha256(main),
                    'project_files': resolved_layout.project_files(project),
                    'inputs': [{'path': main.relative_to(project).as_posix(), 'sha256': pipeline.sha256(main)}]}})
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
                        'input': {'sha256': pipeline.sha256(out / 'converted.docx')},
                        'output': {'sha256': pipeline.sha256(out / 'target-export.pdf'), 'pages': 1}})
            elif argv[1].endswith('verify_pdf_replica.py'):
                self.assertIn('--native-semantic-text', argv)
                pipeline.write_json(out / 'acceptance-report.json', {'passed': True, 'checks': {}, 'mean_ink_f1': 1.0})
            else:
                raise AssertionError(argv)
            return {'exit_code': 0}

        with patch.object(pipeline, 'compile_reference', side_effect=reference), patch.object(pipeline, 'run_process', side_effect=process):
            result = pipeline.run_project(self.project, self.root / run_name, self.args)
        self.assertTrue((self.root / run_name / 'result.json').is_file())
        return result, commands
