"""Real TeX regressions for dependency-driven EPS reference preparation."""
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from run_files import sha256
from pipeline import reference
from pipeline.project import snapshot


@unittest.skipUnless(all(shutil.which(tool) for tool in ('pdflatex', 'epstopdf', 'gs')),
                     'requires a local TeX and Ghostscript installation')
class ReferenceAssetTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        self.project = self.root / 'project'
        self.project.mkdir()

    def source(self, figure, graphics_path=''):
        path = self.project / figure
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 100 100\n'
                        '0 0 moveto 100 100 lineto stroke\n%%EOF\n')
        main = self.project / 'main.tex'
        main.write_text(r'\documentclass{article}\usepackage{graphicx}' + graphics_path +
                        r'\begin{document}Before.\includegraphics{' + figure +
                        r'}After.\end{document}')
        return main

    def compile_and_check(self, main):
        before = snapshot(self.project)
        result = reference.compile_reference(self.project, main, self.root / 'build', 'pdflatex', 20)
        self.assertEqual(result['pdf']['pages'], 1)
        self.assertEqual(snapshot(self.project), before)
        assets = result['asset_preparations']
        self.assertEqual(len(assets), 1)
        self.assertEqual(assets[0]['kind'], 'eps-to-pdf')
        self.assertEqual(assets[0]['source']['sha256'], sha256(self.project / assets[0]['relative_source']))
        self.assertTrue(Path(assets[0]['output']['path']).is_relative_to(self.root / 'build'))
        self.assertEqual(assets[0]['output']['sha256'], sha256(assets[0]['output']['path']))
        self.assertTrue(all('-no-shell-escape' in c['argv'] for c in result['commands']
                            if Path(c['argv'][0]).name == 'pdflatex'))
        return result

    def test_explicit_eps_prepared_without_changing_project(self):
        self.compile_and_check(self.source('plot.eps'))

    def test_nested_eps_and_unused_invalid_eps(self):
        main = self.source('figures/plot.eps')
        (self.project / 'unused.eps').write_text('This unused file is not valid PostScript.')
        result = self.compile_and_check(main)
        self.assertEqual(result['asset_preparations'][0]['relative_source'], 'figures/plot.eps')

    def test_graphicspath_and_extensionless_eps(self):
        main = self.source('figures/plot.eps', r'\graphicspath{{figures/}}')
        main.write_text(main.read_text().replace(r'\includegraphics{figures/plot.eps}', r'\includegraphics{plot}'))
        self.compile_and_check(main)

    def test_eps_filename_with_spaces(self):
        self.compile_and_check(self.source('figures/plot with spaces.eps'))

    def test_multiple_referenced_eps_are_prepared_individually(self):
        main = self.source('first.eps')
        shutil.copyfile(self.project / 'first.eps', self.project / 'second.eps')
        main.write_text(main.read_text().replace('After.', r'\includegraphics{second.eps}After.'))
        before = snapshot(self.project)
        result = reference.compile_reference(self.project, main, self.root / 'build', 'pdflatex', 20)
        self.assertEqual({x['relative_source'] for x in result['asset_preparations']},
                         {'first.eps', 'second.eps'})
        self.assertEqual(snapshot(self.project), before)

    def test_eps_first_used_after_aux_is_loaded(self):
        main = self.source('plot.eps')
        main.write_text(r'\documentclass{article}\usepackage{graphicx}'
                        r'\begin{document}\makeatletter'
                        r'\@ifundefined{r@ready}{First pass only.}{\includegraphics{plot.eps}}'
                        r'\makeatother\label{ready}\end{document}')
        self.compile_and_check(main)

    def test_external_eps_request_cannot_trigger_conversion(self):
        external = self.root / 'outside.eps'
        external.write_text('%!PS-Adobe-3.0 EPSF-3.0')
        log = self.root / 'request.log'
        log.write_text(f'Package epstopdf Info: Source file: <{external}>'
                       ' Output file: <outside-eps-converted-to.pdf>\n'
                       "File `outside-eps-converted-to.pdf' not found")
        with patch.object(reference, 'run_process') as process:
            with self.assertRaisesRegex(ValueError, 'local regular project file'):
                reference.prepare_missing_eps(self.project, self.project / 'main.tex',
                                             self.root / 'build', log, 3, {}, set())
        process.assert_not_called()

    def test_unrelated_tex_error_is_not_hidden(self):
        main = self.source('plot.eps')
        main.write_text(main.read_text().replace('Before.', r'\undefinedAssetTestCommand'))
        with self.assertRaises(RuntimeError):
            reference.compile_reference(self.project, main, self.root / 'build', 'pdflatex', 20)
        self.assertFalse(list((self.root / 'build').rglob('*-eps-converted-to.pdf')))


if __name__ == '__main__':
    unittest.main()
