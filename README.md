# tex2word (Rust)

Convert **LaTeX** to editable **Microsoft Word** (`.docx`) with native
OfficeMath (OMML) equations and live Word fields, and convert the `.docx` back
to LaTeX.

This is a Rust port of the Python [`tex2word`](https://pypi.org/project/tex2word/)
**1.1.0** core, with reviewed Rust fixes described below.
The conversion core remains native Rust. Optional fidelity review adds a small
HTTP client and image comparison layer for OpenAI-compatible multimodal APIs.

> **Version 2.4.0.** Catches up with the Python 1.1.0 reference: journal
> front matter for 17 classes, `threeparttable`/`sidewaystable`/sub-tables,
> real cached field numbers, ordered lists that restart, `\pageref`,
> `\subref` and listing captions, `\let`/`\csname`/conditionals/counters,
> block footnotes, and the reference's math fixes. Inputs recorded from the
> Python test suite remain regression coverage; expected values include
> reviewed Rust snapshot updates and exact booktabs deviations. See
> [Parity with Python](#parity-with-python) and
> [`CHANGELOG.md`](CHANGELOG.md).

## Install

```bash
cargo install tex2word-cli     # the `tex2word` binary
cargo add tex2word             # the library
```

From source (Rust **1.82+**):

```bash
git clone https://github.com/yfyang86/rstex2word
cd rstex2word
cargo build --release          # -> target/release/tex2word
```

## Command line

The CLI matches the Python one, including its arguments, help text and exit
codes:

```bash
tex2word convert paper.tex -o paper.docx            # LaTeX -> .docx
tex2word convert paper.tex --report report.html     # + coverage report (.json or .html)
tex2word convert paper.tex --reference-doc journal.docx --lang en-GB
tex2word convert paper.tex --citations zotero       # live Zotero/Mendeley fields
tex2word convert paper.tex --number-by-section --columns 2
tex2word convert paper.tex --mode fidelity -o paper-fidelity.docx --fidelity-report fidelity.json
tex2word convert sample.tex --mode positioned --positioned-report map.json
tex2word to-latex paper.docx -o roundtrip.tex       # .docx -> LaTeX (reconciles Word edits)
tex2word coverage papers/ -o coverage.html          # coverage dashboard for a folder
tex2word benchmark papers/ --fail-on-regression     # quantitative baseline
tex2word review pdf-pages/ word-pages/ -o review.json --provider both
tex2word review paper.pdf wps-export.pdf -o review.json --provider both
tex2word render --command 'your-render-wrapper {input} {output}' input.docx output.pdf
```

Run `tex2word convert --help` for every option. Setting `SOURCE_DATE_EPOCH`
makes the output fully reproducible.

### Complete-project evaluation pipeline

For a complete trusted LaTeX directory or ZIP, see the
[project pipeline guide](docs/project-pipeline.md): stage the project, compile
its reference, convert to DOCX, export through the actual target application,
and check the differences. It distinguishes semantic native conversion from
fixed pdf-layout reconstruction, preserves frozen-corpus exposure records,
and imports human review without rerunning conversion. The
[local upload workbench](docs/local-product.md) adds a loopback HTTP page for
trusted project ZIPs, a persistent serial queue, stage progress, diagnostics,
and artifact downloads. Run it with the same configured Python environment:

~~~bash
python scripts/project_server.py --port 8765 --converter target/release/tex2word
# Open http://127.0.0.1:8765
~~~

This remains a local tool; public hosting, hostile-TeX isolation, and general
conversion reliability are not established. The
[first six-class blind run](docs/blind-v1-results.md)
produced five DOCX/WPS exports, but zero of six cases met strict acceptance;
the record also discloses a date-policy confound and unknown human repair rates.
The [2026-11-28 implementation and validation report](docs/local-product-results.md)
adds real upload/download CUA evidence, three new held-out projects (0/3 strict
machine acceptance), and a separate six-case regression run (0/6). All six
regression cases now export through WPS; this execution improvement does not
establish general conversion quality or a measured human repair rate.
See the [product goal and remaining gaps](docs/product-goal.md).

### Multimodal fidelity review

tex2word review compares two directories of rendered page images or two PDF
files, computes deterministic pixel error and changed-pixel regions, and
optionally sends the paired pages plus the region summary to a vision model.
PDF inputs are rasterized at 144 DPI by default (--render-dpi changes this,
within 72-300 DPI); images are downscaled only for the model request, while the
local pixel comparison keeps the original raster resolution.
for a WPS/Word comparison, export the candidate DOCX from the target application
to PDF first. The model returns JSON diagnoses and bounded repair suggestions;
it never edits the DOCX binary directly. Re-rendering and the pixel gate remain
the acceptance step.

The client accepts OpenAI-style, DeepSeek-style, and other compatible gateways.
Use --provider both to send the comparison to both configured vision models
and keep their diagnoses side by side in the JSON report.
The endpoint may be a base URL such as https://api.xingchiapi.com or a full
/v1/chat/completions URL. Keep credentials in the environment:

    export TEX2WORD_LLM_PROVIDER=compatible
    export TEX2WORD_LLM_API_URL=https://api.xingchiapi.com
    export TEX2WORD_LLM_API_KEY=your-key
    export TEX2WORD_LLM_MODEL=gpt-6.1-sol
    tex2word review pdf-pages/ word-pages/ --output review.json

For the DeepSeek profile, use TEX2WORD_LLM_PROVIDER=deepseek and
TEX2WORD_LLM_MODEL=deepseek-v4.1-flash; for the GPT profile use
TEX2WORD_LLM_PROVIDER=openai and TEX2WORD_LLM_MODEL=gpt-6.1-sol. The
--api-key-env option lets a deployment choose a different secret variable.
The review command does not automate WPS/Word. It can rasterize the reference
and the PDF exported by the exact Word/WPS target at the same DPI, or compare
page-image directories produced by your own renderer.

`tex2word render` invokes a configured external renderer to create a PDF. It
passes the command template as executable and argument tokens without a shell;
`{input}`, `{output}`, and `{output_dir}` are expanded as paths. Supply a
small platform-specific wrapper when the target application needs GUI or OS
automation. The wrapper must write the PDF to `{output}`. This command makes
rendering repeatable, but the review and repair suggestions still require a
rerender-and-compare acceptance loop; the current CLI does not automatically
edit a DOCX based on model prose.

In `--provider both` mode, provider-specific settings can be supplied with
`DEEPSEEK_BASE_URL`, `DEEPSEEK_API_KEY`, `DEEPSEEK_MODEL`, `OPENAI_BASE_URL`,
`OPENAI_API_KEY`, and `OPENAI_MODEL`; explicitly provided shared CLI options
take precedence.

### Experimental fixed-page modes

Fidelity mode compiles the .tex source, extracts PDF page and character
geometry, and embeds each page as a fixed-position 300 dpi image. The ordinary
editable DOCX follows as a reflowed appendix. It preserves the PDF appearance
as a page preview; the text and equations are not overlaid as editable objects
in that mode.

Positioned mode is a narrow multi-page prototype. It uses SyncTeX to map
single-line plain-text paragraphs and unnumbered equation* blocks to PDF
rectangles, then writes native Word text and OMML into page-sized Word sections
at those positions. Explicit `\newpage` and `\clearpage` breaks are supported.
It rejects incomplete or unsupported mappings, including a supported source
object that spans PDF pages, so content is not silently dropped. It does not
embed a full-page image, which would duplicate the visible text and formulas.

The fixed-page modes target macOS, Windows, and Linux. They need a TeX
distribution with `xelatex`, `lualatex`, or `pdflatex` and the `synctex`
command available on `PATH`. Their PDF geometry adapter uses PDFium; provide the
matching native library for the OS and CPU architecture (`libpdfium.dylib`,
`pdfium.dll`, or `libpdfium.so`) beside the executable, in the system library
path, or through `TEX2WORD_PDFIUM_PATH` pointing to the library file. On macOS,
either fixed-page mode can fall back to system PDFKit if PDFium is unavailable;
Windows and Linux require PDFium. This is a native Rust application with a
native PDFium runtime dependency, not a single-library-free executable. Rotated
PDF pages are not supported yet. File-based conversion preserves the input
filename as TeX's job name. The default editable mode remains cross-platform and
does not compile TeX or change its existing output.

Fixed-page placement aligns native text and OMML to PDF-derived page geometry,
but DOCX renderers use different layout engines. Identical pixels across Word
releases, WPS, and LibreOffice are not guaranteed; each target renderer still
needs visual acceptance testing.

### PDF-coordinate reconstruction (Python)

For an existing PDF whose published page layout is authoritative,
[the PDF replica workflow](docs/pdf-replica.md) provides the separate
scripts/pdf_to_positioned_docx.py tool and a target-application export gate.
It defaults to system fonts and places visible native text at PDF coordinates,
with local graphics and explicitly reported individual-glyph fallbacks.
This fixed layout does not automatically reflow after edits: it contains
**zero OMML equations and zero native Word tables**. Use the ordinary LaTeX
conversion for semantic equations, tables, and a reflowable document.
See the guide for the checked Python dependency set, reconstruction commands,
and WPS/Word visual and searchable-text acceptance criteria.

## Library

```rust
use tex2word::{convert_source, ConvertOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src = r"\documentclass{article}\begin{document}Hi \textbf{there}, $x^2$.\end{document}";
    let result = convert_source(src, ".", &ConvertOptions::default())?;
    std::fs::write("out.docx", &result.docx)?;
    eprintln!("{}", result.report.summary()); // math: 1 OMML / 0 image / 0 raw; ...

    // back to LaTeX (uses the embedded IR manifest; reads foreign .docx too)
    let tex = tex2word::roundtrip::to_latex(&result.docx, true)?;

    // structural OOXML/OPC validation
    let problems = tex2word_validate::validate_docx(&result.docx)?;
    Ok(())
}
```

`convert_file(input, output, &opts)` does the same from and to disk.

## What it converts

Everything the Python 1.1.0 core install converts, including:

- **Structure**: title block and abstract, `\part`/`\chapter`/`\section`…
  with auto-numbered multilevel headings, `\appendix`, book/report classes,
  running heads, multi-column layout with full-width starred floats.
- **Math**: inline and display math, `equation`/`align`/`gather`/`cases`/
  matrices as native OMML, with live `SEQ Equation` numbers; the full
  amsmath/amssymb symbol set (`\boxed`, `\not`, `\bigl…\bigr` stretching
  delimiters, `\lvert`/`\lVert`, `\prescript`/`\sideset`, …); a fallback
  cascade (image via TeX + dvipng with `--math-image-fallback`, then raw
  LaTeX) recorded per equation in the report.
- **Live fields**: `\ref`/`\eqref`/`\pageref`/`\cref`/`\autoref`/`\nameref`,
  `SEQ` captions, `\tableofcontents`/`\listoffigures`/`\listoftables`,
  `\index`/`\printindex`, footnotes and endnotes.
- **Tables, figures, algorithms**: `tabular`/`longtable`/booktabs with spans,
  sub-figures, box-built figures, `algorithm`/`algorithmic`/`algorithm2e`.
- **TikZ and vector figures** (with system tools, see below): every
  `tikzpicture`/`pgfpicture`/`circuitikz`/`tikzcd`/`forest` in a figure is
  compiled with TeX and embedded as an image at its printed size; PDF and
  EPS figures are rasterised.
- **Citations**: BibTeX and `.bbl` bibliographies, numeric and author-year
  styles, `\nocite`, and live Zotero/Mendeley fields.
- **Macros and packages**: `\newcommand`/`\def`/`\newenvironment`, local
  `.sty` files, `siunitx`, `glossaries` acronyms, colors and tcolorbox callouts,
  theorems, CJK fonts via `xeCJK`.
- **Templates**: `--reference-doc` adopts a Word template's styles, theme,
  page geometry and headers/footers.
- **Round trip**: the IR travels inside the `.docx`; `to-latex` merges Word
  edits back in (accepting tracked changes) and also reads `.docx` files from
  other tools.

Unknown constructs never abort a conversion; they degrade and are logged in
the report.

## Parity with Python

The current development branch includes Rust-specific source-layout and
round-trip extensions. Its strict baseline is not currently green; the
coverage figures below describe the recorded corpus, not current pass counts.
See [development status](docs/development-status.md) for the latest local
validation, known failures, and the boundary of the WPS evidence.
The Rust-specific [emphasis scope repair](docs/typography-emphasis.md) also
preserves nested upright runs; it does not establish font-family matching
or whole-document visual acceptance.

The `tex2word-goldens` crate checks a maintained regression baseline derived
from the Python reference (CPython 3.12, pylatexenc 2.11, lxml 6 / libxml2 2.14,
zlib 1.3). Earlier Rust snapshot updates changed some expected values; some
expected hashes have no stored payload blob. Passing this suite does not
establish byte-for-byte parity with every original Python artifact. See the
[baseline provenance](crates/tex2word-goldens/README.md) for the exact limits.

- **Conversion and parsing**: 482 of 496 recorded conversions compare
  directly with the maintained baseline. Fourteen reverse only explicitly
  reviewed booktabs row-rule and border changes before strict IR/part-hash
  comparison. Of 671 parse paths, 644 compare directly and 27 use the same
  exact IR-path list. Reports and unrelated fields remain strict.
- **Reverse path**: the suite replays `read_docx`, `to_latex` (with and without
  reconciliation, and after simulated Word edits), `recover_ir` and
  `write_latex` over the recorded conversions. Current strict differences are
  tracked separately in the development status.
- **Building blocks**: the LaTeX walker, `latex2text`, macro expansion,
  preprocessing, BibTeX/`.bbl` parsing, LaTeX→OMML, the regex engine (13,560
  function-level cases), XML round-trips and libxml2's error messages for
  malformed XML (2,250 cases), zlib's compressed output, `validate_docx`, the
  report helpers and the CLI.

**Figures through system tools.** Where the Python reference needs its
optional `pdf` extra (pypdfium2), Rust drives tools that are usually already
installed with TeX:

| figure | needs |
|--------|-------|
| TikZ/PGF pictures | a TeX engine (`pdflatex`, `xelatex` or `lualatex`) with TikZ and `standalone`, plus `pdftoppm` (poppler); composite `remember picture`/overlay figures also need `pdfcrop` |
| PDF figures | `pdftoppm` (on macOS `sips` is a fallback) |
| EPS/PS figures | Ghostscript (`gs`) |

pdflatex documents compile their pictures with pdflatex and the paper's text
font; documents using `fontspec`/`unicode-math`/`polyglossia` prefer xelatex
or lualatex. Without the tools a figure degrades to its caption plus a report
warning. On Debian/Ubuntu:
`apt install texlive-latex-extra texlive-pictures texlive-fonts-recommended poppler-utils`.
`TEX2WORD_NO_EXTERNAL_TOOLS=1` hides all of them (the golden suite uses it);
`TEX2WORD_TIKZ_DEBUG=1` keeps the TikZ compile directory and prints the log.

**Not ported** (they need the optional Python extras, and Rust behaves like
the core install without them): the CSL engine for `--csl` (citeproc-py; the
built-in formatter is used with the same warning), the LaTeX→MathML
secondary math path (latex2mathml), matplotlib math images, and
`render_check` (LibreOffice + pypdfium2). External tools are used as in
Python: `latexml` for `--frontend latexml`, and `latex` + `dvipng` for math
images.

Where Python would crash with a traceback, the Rust CLI prints one
`error: ...` line and exits with the same status.

## Workspace

```
crates/
  tex2word-ir/           IR types, report, crossrefs; Python str/regex/json semantics
  tex2word-ooxml/        lxml-compatible XML tree/parser/serializer, ZIP + zlib deflate
  tex2word-latexwalker/  port of pylatexenc's LaTeX walker and latex2text
  tex2word-math/         LaTeX math -> OMML, the fallback cascade, OMML -> LaTeX
  tex2word-bib/          BibTeX/.bbl parsing and citation rendering
  tex2word-frontend/     LaTeX -> IR (preprocess, macros, parser, latexml, docx reader)
  tex2word-backend/      IR -> .docx (document, fields, numbering, templates, zotero)
  tex2word-latex/        IR -> LaTeX writer
  tex2word-validate/     structural OOXML/OPC validator
  tex2word-vision/       deterministic PDF/Word page-image comparison
  tex2word-llm/          OpenAI/DeepSeek-compatible multimodal client
  tex2word/              pipeline, round trip, benchmark: the public API
  tex2word-cli/          the `tex2word` binary
  tex2word-goldens/      parity tests against the Python reference (not published)
tools/golden/            scripts that record the goldens from Python
```

See [`DEVELOPMENT.md`](DEVELOPMENT.md) for the architecture and test workflow,
[`CONTRIBUTING.md`](CONTRIBUTING.md) for development rules and
[`CHANGELOG.md`](CHANGELOG.md) for release history.

## Testing

```bash
cargo test --workspace            # unit, API, acceptance and golden parity tests
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

Acceptance tests convert synthetic fixture papers (MIT, in
`crates/tex2word/tests/fixtures/`) that reproduce real-world failures:

| test | covers | opt-in run on the original |
|------|--------|----------------------------|
| `tikz_paper.rs` | TikZ files via `\input`, stacked pictures, nested `\input`, `\protect\input` captions | `T2W_UAT_ARXIV_2610_32813=<extracted e-print>` |
| `amsart_paper.rs` | cites/refs in tables and captions, `\@startsection` redefinitions, `\subjclass`, rotated `\captionof` tables, `\makecell`, sums/minus/row spacing in math | `T2W_UAT_SCISSORS=<manuscript dir>` |

They check rendered figures when TeX + poppler are present and the graceful
path otherwise; `T2W_REQUIRE_TIKZ=1` makes missing tools an error.

## License

MIT © Yifan Yang. See [`LICENSE`](LICENSE).
