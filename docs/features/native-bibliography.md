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

- The native converter (`parse_bbl_with_formatting`) removes comments before finding entries.
  The public plain CSL API (`parse_bbl`) keeps its historical entry boundaries
  for compatibility with callers that provide partial fragments.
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

## 根据本次参考 PDF 校准书目样式

完整项目的 native 路径会在导出前检查原生 `Bibliography` 段落。它按连续 24 个规范化字母或数字定位唯一条目，在同一页、同一栏附近的相邻行测量字号和基线距离。至少要匹配 5 条且覆盖半数书目，至少 3 条提供合计 5 对行距，并找到至少 3 对顺序相邻的条目，字号和行距还需分别达到 90% 和 80% 的一致性。段后间距还需要至少 5 对相邻条目，证据不足则保留默认值。同一条目的匹配行字号相差超过 0.5 磅时放弃校准。

该步骤仅调整内置书目样式的字号、最小行距和有依据的段后距。正文、公式、表格、书签及各条目内容保持不变。已有局部字号、间距或样式覆盖时跳过。`result.json` 的 `conversion_input.bibliography_layout` 记录决定、样本量和应用值，字号以半磅计，距离以 twip 计。`unadjusted_docx_sha256` 记录转换器原始输出，最终文件由转换阶段、WPS 回执及验收报告重新绑定。直接调用 Rust CLI 不读取对照 PDF。

匹配属于版式证据，无法保证每条参考文献都完整。字体差异、行内对象和文档重排仍会改变落页。可运行 `python -m unittest discover -s apps/latex2word -p test_native_bibliography.py` 验证有限样本、冲突字号及结构保留。
