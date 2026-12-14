"""Real-TeX contract tests for evaluated layout and its immutable reference."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from pypdf import PdfReader, PdfWriter
from pypdf.generic import (ArrayObject, DecodedStreamObject, DictionaryObject,
                           NameObject, NumberObject)

from pipeline import native_input, reference
from run_files import file_info, sha256, write_json
from pipeline.project import snapshot
import resolved_layout


class StandaloneProbeTests(unittest.TestCase):
    def test_load_by_absolute_path_outside_workbench(self):
        probe = """
import importlib.util
import json
import sys
spec = importlib.util.spec_from_file_location('probe', sys.argv[1])
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
print(json.dumps(probe.project_files('.')))
"""
        with tempfile.TemporaryDirectory() as directory:
            main = Path(directory) / "main.tex"
            main.write_text("example", encoding="utf-8")
            output = subprocess.check_output(
                [sys.executable, "-I", "-c", probe, str(Path(resolved_layout.__file__).resolve())],
                cwd=directory, text=True,
            )
            self.assertEqual(json.loads(output), [{"path": main.name, "sha256": sha256(main)}])


@unittest.skipUnless(shutil.which("pdflatex"), "requires actual pdfTeX")
class ResolvedLayoutTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()
        self.project = self.root / "project"
        self.project.mkdir()

    def compile(self, main, engine="pdflatex", timeout=20):
        before = snapshot(self.project)
        result = reference.compile_reference(self.project, main, self.root / "build", engine, timeout)
        self.assertEqual(snapshot(self.project), before)
        receipt = result["resolved_layout"]
        self.assertEqual(receipt["status"], "collected", receipt)
        self.assertEqual(sha256(result["pdf"]["path"]), receipt["reference_pdf"]["sha256"])
        metadata = json.loads(Path(receipt["metadata"]["path"]).read_text())
        self.assertEqual(metadata["schema_version"], 1)
        self.assertEqual(metadata["kind"], "tex-resolved-layout")
        self.assertEqual(metadata["capture"], "para/begin")
        self.assertEqual(metadata["selection"]["candidate_modes"], 1)
        self.assertEqual(metadata["source"]["main_sha256"], sha256(main))
        self.assertEqual(metadata["source"]["project_files"], resolved_layout.project_files(self.project))
        for item in metadata["source"]["inputs"]:
            self.assertEqual(item["sha256"], sha256(self.project / item["path"]))
        # Every converged reference pass still targets the main source directly.
        # REVTeX can also run BibTeX on an automatically generated notes file.
        tex_passes = [cmd for cmd in result["commands"] if Path(cmd["argv"][0]).name == engine]
        for command in tex_passes:
            self.assertEqual(command["argv"][-1], main.name)
            self.assertIn("-no-shell-escape", command["argv"])
        self.assertTrue(result["reference_converged"])
        self.assertEqual(len(tex_passes), result["reference_passes"])
        self.assertGreaterEqual(result["reference_passes"], 2)
        self.assertLessEqual(result["reference_passes"], reference.MAX_REFERENCE_PASSES)
        self.assertIn("-no-shell-escape", receipt["process"]["argv"])
        self.assertIn("-jobname=" + main.stem, receipt["process"]["argv"])
        return result, metadata

    def assert_physical_paper_binding(self, engine, setup):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass[letterpaper]{report}" + setup +
                        r"\begin{document}First body.\newpage Second body.\end{document}")
        result, metadata = self.compile(main, engine, 60)
        pages = PdfReader(result["pdf"]["path"]).pages
        self.assertEqual(len(pages), 2)
        sp_per_bp = 65536 * 72.27 / 72
        for page in pages:
            for field, actual in (("paper_width_sp", page.mediabox.width),
                                  ("paper_height_sp", page.mediabox.height)):
                self.assertAlmostEqual(metadata["layout"][field] / sp_per_bp,
                                       float(actual), places=4)
        raw = next(sample["layout"] for sample in metadata["snapshots"]
                   if sample["capture"] == metadata["capture"])
        # Changing paper dimensions must preserve the measured text rectangle.
        for field in ("left_sp", "top_sp", "text_width_sp", "text_height_sp"):
            self.assertEqual(metadata["layout"][field], raw[field])
        for paper, size, leading, trailing in (
                ("paper_width_sp", "text_width_sp", "left_sp", "right_sp"),
                ("paper_height_sp", "text_height_sp", "top_sp", "bottom_sp")):
            layout = metadata["layout"]
            self.assertEqual(layout[paper], layout[size] + layout[leading] + layout[trailing])
        self.assertTrue(metadata["paper_binding"]["logical_paper_differs"])
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])

    def test_pdftex_physical_paper_overrides_logical_paper_without_moving_body(self):
        self.assert_physical_paper_binding(
            "pdflatex", r"\pdfpagewidth=200mm\pdfpageheight=280mm")

    @unittest.skipUnless(shutil.which("lualatex"), "requires actual LuaTeX")
    def test_luatex_physical_paper_overrides_logical_paper_without_moving_body(self):
        self.assert_physical_paper_binding(
            "lualatex", r"\pagewidth=200mm\pageheight=280mm")

    @unittest.skipUnless(shutil.which("xelatex"), "requires actual XeTeX")
    def test_xetex_physical_paper_overrides_logical_paper_without_moving_body(self):
        self.assert_physical_paper_binding(
            "xelatex", r"\AtBeginDvi{\special{papersize=200mm,280mm}}")

    def test_footer_skip_is_measured_from_executed_tex_without_changing_reference(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{report}\newif\ifcompactfooter\compactfootertrue"
                        r"\ifcompactfooter\footskip=32pt\else\footskip=2pt\fi"
                        r"\begin{document}Body.\end{document}")
        result, metadata = self.compile(main)
        self.assertEqual(metadata["layout"]["footskip_sp"], 32 * 65536)
        self.assertTrue(all(sample["layout"]["footskip_sp"] == 32 * 65536
                            for sample in metadata["snapshots"]))
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])

    def test_one_sided_report_does_not_activate_its_unused_even_margin(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass[12pt,openany]{report}\begin{document}"
                        r"First page.\newpage Second page.\end{document}")
        result, metadata = self.compile(main)
        self.assertIs(metadata["layout"]["two_sided"], False)
        self.assertNotEqual(metadata["layout"]["left_sp"], metadata["layout"]["even_left_sp"])
        self.assertTrue(all(sample["layout"]["two_sided"] is False
                            for sample in metadata["snapshots"]))
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])

    def test_executed_two_sided_flag_follows_source_state(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass[oneside]{report}"
                        r"\makeatletter\@twosidetrue\makeatother"
                        r"\begin{document}First.\newpage Second.\end{document}")
        result, metadata = self.compile(main)
        self.assertIs(metadata["layout"]["two_sided"], True)
        self.assertTrue(all(sample["layout"]["two_sided"] is True
                            for sample in metadata["snapshots"]))
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])

    def test_class_def_requirepackage_expression_and_inactive_branch(self):
        (self.project / "layout.cls").write_text(
            r"\NeedsTeXFormat{LaTeX2e}\ProvidesClass{layout}"
            r"\LoadClass[twocolumn]{article}\RequirePackage{layoutpkg}\input{layout.def}")
        (self.project / "layoutpkg.sty").write_text(
            r"\ProvidesPackage{layoutpkg}"
            r"\renewcommand\normalsize{\@setfontsize\normalsize{9}{11}}\normalsize")
        (self.project / "layout.def").write_text(
            r"\newif\iflayoutwide\layoutwidefalse"
            r"\iflayoutwide\textwidth=50pc\else\textwidth=\dimexpr30pc+2pc\relax\fi"
            r"\ifdefined\UnknownLayoutSwitch\columnsep=99pt\else\columnsep=1.25pc\fi"
            r"\textheight=47pc\paperwidth=8.5in\paperheight=11in"
            r"\oddsidemargin=-0.125in\evensidemargin=0.125in"
            r"\topmargin=-0.25in\headheight=12pt\headsep=15pt")
        chapter = self.project / "chapters"
        chapter.mkdir()
        main = chapter / "main.tex"
        main.write_text(r"\documentclass{layout}\begin{document}Job: \jobname."
                        r"\input{body}\end{document}")
        (self.project / "body.tex").write_text("A stable body with ordinary words.")
        _, metadata = self.compile(main)
        value = metadata["layout"]
        self.assertEqual(value["columns"], 2)
        self.assertEqual(value["text_width_sp"], 32 * 12 * 65536)
        self.assertEqual(value["text_height_sp"], 47 * 12 * 65536)
        self.assertEqual(value["column_sep_sp"], 15 * 65536)
        self.assertEqual(value["font_size_sp"], 9 * 65536)
        self.assertEqual(value["baseline_skip_sp"], 11 * 65536)
        self.assertEqual(metadata["source"]["main_relative"], "chapters/main.tex")
        self.assertEqual({item["path"] for item in metadata["source"]["inputs"]},
                         {"chapters/main.tex", "body.tex", "layout.cls", "layoutpkg.sty", "layout.def"})

    def test_user_override_and_single_column_are_actual_not_scanned_branches(self):
        (self.project / "layout.cls").write_text(
            r"\NeedsTeXFormat{LaTeX2e}\ProvidesClass{layout}\LoadClass{article}"
            r"\iffalse\twocolumn\textwidth=10pc\fi\textwidth=34pc")
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{layout}\setlength\textwidth{\dimexpr36pc-12pt\relax}"
                        r"\makeatletter\renewcommand\normalsize{\@setfontsize\normalsize{10.5}{13}}\makeatother"
                        r"\begin{document}Single column.\end{document}")
        _, metadata = self.compile(main)
        value = metadata["layout"]
        self.assertEqual(value["columns"], 1)
        self.assertEqual(value["text_width_sp"], 420 * 65536)
        self.assertEqual(value["font_size_sp"], int(10.5 * 65536))
        self.assertEqual(value["baseline_skip_sp"], 13 * 65536)

    def test_nonstandard_input_suffixes_are_bound_to_actual_bytes(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{article}\input{layout.custom}\begin{document}Bound.\end{document}")
        custom = self.project / "layout.custom"
        custom.write_text(r"\textwidth=31pc")
        unused = self.project / "unused.custom"
        unused.write_text("Not read by TeX.")
        _, metadata = self.compile(main)
        self.assertIn({"path": "layout.custom", "sha256": sha256(custom)}, metadata["source"]["inputs"])
        self.assertNotIn("unused.custom", {item["path"] for item in metadata["source"]["inputs"]})

    def test_body_columns_after_title_override_initial_state_and_ignore_title_paragraphs(self):
        (self.project / "layout.cls").write_text(
            r"\NeedsTeXFormat{LaTeX2e}\ProvidesClass{layout}\LoadClass{article}"
            r"\renewcommand\maketitle{\noindent Wide title.\par\twocolumn}")
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{layout}\begin{document}\maketitle "
                        r"Body one.\par Body two.\end{document}")
        _, metadata = self.compile(main)
        self.assertEqual(metadata["snapshots"][0]["layout"]["columns"], 1)
        self.assertEqual(metadata["layout"]["columns"], 2)
        self.assertGreaterEqual(metadata["selection"]["paragraph_samples"], 2)
        self.assertEqual(metadata["layout_variations"], [])

    def check_revtex_columns(self, options, columns):
        if not shutil.which("kpsewhich") or subprocess.run(
                ["kpsewhich", "revtex4-2.cls"], capture_output=True).returncode:
            self.skipTest("requires REVTeX 4.2")
        main = self.project / "main.tex"
        main.write_text(r"\documentclass[aps," + options + r"]{revtex4-2}"
                        r"\begin{document}\title{A wide title}\author{An Author}"
                        r"\affiliation{An Institute}\collaboration{A Group}"
                        r"\begin{abstract}Summary.\end{abstract}\maketitle "
                        r"First paragraph.\begin{widetext}\[a=b\]\end{widetext}"
                        r"Last paragraph.\end{document}")
        result, metadata = self.compile(main)
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])
        self.assertEqual(metadata["layout"]["columns"], columns)
        self.assertGreaterEqual(metadata["selection"]["paragraph_samples"], 2)
        roles = metadata["typography"]["uniform_roles"]
        self.assertIn("title", roles)
        self.assertNotIn("author", roles)
        self.assertNotIn("date", roles)

    def test_revtex_structured_author_keeps_body_columns(self):
        self.check_revtex_columns("reprint", 2)

    def test_revtex_executed_onecolumn_overrides_reprint(self):
        self.check_revtex_columns("reprint,onecolumn", 1)

    def test_dynamic_body_layout_is_explicit_not_silently_treated_as_uniform(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{article}\begin{document}One.\par"
                        r"\twocolumn Two.\par More.\end{document}")
        # Unlike ordinary one-mode helpers this deliberately produces a mixed
        # document which a single Word body layout cannot reproduce.
        result = reference.compile_reference(self.project, main, self.root / "build", "pdflatex", 20)
        self.assertEqual(result["resolved_layout"]["status"], "collected")
        metadata = json.loads(Path(result["resolved_layout"]["metadata"]["path"]).read_text())
        self.assertEqual({mode["layout"]["columns"] for mode in metadata["layout_variations"]}, {1, 2})
        self.assertEqual(metadata["selection"]["candidate_modes"], 2)

    def test_probe_keeps_reference_text_page_boxes_and_content_streams(self):
        main = self.project / "source document.tex"
        main.write_text(r"\documentclass[twocolumn]{article}\usepackage{graphicx}"
                        r"\title{Probe equivalence}\author{Example}\date{\today}"
                        r"\begin{document}\maketitle Job: \jobname."
                        r"\section{One}Text and $a^2+b^2=c^2$.\newpage More text.\end{document}")
        result, _ = self.compile(main)
        original = PdfReader(result["pdf"]["path"])
        probe = PdfReader(self.root / "build/layout-probe" / (main.stem + ".pdf"))
        self.assertEqual(len(original.pages), len(probe.pages))
        for expected, actual in zip(original.pages, probe.pages):
            self.assertEqual(tuple(expected.mediabox), tuple(actual.mediabox))
            self.assertEqual(expected.extract_text(), actual.extract_text())
            self.assertEqual(expected.get_contents().get_data(), actual.get_contents().get_data())

    def test_unavailable_probe_is_explicit_and_does_not_break_reference(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{article}\begin{document}Reference survives.\end{document}")
        with patch.object(resolved_layout, "parse_raw", side_effect=ValueError("injected incomplete output")):
            result = reference.compile_reference(self.project, main, self.root / "build", "pdflatex", 20)
        self.assertEqual(result["resolved_layout"]["status"], "unavailable")
        self.assertIn("injected incomplete", result["resolved_layout"]["error"])
        self.assertTrue(Path(result["pdf"]["path"]).is_file())
        self.assertFalse((self.root / "build/resolved-layout.json").exists())

    def test_sampling_heading_does_not_allocate_an_unused_normal_weight_font(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{article}\begin{document}\section{A heading}"
                        r"{\ttfamily Later mono paragraph.\par}\end{document}")
        result, metadata = self.compile(main)
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])
        self.assertEqual(metadata["layout"]["font_size_sp"], 10 * 65536)

    def test_typography_observes_executed_title_and_heading_styles(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\renewcommand\section{\@startsection{section}{1}{0pt}{2ex}{1ex}"
            r"{\normalfont\fontsize{13}{16}\selectfont\mdseries\itshape}}"
            r"\makeatother\title{Measured title}\author{Measured author}\date{}"
            r"\begin{document}\maketitle\section{Measured heading}Body."
            r"\subsection{Second level}More body.\end{document}")
        result, metadata = self.compile(main)
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])
        styles = metadata["typography"]["uniform_roles"]
        self.assertEqual(styles["title"]["font_size_sp"], int(17.28 * 65536))
        self.assertEqual(styles["section"]["font_size_sp"], 13 * 65536)
        self.assertEqual(styles["section"]["series"], "m")
        self.assertEqual(styles["section"]["shape"], "it")
        self.assertEqual(styles["subsection"]["font_size_sp"], 12 * 65536)

    def test_heading_indent_observes_positive_and_negative_before_skip(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\renewcommand\section{\@startsection{section}{1}{0pt}{2ex}{1ex}{\normalfont\large}}"
            r"\renewcommand\subsection{\@startsection{subsection}{2}{0pt}{-2ex}{1ex}{\normalfont}}"
            r"\makeatother\begin{document}\section{Positive}First paragraph."
            r"\subsection*{Negative}Second paragraph.\end{document}")
        _, metadata = self.compile(main)
        styles = metadata["typography"]["uniform_roles"]
        self.assertIs(styles["section"]["after_heading_indent"], True)
        self.assertIs(styles["subsection"]["after_heading_indent"], False)
        self.assertNotIn("after_heading_indent", styles["normal"])

    def test_indentfirst_is_executed_rather_than_inferred_from_skip_sign(self):
        main = self.project / "main.tex"
        main.write_text(r"\documentclass{article}\usepackage{indentfirst}"
                        r"\begin{document}\section{Negative default skip}Indented body.\end{document}")
        _, metadata = self.compile(main)
        self.assertIs(metadata["typography"]["uniform_roles"]["section"]["after_heading_indent"], True)

    def test_local_style_indent_change_is_not_mistaken_for_following_paragraph_state(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\renewcommand\section{\@startsection{section}{1}{0pt}{2ex}{1ex}"
            r"{\normalfont\large\@afterindentfalse}}"
            r"\makeatother\begin{document}\section{Local state}Body.\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("after_heading_indent", metadata["typography"]["uniform_roles"]["section"])

    def test_custom_afterheading_hook_keeps_indent_unknown(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\AddToHook{cmd/@afterheading/after}{\@afterindenttrue}"
            r"\makeatother\begin{document}\section{Custom handler}Body.\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("after_heading_indent", metadata["typography"]["uniform_roles"]["section"])

    def test_mixed_heading_fonts_are_not_collapsed_to_a_guessed_style(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\begin{document}\section{First}Body."
            r"\makeatletter\renewcommand\section{"
            r"\@startsection{section}{1}{0pt}{2ex}{1ex}{\normalfont\small}}"
            r"\makeatother\section{Second}More body."
            r"\paragraph{Run-in}Paragraph text.\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("section", metadata["typography"]["uniform_roles"])
        self.assertEqual(len(metadata["typography"]["mixed_roles"]["section"]), 2)
        self.assertIn("paragraph", metadata["typography"]["uniform_roles"])

    def test_title_declared_inside_document_is_observed_at_use(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\date{}\begin{document}\makeatletter"
            r"\gdef\@title{Late title}\gdef\@author{Late author}\makeatother\maketitle "
            r"Body text.\end{document}")
        _, metadata = self.compile(main)
        self.assertIn("title", metadata["typography"]["uniform_roles"])
        self.assertIn("author", metadata["typography"]["uniform_roles"])

    def test_replaced_section_observer_cannot_claim_uniform_coverage(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter\let\savedstartsection\@startsection\makeatother"
            r"\begin{document}\section{First}Body.\makeatletter"
            r"\def\@startsection#1#2#3#4#5#6{"
            r"\savedstartsection{#1}{#2}{#3}{#4}{#5}{\normalfont\Huge}}"
            r"\makeatother\section{Second}More body.\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("section", metadata["typography"]["uniform_roles"])
        self.assertIn("section", metadata["typography"]["incomplete_roles"])

    def test_footnote_observes_the_final_content_font_and_body_default(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\renewcommand\@makefntext[1]{\fontsize{7.25}{9}\selectfont\noindent#1}"
            r"\makeatother\begin{document}Body.\footnote{Measured note.}"
            r"{\small A locally small paragraph.\par}Body again.\end{document}")
        _, metadata = self.compile(main)
        styles = metadata["typography"]["uniform_roles"]
        self.assertEqual(styles["normal"]["font_size_sp"], 10 * 65536)
        self.assertEqual(styles["footnote"]["font_size_sp"], int(7.25 * 65536))
        self.assertEqual(styles["footnote"]["baseline_skip_sp"], 9 * 65536)
        self.assertNotIn("cjk_font_size_sp", styles["normal"])

    def test_replaced_footnote_observer_cannot_claim_uniform_coverage(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\begin{document}Body.\footnote{First note.}"
            r"\makeatletter\long\def\@makefntext#1{\noindent#1}\makeatother "
            r"Body.\footnote{Second note.}\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("footnote", metadata["typography"]["uniform_roles"])
        self.assertIn("footnote", metadata["typography"]["incomplete_roles"])
        self.assertIn("normal", metadata["typography"]["uniform_roles"])

    def test_mixed_footnote_sizes_remain_diagnostic(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\begin{document}Body.\footnote{First note.}"
            r"\makeatletter\renewcommand\footnotesize{\@setfontsize\footnotesize{7}{9}}"
            r"\makeatother Body.\footnote{Second note.}\end{document}")
        _, metadata = self.compile(main)
        self.assertNotIn("footnote", metadata["typography"]["uniform_roles"])
        self.assertEqual({sample["font_size_sp"] for sample in
                          metadata["typography"]["mixed_roles"]["footnote"]},
                         {7 * 65536, 8 * 65536})

    def test_temporary_title_footnote_definition_does_not_hide_body_samples(self):
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\makeatletter"
            r"\renewcommand\maketitle{\begingroup\long\def\@makefntext##1{##1}"
            r"A title paragraph.\par\endgroup}"
            r"\makeatother\begin{document}\maketitle Body.\footnote{A body note.}\end{document}")
        _, metadata = self.compile(main)
        self.assertIn("footnote", metadata["typography"]["uniform_roles"])
        self.assertNotIn("footnote", metadata["typography"]["incomplete_roles"])

    @unittest.skipUnless(shutil.which("lualatex") and shutil.which("kpsewhich"),
                         "requires actual LuaTeX")
    def test_luatexja_records_actual_cjk_size_without_resizing_latin_or_pdf(self):
        if subprocess.run(["kpsewhich", "luatexja-fontspec.sty"], capture_output=True).returncode:
            self.skipTest("requires luatexja-fontspec")
        main = self.project / "main.tex"
        main.write_text(
            r"\documentclass{article}\usepackage{luatexja-fontspec}"
            r"\setmainjfont[Scale=0.83]{HaranoAjiMincho-Regular}"
            r"\begin{document}日本語と Latin body.\footnote{日本語と Latin note.}"
            r"{\small 小さな本文。\par}\section{日本語と Latin heading}本文。\end{document}")
        result, metadata = self.compile(main, "lualatex", 60)
        self.assertTrue(result["resolved_layout"]["noninterference"]["passed"])
        styles = metadata["typography"]["uniform_roles"]
        for role, nominal in (("normal", 10), ("footnote", 8), ("section", 14.4)):
            self.assertAlmostEqual(styles[role]["font_size_sp"] / 65536, nominal, places=4)
            self.assertAlmostEqual(styles[role]["cjk_font_size_sp"] / 65536,
                                   nominal * 0.83, places=4)


class PhysicalPaperTests(unittest.TestCase):
    def bind(self, dimensions, mutation=None, layout=None):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "reference.pdf"
            writer = PdfWriter()
            for width, height in dimensions:
                page = writer.add_blank_page(width=width, height=height)
                if mutation:
                    mutation(page)
            writer.write(path)
            # All dimensions here are TeX sp, independent of PDF's bp unit.
            measured = {"paper_width_sp": 40000000, "paper_height_sp": 52000000,
                        "left_sp": 4000000, "top_sp": 5000000,
                        "right_sp": 16000000, "bottom_sp": 17000000,
                        "text_width_sp": 20000000, "text_height_sp": 30000000}
            return resolved_layout._bind_reference_paper({**measured, **(layout or {})}, path)

    def test_pdf_bp_are_converted_to_tex_sp_once_and_text_rectangle_is_preserved(self):
        bound, evidence = self.bind([(612, 792), (612, 792)])
        self.assertEqual(bound["paper_width_sp"], 40258437)
        self.assertEqual(bound["paper_height_sp"], 52099154)
        self.assertEqual(bound["right_sp"], 16258437)
        self.assertEqual(bound["bottom_sp"], 17099154)
        self.assertEqual(evidence["pages"], 2)

    def test_mixed_or_absent_physical_pages_are_rejected(self):
        for pages in ([], [(612, 792), (595.276, 841.89)]):
            with self.subTest(pages=pages), self.assertRaises(ValueError):
                self.bind(pages)

    def test_rotated_cropped_offset_or_scaled_pages_are_not_guessed(self):
        def cropped(page):
            page.cropbox.upper_right = (600, 780)
        def offset(page):
            page.mediabox.lower_left = (1, 1)
        for mutation in (lambda page: page.rotate(90), cropped, offset,
                         lambda page: page.__setitem__(NameObject("/UserUnit"), NumberObject(2))):
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                self.bind([(612, 792)], mutation)

    def test_text_outside_physical_paper_is_rejected_without_clamping(self):
        for layout in ({"left_sp": -1}, {"top_sp": -1},
                       {"text_width_sp": 40000000}, {"text_height_sp": 52000000}):
            with self.subTest(layout=layout), self.assertRaises(ValueError):
                self.bind([(612, 792)], layout=layout)


class RawLayoutTests(unittest.TestCase):
    def test_heading_indent_raw_bool_is_role_scoped_optional_and_mixed(self):
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            sample = "font_size_sp=655360\nbaseline_skip_sp=786432\nseries=m\nshape=n\n"
            raw.write_text("role=section\n" + sample + "after_heading_indent=1\n" +
                           "role=subsection\n" + sample + "after_heading_indent=0\n")
            styles = resolved_layout.parse_typography(raw)["uniform_roles"]
            self.assertIs(styles["section"]["after_heading_indent"], True)
            self.assertIs(styles["subsection"]["after_heading_indent"], False)
            raw.write_text("role=section\n" + sample + "after_heading_indent=1\n" +
                           "role=section\n" + sample + "after_heading_indent=0\n")
            self.assertIn("section", resolved_layout.parse_typography(raw)["mixed_roles"])
            raw.write_text("role=section\n" + sample + "after_heading_indent=1\n" +
                           "unobserved=heading-indent\nrole=section\n" + sample)
            styles = resolved_layout.parse_typography(raw)["uniform_roles"]
            self.assertIn("section", styles)
            self.assertNotIn("after_heading_indent", styles["section"])
            for role, value in (("normal", "1"), ("title", "0"), ("footnote", "1"),
                                ("section", "true"), ("section", "2")):
                raw.write_text("role=" + role + "\n" + sample + "after_heading_indent=" + value + "\n")
                with self.assertRaises(ValueError):
                    resolved_layout.parse_typography(raw)

    def test_actual_cjk_size_is_optional_paired_and_mixed_when_it_changes(self):
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            sample = "font_size_sp=655360\nbaseline_skip_sp=786432\nseries=m\nshape=n\n"
            raw.write_text("role=normal\n" + sample + "cjk_font_size_sp=606023\n" +
                           "role=footnote\n" + sample)
            result = resolved_layout.parse_typography(raw)
            self.assertEqual(result["uniform_roles"]["normal"]["cjk_font_size_sp"], 606023)
            self.assertNotIn("cjk_font_size_sp", result["uniform_roles"]["footnote"])
            raw.write_text("role=normal\n" + sample + "cjk_font_size_sp=606023\n" +
                           "role=normal\n" + sample + "cjk_font_size_sp=600000\n")
            self.assertNotIn("normal", resolved_layout.parse_typography(raw)["uniform_roles"])
            for value in ("0", "-1", "1073741824", "oops"):
                raw.write_text("role=normal\n" + sample + "cjk_font_size_sp=" + value + "\n")
                with self.assertRaises(ValueError):
                    resolved_layout.parse_typography(raw)

    def test_lost_observer_removes_only_sectioning_uniform_roles(self):
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            sample = "font_size_sp=655360\nbaseline_skip_sp=0\nseries=m\nshape=n\n"
            raw.write_text("role=title\n" + sample + "role=section\n" + sample +
                           "unobserved=sectioning\n")
            result = resolved_layout.parse_typography(raw)
            self.assertIn("title", result["uniform_roles"])
            self.assertNotIn("section", result["uniform_roles"])
            self.assertEqual(result["incomplete_roles"],
                             ["section", "subsection", "subsubsection", "paragraph", "subparagraph"])
            for text in ("role=section\nfont_size_sp=655360\nunobserved=sectioning\n",
                         "unobserved=sectioning\nunobserved=sectioning\n",
                         "unobserved=other\n"):
                raw.write_text(text)
                with self.assertRaises(ValueError):
                    resolved_layout.parse_typography(raw)

    def test_typography_parser_rejects_incomplete_duplicate_and_invalid_dimensions(self):
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            valid = "role=section\nfont_size_sp=655360\nbaseline_skip_sp=0\nseries=m\nshape=n\n"
            raw.write_text(valid)
            self.assertEqual(resolved_layout.parse_typography(raw)["uniform_roles"]["section"]["baseline_skip_sp"], 0)
            for text in (valid.replace("655360", "0"), valid.replace("shape=n\n", ""),
                         valid + "shape=it\n", valid.replace("=655360", "=oops"),
                         valid.replace("role=section", "role=unknown")):
                raw.write_text(text)
                with self.assertRaises(ValueError):
                    resolved_layout.parse_typography(raw)

    def test_same_operators_with_different_font_mapping_fail_noninterference(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / name for name in ("reference.pdf", "candidate.pdf")]
            for path, glyph in zip(paths, ("/A", "/B")):
                writer = PdfWriter()
                page = writer.add_blank_page(width=612, height=792)
                font = DictionaryObject({NameObject("/Type"): NameObject("/Font"),
                    NameObject("/Subtype"): NameObject("/Type1"), NameObject("/BaseFont"): NameObject("/Helvetica"),
                    NameObject("/Encoding"): DictionaryObject({NameObject("/Type"): NameObject("/Encoding"),
                        NameObject("/BaseEncoding"): NameObject("/WinAnsiEncoding"),
                        NameObject("/Differences"): ArrayObject([NumberObject(65), NameObject(glyph)])})})
                page[NameObject("/Resources")] = DictionaryObject({NameObject("/Font"):
                    DictionaryObject({NameObject("/F1"): font})})
                content = DecodedStreamObject()
                content.set_data(b"BT /F1 12 Tf 10 10 Td (A) Tj ET\n")
                page.replace_contents(content)
                writer.write(path)
            result = resolved_layout._probe_equivalence(*paths)
            self.assertFalse(result["passed"])
            expected, actual = result["reference_pages"][0], result["probe_pages"][0]
            self.assertEqual(expected["content_sha256"], actual["content_sha256"])
            self.assertNotEqual(expected["text_sha256"], actual["text_sha256"])
            self.assertNotEqual(expected["resources_sha256"], actual["resources_sha256"])

    def test_same_operators_with_different_image_bytes_fail_noninterference(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / name for name in ("reference.pdf", "candidate.pdf")]
            for path, pixels in zip(paths, (b"\xff\x00\x00", b"\x00\x00\xff")):
                writer = PdfWriter()
                page = writer.add_blank_page(width=612, height=792)
                picture = DecodedStreamObject()
                picture.set_data(pixels)
                picture.update({NameObject("/Type"): NameObject("/XObject"),
                    NameObject("/Subtype"): NameObject("/Image"), NameObject("/Width"): NumberObject(1),
                    NameObject("/Height"): NumberObject(1), NameObject("/ColorSpace"): NameObject("/DeviceRGB"),
                    NameObject("/BitsPerComponent"): NumberObject(8)})
                page[NameObject("/Resources")] = DictionaryObject({NameObject("/XObject"):
                    DictionaryObject({NameObject("/Im0"): writer._add_object(picture)})})
                content = DecodedStreamObject()
                content.set_data(b"q 10 0 0 10 10 10 cm /Im0 Do Q\n")
                page.replace_contents(content)
                writer.write(path)
            result = resolved_layout._probe_equivalence(*paths)
            self.assertFalse(result["passed"])
            expected, actual = result["reference_pages"][0], result["probe_pages"][0]
            self.assertEqual(expected["content_sha256"], actual["content_sha256"])
            self.assertEqual(expected["text_sha256"], actual["text_sha256"])
            self.assertNotEqual(expected["resources_sha256"], actual["resources_sha256"])

    def test_same_page_boxes_with_different_nonempty_content_fail_noninterference(self):
        with tempfile.TemporaryDirectory() as directory:
            paths = [Path(directory) / name for name in ("reference.pdf", "candidate.pdf")]
            for path, text in zip(paths, (b"Reference", b"Changed")):
                writer = PdfWriter()
                page = writer.add_blank_page(width=612, height=792)
                content = DecodedStreamObject()
                content.set_data(b"BT 10 10 Td (" + text + b") Tj ET\n")
                page.replace_contents(content)
                writer.write(path)
            result = resolved_layout._probe_equivalence(*paths)
            self.assertFalse(result["passed"])
            self.assertEqual(result["reference_pages"][0]["media_box"], result["probe_pages"][0]["media_box"])
            self.assertNotEqual(result["reference_pages"][0]["content_sha256"],
                                result["probe_pages"][0]["content_sha256"])
            self.assertNotEqual(result["reference_pages"][0]["content_sha256"],
                                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")

    def test_incomplete_duplicate_and_noninteger_outputs_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            raw = Path(directory) / "raw"
            for text in ("columns=1\n", "columns=1\ncolumns=2\n", "columns=oops\n"):
                raw.write_text(text)
                with self.assertRaises(ValueError):
                    resolved_layout.parse_raw(raw)

    def test_probe_filename_cannot_inject_tex(self):
        for name in ("x%oops.tex", "x{oops}.tex", "x\\oops.tex", "x^^61.tex", "x\noops.tex"):
            with self.assertRaises(ValueError):
                resolved_layout._wrapper(name)


class LayoutRebindingTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()
        self.project = self.root / "project"
        self.project.mkdir()
        self.main = self.project / "main.tex"
        self.main.write_text(r"\documentclass{article}\begin{document}A\end{document}")
        self.original_bbl = self.project / "main.bbl"
        self.original_bbl.write_text(r"\begin{thebibliography}{1}\bibitem{old}Old.\end{thebibliography}")
        (self.project / "unused.custom").write_text("Still part of the lookup namespace.")
        self.build = self.root / "reference-build"
        self.build.mkdir()
        (self.build / "main.bbl").write_text(r"\begin{thebibliography}{1}\bibitem{new}Authoritative.\end{thebibliography}")
        self.tree = snapshot(self.project)
        self.metadata = self.build / "resolved-layout.json"
        write_json(self.metadata, {"schema_version": 1, "source": {
            "main_relative": "main.tex", "main_sha256": sha256(self.main),
            "project_files": resolved_layout.project_files(self.project),
            "inputs": [{"path": "main.tex", "sha256": sha256(self.main)},
                       {"path": "main.bbl", "sha256": sha256(self.original_bbl)}]}})
        self.identity = file_info(self.metadata)

    def prepare(self):
        record = {}
        derived_main = native_input.prepare_native_input(self.project, self.main, self.build,
            self.root / "derived", {"engine": "pdflatex"}, self.tree, record)
        return derived_main, record

    def rebind(self, derived_main, record):
        return native_input.prepare_resolved_layout(self.project, self.main, derived_main,
            self.identity, self.tree, record, self.root / "conversion-resolved-layout.json")

    def test_only_authoritative_bbl_changes_rebind_and_original_evidence_remains(self):
        derived_main, record = self.prepare()
        result = self.rebind(derived_main, record)
        value = json.loads(Path(result["metadata"]["path"]).read_text())
        self.assertEqual(file_info(self.metadata), self.identity)
        self.assertEqual(snapshot(self.project), self.tree)
        self.assertEqual(value["source"]["project_files"], resolved_layout.project_files(derived_main.parent))
        self.assertEqual(value["rebinding"]["original_metadata"], self.identity)
        self.assertEqual(value["rebinding"]["derived_tree_sha256"], record["tree"]["tree_sha256"])
        self.assertEqual([change["path"] for change in value["rebinding"]["allowed_bibliography_changes"]], ["main.bbl"])
        self.assertEqual(next(item for item in value["source"]["inputs"] if item["path"] == "main.bbl")["sha256"],
                         sha256(derived_main.with_suffix(".bbl")))
        self.assertEqual([item["path"] for item in value["rebinding"]["changed_actual_inputs"]], ["main.bbl"])

    def test_unrelated_derived_source_change_cannot_rebind_even_with_current_tree_record(self):
        derived_main, record = self.prepare()
        (derived_main.parent / "article.cls").write_text("New namespace shadow.")
        record["tree"] = snapshot(derived_main.parent)
        with self.assertRaisesRegex(ValueError, "unrelated source changes"):
            self.rebind(derived_main, record)

    def test_new_original_namespace_file_invalidates_old_metadata(self):
        (self.project / "article.cls").write_text("New class shadow.")
        with self.assertRaisesRegex(ValueError, "inventory does not match"):
            self.rebind(self.main, {})

    def test_missing_complete_inventory_is_not_silently_accepted(self):
        value = json.loads(self.metadata.read_text())
        value["source"].pop("project_files")
        write_json(self.metadata, value)
        self.identity = file_info(self.metadata)
        with self.assertRaisesRegex(ValueError, "complete project inventory is required"):
            self.rebind(self.main, {})


if __name__ == "__main__":
    unittest.main()
