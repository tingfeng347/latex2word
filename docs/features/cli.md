# Rust CLI and library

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
tex2word review pdf-pages/ word-pages/ -o review.json
tex2word review paper.pdf wps-export.pdf -o review.json
tex2word render --command 'your-render-wrapper {input} {output}' input.docx output.pdf
```

Run `tex2word convert --help` for every option. Setting `SOURCE_DATE_EPOCH`
makes the output fully reproducible.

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

### ACM sigconf classification terms

In this fork, `acmart` with `sigconf` or `format=sigconf` renders explicit
`\ccsdesc[weight]{Category~Term}` declarations at the first `\maketitle`.
An unnumbered **CCS Concepts** heading and an editable Word paragraph follow
the abstract and precede the keywords. Categories appear in first-seen order.
Repeated terms stay visible, with bold type for weights of 500 or more,
italics for 300–499 and regular type by default. `\settopmatter{printccs=false}`
suppresses the section. `CCSXML` alone supplies no visible text.

`to-latex` preserves edits as a heading and formatted prose. It does not
reconstruct classification IDs, weights or `\ccsdesc` commands.

### ACM sigconf citation labels

With `ACM-Reference-Format` and a single formatted BibTeX `.bbl`, the default
`sigconf` path uses bracketed numbers in bibliography order. Author/year
metadata in natbib entries is retained for named citations. A citation-mode
override, a custom label, a separate bibliography scope or a CSL request
leaves style selection to the existing resolver. The default numeric path
sorts resolved numbers and collapses runs of at least three consecutive
numbers into ranges. Original citation keys remain in source order for
LaTeX readback. Unresolved groups retain their previous rendering.

## Experimental fixed-page modes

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
