# Architecture and development

How tex2word (Rust) is put together and how to work on it. For the rules of
engagement (branching, commits, review), see [`CONTRIBUTING.md`](maintenance/CONTRIBUTING.md).

## Prerequisites

- Rust **1.82 or newer** (the workspace MSRV), via [rustup](https://rustup.rs).
- The first build may need network access to download the workspace crates.
  Once Cargo's cache is populated, the editable conversion path and its tests
  do not need network access or system libraries. The workspace also builds
  the optional fidelity/review crates; those add runtime requirements only
  when their commands are used (PDFium or macOS PDFKit for fixed-page modes,
  while visual review compares rendered pages locally).
- Optional: TeX Live + poppler for the TikZ/PDF figure paths (see
  [Acceptance tests](#acceptance-tests-and-external-tools)).
- To re-record goldens: a separate checkout of the Python reference
  and a Python 3.12 environment with `tex2word` installed without extras (see
  [Goldens](#goldens)).

```bash
cargo build --workspace --locked
cargo test --workspace --locked --no-fail-fast
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
```

## What this project is

The Rust engine derives from the Python `tex2word` reference through the
`rstex2word` port. This repository adds a local upload workbench and project
validation in `apps/latex2word/`, alongside Rust changes for document layout
and round trips. See the [golden baseline provenance](../crates/tex2word-goldens/README.md)
for the scope of Python compatibility.

That shapes how the code is written:

- **Python semantics are explicit.** `tex2word-ir` carries `pystr` (Unicode
  `isspace`/`isalpha`/`isdigit`, `int()`/`float()`/`round()`, `strip`, NFC),
  `re` (a Python-compatible regex engine, including `sub` templates),
  `json` (Python's `dumps`/`repr`/truthiness), `pyos` (`os.path`, text
  reading) and `dict` (insertion-ordered maps). Use them instead of Rust's
  near-equivalents whenever the Python code calls the Python version.
- **Strings are indexed by byte offsets**, never by character counts carried
  over from Python; convert where Python slices by code points.
- **Exceptions Python lets escape become `Result` errors** carrying the Python
  exception type and `str(exc)` (for example `ReadError`, `ValidateError`,
  `XmlError`, `MathError`). Exceptions Python catches are caught at the same
  place.
- **Third-party libraries are ported, not approximated.** `tex2word-latexwalker`
  is pylatexenc's walker and `latex2text`; `tex2word-ooxml` follows lxml's
  tree model and serializer, libxml2's parser (including its error messages
  and positions) and zlib 1.3's compressor for deterministic serialization.

## Pipeline

The workbench prepares each project, compiles the reference, converts it,
exports through the configured renderer, compares the results, and records
acceptance. The native path uses the Rust CLI and the conversion stages below.

```
LaTeX ─► preprocess ─► macros ─► latexwalker ─► parser ─► IR ─► crossref ─► DocumentWriter ─► DocxPackage ─► .docx
         (frontend)   (frontend)  (pylatexenc)  (frontend)       (ir)       (backend + math)   (backend + ooxml)

.docx ─► recover_ir (manifest) ─┐
      └► docx_reader ───────────┴─► reconcile_blocks ─► latex writer ─► LaTeX
```

`tex2word::pipeline::convert_source` is the port of `pipeline.py`;
`tex2word::roundtrip` is `roundtrip.py`.

## Local workbench

Run the Python suite from the repository root. The discovery root adds the
script directory to the import path and finds the `tests/` package.

```bash
uv sync --locked --python 3.12
uv run --locked python -m unittest discover -s apps/latex2word -v
```

Under [`apps/latex2word/`](../apps/latex2word), `project_server.py` queues jobs
and `project_pipeline.py` coordinates stages, provenance and acceptance. The
[`pipeline/`](../apps/latex2word/pipeline) modules own project snapshots and
entry-point selection (`project.py`), reference TeX builds (`reference.py`),
derived bibliography and layout inputs (`native_input.py`), subprocess
lifetimes and reproducible dates (`runtime.py`), and manual review against
frozen file identities (`review.py`). `run_files.py` provides file
identities and atomic JSON writes for the CLI, server and export tools.

## Crates

| crate | Python modules | notes |
|-------|----------------|-------|
| `tex2word-ir` | `ir.py`, `report.py`, `transforms/crossref.py` | plus the Python-semantics helpers above |
| `tex2word-ooxml` | lxml, libxml2, `zipfile`/zlib, `backend/ooxml.py` | `xml` (tree + serializer), `parse`, `zip`, `deflate`, `inflate`, `native_controls` (shared Word tags and geometry) |
| `tex2word-latexwalker` | pylatexenc `latexwalker`, `macrospec`, `latex2text` | spec tables generated from pylatexenc |
| `tex2word-math` | `mathml/latex_math.py`, `omml.py`, `symbols.py`, `cascade.py`, `imagemath.py`, `omml_reader.py` | |
| `tex2word-bib` | `bib/bibtex.py`, `bbl.py`, `render.py` | |
| `tex2word-frontend` | `frontend/*` | `preprocess`, `macros`, `colors`, `siunitx`, `algorithms`, `parser` (including `parser/thuthesis/` for class-specific rules), `latexml`, `docx_reader` |
| `tex2word-backend` | `backend/*`, `templates/*`, `bib/zotero.py` | `document.rs` coordinates the writer, `document/` handles pagination, headings, tables, figures, code images and class pages. Other modules include `fields`, `package`, `reference`, `templates`, `tikz`, `images`, `raster` |
| `tex2word-latex` | `backend/latex_writer.py` | |
| `tex2word-validate` | `validate.py` | |
| `tex2word-fidelity` | — | fixed-page DOCX export, PDF adapters and source mapping |
| `tex2word-vision` | — | deterministic image comparison of rendered pages |
| `tex2word` | `pipeline.py`, `roundtrip.py`, `benchmark.py` | the public API, plus a `difflib` port |
| `tex2word-cli` | `cli.py` | argparse-compatible parsing and help text |
| `tex2word-goldens` | — | parity tests (not published) |

## Goldens

`crates/tex2word-goldens/goldens/` holds what the Python reference produced:

- `cases/<id>/` — every call the Python test suite made to a public API
  (`convert_source`, `parse_document`, `read_docx`, `to_latex`,
  `validate_docx`, …): `case.json` is the input, `out.json` Python's result.
  Binary inputs and outputs live content-addressed in `blobs/`.
- `*.jsonl` — targeted recordings: walker trees, `latex2text`, regex
  behavior, preprocessing stages, function-level results (`fn.jsonl`), XML
  round-trips and malformed-XML errors, zlib output, the reverse path over all
  recorded conversions, and the report helpers.

The tests in `crates/tex2word-goldens/tests/` replay these recordings and
report mismatches. Some suites aggregate results across many cases and limit
the number of examples printed.

To re-record, activate the Python reference environment and start in this
repository. Replace `/path/to/python/reference` with the reference checkout.
The function recorder reads `tests/` relative to its working directory.

```bash
export LATEX2WORD_ROOT="$PWD"
(
  cd /path/to/python/reference &&
  PYTHONPATH="$LATEX2WORD_ROOT/tools/golden" \
    GOLDEN_OUT="$LATEX2WORD_ROOT/crates/tex2word-goldens/goldens" \
    python -m pytest -p capture_plugin -q &&
  python "$LATEX2WORD_ROOT/tools/golden/gen_fn_goldens.py"
)
python tools/golden/gen_walker_goldens.py
SOURCE_DATE_EPOCH=1767312000 python tools/golden/gen_reverse_goldens.py
python tools/golden/gen_report_goldens.py
python tools/golden/gen_xml_goldens.py
python tools/golden/gen_xmlerr_goldens.py
python tools/golden/gen_deflate_goldens.py
```

Some Rust sources are generated from the reference and must be regenerated,
not edited: `latex2text_specs.rs`, `symbols.rs`, `unicode_norm.rs`, the
Unicode tables and the backend data (`gen_latex2text_specs.py`,
`gen_math_tables.py`, `gen_unicode_norm.py`, `gen_walker_tables.py`,
`gen_backend_data.py`).

Recordings freeze the clock: `\today` is January 2, 2026 and
`SOURCE_DATE_EPOCH=1767312000`; the tests set the same values.

## Acceptance tests and external tools

`crates/tex2word/tests/tikz_paper.rs` converts `tests/fixtures/tikz_paper`, a
synthetic paper with the constructs of TikZ-heavy arXiv papers. It always
runs; with a TeX engine and `pdftoppm` on `PATH` it also checks that every
figure renders (CI's `tikz` job installs them and sets `T2W_REQUIRE_TIKZ=1`
so missing tools fail the job). Set `T2W_UAT_ARXIV_2610_32813` to an
extracted copy of arXiv:2610.32813 to run the same checks on the real paper;
its license does not allow keeping it in the repository.

The golden tests set `TEX2WORD_NO_EXTERNAL_TOOLS=1`, so they never depend on
the tools installed on the machine. `TEX2WORD_TIKZ_DEBUG=1` keeps each TikZ
compile directory and prints the engine log.

## Changing behavior

1. For compatibility changes, confirm the behavior against the Python reference.
2. For fork-specific behavior, update the relevant feature guide and test the intended behavior.
3. Run the affected tests and the workspace regression suite. Review each changed golden expectation against the intended change.

## Conventions

- **Dependencies need a reason.** Keep the core conversion path deterministic
  and small. New crates or native/runtime dependencies require a design note,
  documentation of their build/runtime impact, and focused tests. The existing
  fidelity and image crates are deliberately isolated from the ordinary
  editable conversion pipeline.
- **Deterministic output.** The same input and `SOURCE_DATE_EPOCH` give the
  same `.docx` bytes for the same build and conversion environment.
- **Never abort on unsupported input** where Python doesn't: degrade and log
  to the `ConversionReport`.
- **clippy- and rustfmt-clean** before every commit.
