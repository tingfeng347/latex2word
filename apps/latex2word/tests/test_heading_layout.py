"""Source-owned heading glue must survive the real TeX collection path."""
import json
from pathlib import Path
import shutil
import tempfile
import unittest

from pipeline import reference
from pipeline.project import snapshot


@unittest.skipUnless(shutil.which("pdflatex"), "requires actual pdfTeX")
class HeadingLayoutTests(unittest.TestCase):
    def collect(self, source):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name).resolve()
        project = root / "project"
        project.mkdir()
        main = project / "main.tex"
        main.write_text(source, encoding="utf-8")
        before = snapshot(project)
        result = reference.compile_reference(project, main, root / "build", "pdflatex", 20)
        self.assertEqual(snapshot(project), before)
        receipt = result["resolved_layout"]
        self.assertEqual(receipt["status"], "collected", receipt)
        self.assertTrue(receipt["noninterference"]["passed"])
        return json.loads(Path(receipt["metadata"]["path"]).read_text())

    def test_same_title_font_and_role_preserve_distinct_executed_glue(self):
        metadata = self.collect(
            r"\documentclass{article}\begin{document}Lead."
            r"\section{Same}Normal.\par{\small\section{Same}Small.\par}"
            r"\section{Same}Restored.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "collected", heading)
        self.assertEqual(len(heading["source_owners"]), 3)
        records = heading["executions"]
        self.assertEqual(len(records), 3)
        self.assertEqual([r["instance"] for r in records], [1, 1, 1])
        self.assertEqual(len({r["owner_id"] for r in records}), 3)
        self.assertEqual([r["before_natural_sp"] for r in records], [987588, 888828, 987588])
        self.assertEqual([r["after_natural_sp"] for r in records], [648987, 584088, 648987])
        self.assertIn("section", metadata["typography"]["uniform_roles"])

    def test_literal_arguments_and_macro_definitions_do_not_create_owners(self):
        metadata = self.collect(
            r"\documentclass{article}\newcommand\generated{\section{Indirect}}"
            r"\begin{document}\verb|\section{Literal}|\par"
            r"\generated Body.\section{Direct}More.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "collected", heading)
        self.assertEqual(len(heading["source_owners"]), 1)
        self.assertEqual(len(heading["executions"]), 1)

    def test_custom_sectioning_mechanism_is_explicitly_unavailable(self):
        metadata = self.collect(
            r"\documentclass{article}\makeatletter"
            r"\let\nativeSect\@sect\def\@sect#1#2#3#4#5#6[#7]#8{"
            r"\nativeSect{#1}{#2}{#3}{#4}{#5}{#6}[#7]{#8}}\makeatother"
            r"\begin{document}Lead.\section{Custom}Body.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "unavailable", heading)
        self.assertIn("mechanism", heading.get("reason", ""))

    def test_exact_hyperref_forwarder_preserves_native_glue(self):
        metadata = self.collect(
            r"\documentclass{article}\usepackage{hyperref}\begin{document}Lead."
            r"\section{Same}Normal.\par{\small\section*{Same}Small.\par}\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "collected", heading)
        self.assertEqual([r["after_natural_sp"] for r in heading["executions"]], [648987, 584088])

    def test_runtime_hyperref_native_alias_replacement_revokes_collection(self):
        metadata = self.collect(
            r"\documentclass{article}\usepackage{hyperref}\begin{document}Lead."
            r"\makeatletter\let\savedNativeSect\NR@sect"
            r"\def\NR@sect#1#2#3#4#5#6[#7]#8{\savedNativeSect{#1}{#2}{#3}{#4}{#5}{#6}[#7]{#8}}"
            r"\makeatother\section{Changed}Body.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "unavailable", heading)
        self.assertIn("mechanism changed", heading.get("reason", ""))

    def test_consecutive_displayed_heading_observes_native_nobreak_state(self):
        metadata = self.collect(
            r"\documentclass{article}\begin{document}Lead."
            r"\section{First}\subsection*{Second}Body.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "collected", heading)
        self.assertEqual([record["nobreak"] for record in heading["executions"]], [0, 1])

    def test_runtime_startsection_forwarder_is_not_assumed_equivalent(self):
        metadata = self.collect(
            r"\documentclass{article}\begin{document}Lead."
            r"\makeatletter\let\savedStartSection\@startsection"
            r"\def\@startsection#1#2#3#4#5#6{\savedStartSection{#1}{#2}{#3}{#4}{#5}{#6}}"
            r"\makeatother\section{Changed}Body.\end{document}")
        heading = metadata.get("heading_layout", {})
        self.assertEqual(heading.get("status"), "unavailable", heading)
        self.assertIn("mechanism changed", heading.get("reason", ""))


if __name__ == "__main__":
    unittest.main()
