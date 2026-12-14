"""Real reference builds must include their generated indexes and glossaries."""
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

from pypdf import PdfReader

from run_files import sha256
from pipeline import reference
from pipeline.project import snapshot


@unittest.skipUnless(shutil.which('pdflatex') and shutil.which('makeindex'),
                     'requires actual TeX and MakeIndex')
class ReferenceIndexTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.project = self.root / 'project'
        self.project.mkdir()
        self.main = self.project / 'main.tex'

    def compile(self, source):
        self.main.write_text(source)
        before = snapshot(self.project)
        result = reference.compile_reference(
            self.project, self.main, self.root / 'build', 'pdflatex', 30)
        self.assertEqual(snapshot(self.project), before)
        text = ''.join(page.extract_text() for page in PdfReader(result['pdf']['path']).pages)
        self.assertTrue(result['reference_converged'])
        self.assertTrue(result['resolved_layout']['noninterference']['passed'], result['resolved_layout'])
        for output in result.get('auxiliary_outputs', []):
            path = self.root / 'build' / output['relative_path']
            self.assertEqual(output['source']['sha256'], sha256(path))
            self.assertTrue(output['inputs'])
            self.assertTrue(output['transcripts'])
            for record in output['inputs'] + output['transcripts']:
                self.assertEqual(record['sha256'], sha256(record['path']))
        return result, text

    def test_index_entries_are_sorted_and_included_in_reference_pdf(self):
        result, text = self.compile(
            r'\documentclass{article}\usepackage{makeidx}\makeindex'
            r'\begin{document}Body.\index{ZebraIndexMarker}\index{AppleIndexMarker}'
            r'\printindex\end{document}')
        self.assertIn('AppleIndexMarker', text)
        self.assertIn('ZebraIndexMarker', text)
        self.assertLess(text.index('AppleIndexMarker'), text.index('ZebraIndexMarker'))
        self.assertEqual({item['relative_path'] for item in result['auxiliary_outputs']}, {'main.ind'})
        self.assertEqual(sum(Path(command['argv'][0]).name == 'makeindex'
                             for command in result['commands']), 1)

    @unittest.skipUnless(shutil.which('makeglossaries'), 'requires makeglossaries')
    def test_regular_acronym_and_custom_glossaries_are_all_built(self):
        result, text = self.compile(
            r'\documentclass{article}\usepackage[acronym]{glossaries}'
            r'\newglossary[slg]{symbols}{sls}{slo}{Symbols}\makeglossaries'
            r'\newglossaryentry{fruit}{name={apple},description={FruitDescriptionMarker}}'
            r'\newacronym{cpu}{CPU}{ProcessorDescriptionMarker}'
            r'\newglossaryentry{omega}{type=symbols,name={omega},description={AngularDescriptionMarker}}'
            r'\begin{document}\gls{fruit}, \gls{cpu}, \gls{omega}.'
            r'\printglossaries\end{document}')
        for marker in ['FruitDescriptionMarker', 'ProcessorDescriptionMarker', 'AngularDescriptionMarker']:
            self.assertIn(marker, text)
        self.assertEqual({item['relative_path'] for item in result['auxiliary_outputs']},
                         {'main.gls', 'main.acr', 'main.sls'})
        self.assertTrue(any(Path(command['argv'][0]).name == 'makeglossaries'
                            for command in result['commands']))

    def test_missing_index_tool_fails_with_the_required_tool_and_input(self):
        self.main.write_text(
            r'\documentclass{article}\usepackage{makeidx}\makeindex'
            r'\begin{document}Body.\index{Entry}\printindex\end{document}')
        original = shutil.which
        with patch.object(reference.shutil, 'which', side_effect=lambda name:
                          None if name == 'makeindex' else original(name)):
            with self.assertRaisesRegex(ValueError, r'makeindex.*main.idx'):
                reference.compile_reference(self.project, self.main, self.root / 'build', 'pdflatex', 30)

    def test_rejected_index_entries_are_a_build_error_even_if_makeindex_exits_zero(self):
        self.main.write_text(
            r'\documentclass{article}\usepackage{makeidx}\makeindex'
            r'\begin{document}Body.\index{GoodEntry}'
            r'\makeatletter\immediate\write\@indexfile{invalid index line}\makeatother'
            r'\printindex\end{document}')
        with self.assertRaisesRegex(ValueError, r'makeindex.*rejected.*main.idx'):
            reference.compile_reference(self.project, self.main, self.root / 'build', 'pdflatex', 30)

    def test_auxiliary_state_includes_indexes_and_contents(self):
        build = self.root / 'state'
        build.mkdir()
        (build / 'main.aux').write_text('unchanged')
        first = reference.reference_aux_state(build)
        for suffix in ['idx', 'ind', 'toc', 'glo', 'gls', 'acn', 'acr']:
            with self.subTest(suffix=suffix):
                path = build / ('main.' + suffix)
                path.write_text('new state')
                second = reference.reference_aux_state(build)
                self.assertNotEqual(first, second)
                first = second


if __name__ == '__main__':
    unittest.main()
