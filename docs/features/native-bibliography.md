# Native bibliography text from BibTeX output

The editable converter uses the formatted `.bbl` beside the main source.
The Rust reader in [bbl.rs](../../crates/tex2word-bib/src/bbl.rs) produces a
plain CSL `note` and, for the frontend, the corresponding inline markup.
Both come from the same normalized entry. The key, item order and natbib
short-author and year metadata remain separate from the printed text.

## Supported conventions

This fork extends the Python `bib/bbl.py` port for the conventions defined in
the `apsrev4-2.bst` output preamble. For example, this entry prints as
R. P. Feynman, Phys. Rev. **94**, 262 (1954).

```tex
\bibitem[{\citenamefont{Feynman}(1954)}]{feyn54}%
  \BibitemOpen
  \bibfield{author}{\bibfnamefont{R.~P.}\ \bibnamefont{Feynman},\ }%
  \href@noop{}{Phys.\ Rev.\ \textbf{94},\ 262 (1954)}\BibitemShut{NoStop}%
```

- Comments are removed before finding the bibliography and its entries.
  A comment consumes its newline and the next indentation. `\%` and percent
  escapes in braced URL arguments survive. A commented `\bibitem` or
  `\end{thebibliography}` cannot change the set of entries.
- `\BibitemOpen` is silent. A terminal `\BibitemShut{NoStop}` uses the
  normal final period. `\BibitemShut{Stop}` leaves the supplied ending
  alone, including an abbreviation or a question mark. These rules only
  match the control sequences. Literal words such as `Stop` remain printable.
- `\href@noop`, `\href` and `\Eprint` print the second argument, including
  any emphasis or bold within it. The first argument can contain a hidden
  target. The static entry displays the label once without adding a live link.
- `\bibfield` and `\bibinfo` print the value. Name wrappers retain their
  contents. `\noopsort` contributes no printed year, `\natexlab` retains
  the year suffix and `\translation` supplies square brackets.

## Limits and verification

The reader recognizes specific signatures and does not execute `.bst` code
or arbitrary TeX definitions. Unknown markers and incomplete wrappers are
left to the regular parser. The [frontend](../../crates/tex2word-frontend/src/parser/bibliography.rs)
keeps native styled runs only when the text agrees exactly with the plain
reference and the isolated parse has no warnings. Otherwise the conversion
report warns under `\bibliography` with the affected key and the entry stays
editable as plain text. This includes math that cannot be represented by
style-only runs. Inspect those entries when reviewing the converted document.

Run the regressions from the repository root.

```sh
cargo test --locked -p tex2word-bib --test native_bibliography
cargo test --locked -p tex2word-frontend --lib revtex_stop
```

For an end-to-end check, convert a project containing its generated `.bbl`
with `tex2word convert main.tex --mode editable -o result.docx --report report.json`.
Inspect `word/document.xml` inside the DOCX. Compare the sequence of bookmark
names and IDs in `Bibliography` paragraphs against the baseline. Join the
`w:t` nodes per paragraph to check punctuation and labels across run boundaries.
Check the corresponding `w:b` and `w:i` run properties and any warnings in
`report.json`. A literal percent in a title or URL is valid text.
