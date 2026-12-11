# Blind corpus v1：原始输入与冻结边界

本批语料从本机 TeX Live 2026 的官方发行文件中选择，冻结于 `2026-11-28T08:46:39.797483Z`。机器可读清单为 [`corpus/blind-v1/manifest.json`](../corpus/blind-v1/manifest.json)，包含 6 个项目、6 种实际文档类、21 个文件、316,105 字节。每个文件均已与清单记录的安装源文件逐字节复核，源码未改名、未转码、未按转换器能力删改。

这里的“盲测”是当前修复轮次的输入隔离约定：这些原始输入未用于本轮已知修复，选择阶段只读取原始源码、许可和依赖。它不表示模型、维护者或过去会话在历史上绝对没有见过这些官方示例。清单明确设置 `absolute_unseen_claim: false`；不能把这批公开示例宣传为已证明的绝对历史未见集。

## 冻结案例

| ID | 实际文档类 | 主文件 | 引擎 | 主要覆盖 | 安装包版本 / TL revision |
| --- | --- | --- | --- | --- | --- |
| `article-sample2e` | `article` | `sample2e.tex` | `pdflatex` | 标题、章节、脚注、行内/陈列数学、嵌套列表、引文 | LaTeX release 2025-11-01 / 76924；示例自述 2004-08-12 |
| `report-glossaries-noidx` | `report` | `sample-noidxapp.tex` | `pdflatex` | 章、数学符号、方程、多个术语表、交叉引用、多栏索引 | glossaries 5.0 / 78288 |
| `book-koma-remarkbox` | `book` | `book-remarkbox-patch-en.tex` | `pdflatex` | 章、目录、插图目录、自定义浮动体、按章编号 | KOMA-Script 3.49.2 / 77575 |
| `beamer-conference-talk` | `beamer` | `beamerexample-conference-talk.tex` | `pdflatex` | 幻灯片、叠层、区块、列表、数学符号、内嵌 TikZ | beamer 3.77 / 78101 |
| `ieee-bare-conf` | `IEEEtran` | `bare_conf.tex` | `pdflatex` | 双栏会议模板、摘要、标题元数据、章节、文献环境 | IEEEtran 1.8b / 59672 |
| `chinese-tabular2` | `ctexart` | `tabular2-sample.tex` | `xelatex` | 中文、表格、命名行列、CSV/JSON 输入、脚注、expl3 | tabular2 0.4 / 78431 |

各 `project_path` 相对仓库根，`main` 相对该项目目录。所有 `reference_pdf` 为 `null`：本次没有把发行版预编译 PDF 当成同一环境的真值，也没有在冻结前试编译或转换。参考 PDF 由统一运行器在隔离副本中生成。

## 来源和许可

来源根目录为 `/usr/local/texlive/2026/texmf-dist`。版本与归属的安装侧证据为 `/usr/local/texlive/2026/tlpkg/texlive.tlpdb`；其中各包的 revision、catalogue-version、catalogue-license 均为本机快照，不声称是网站当前最新版。

| 案例 | 主文件的安装相对路径 | 许可证据（冻结项目内的原始副本） | 官方发布页 |
| --- | --- | --- | --- |
| article | `tex/latex/base/sample2e.tex` | `README.md:80–85`、`legal.txt:25–38`、`manifest.txt:27`：LPPL 1.3c+，manifest 列出该示例 | <https://ctan.org/pkg/latex-base> |
| report | `doc/latex/glossaries/samples/sample-noidxapp.tex` | `sample-noidxapp.tex:1`：文件自行声明 public domain | <https://ctan.org/pkg/glossaries> |
| book | `doc/latex/koma-script/examples/book-remarkbox-patch-en.tex` | `README.md:1–4`：包整体 LPPL 1.3c；保留 `lppl.txt` | <https://ctan.org/pkg/koma-script> |
| beamer | `doc/latex/beamer/examples/a-conference-talk/beamerexample-conference-talk.tex` | 主文件 `1–8`；`LICENSE.md:7–31`；`licenses/manifest-documentation.txt:47–52` 精确列出该示例。此次采用共同明确允许的 LPPL 1.3c+ 选项 | <https://ctan.org/pkg/beamer> |
| IEEE | `doc/latex/ieeetran/bare_conf.tex` | `bare_conf.tex:34–41`：LPPL 1.3，并要求保留署名、修改应另名 | <https://ctan.org/pkg/ieeetran> |
| 中文 | `doc/latex/tabular2/tabular2-sample.tex` | `README.md:14–54`：LPPL 1.3c+，明确逐名列出 sample 与 sty | <https://ctan.org/pkg/tabular2> |

完整安装绝对路径及每个冻结文件的原始路径映射均保存在 manifest 的 `source` 内。更细的候选取舍与未纳入项目见 [`tmp/blind-corpus-source-research.md`](../tmp/blind-corpus-source-research.md)。上述许可记录是来源证据摘记，不能据此覆盖仓库自身的许可文件。

## 依赖与原样保留事项

六个主文件都具有完整的 `begin{document}` / `end{document}`。静态去除未转义 `%` 后检查，均没有活跃的 `input`、`include`、`includegraphics` 或 `bibliography` 外部输入；直接 `documentclass` / `usepackage` 依赖均已通过 `kpsewhich` 解析。本次未编译，所以这只能证明直接依赖可解析，不能证明全部传递依赖、字体及引擎执行成功。

- 中文案例额外固定了同一发行版原始 `tabular2.sty`，没有为迎合引擎改变宏接口。其余系统类、包、字体属于 TeX Live/本机执行环境，没有把整个发行版纳入项目文件树。`ctexart`、`tabular2`、`paralist`、`hyperref`、`todo` 均能在该安装中解析。
- `sample-noidxapp.tex:2–4` 的作者指令是 `pdflatex` 两次；文件使用 `makenoidxglossaries`，不依赖外部 makeglossaries/xindy 阶段。
- `tabular2` 的 `README.md:75–82` 明确给出 `xelatex tabular2-sample.tex` 两次。
- beamer 原文是 Latin-1，含 `inputenc[latin1]` 声明，按原字节冻结。不能在转换前静默转成 UTF-8，编码不支持应作为显式失败记录。主文件 `15–18` 告知作者：这是完整示例，制作自己的 talk 应使用 solutions 模板。
- IEEE 模板保留其原始占位文字。中文文档保留 `date{today}` 和原始 todo 标记，所以执行日期本身可能改变参考 PDF。
- book 使用原始 `blindtext` 和 `rule` 调用；这些不是本轮人工补出的内容，也没有外部图片缺失。

## 哈希与暴露记录

每个文件记录相对项目目录的 POSIX `path`、字节 `size` 和 SHA-256。树哈希按 `path` 升序排列后，对以下字节串做 SHA-256：

```text
UTF8(path) + 0x00 + ASCII(sha256) + 0x0A
```

逐文件条目直接拼接，没有 JSON 编码、空格填充、目录前缀或额外末尾内容。独立复核使用分别写入 `bytes([0])` 和 `bytes([10])` 的实现，与 manifest 哈希全部一致；同时核对实际文件集合，防止漏记或多记文件。

`manifest.json` 和项目树是冻结输入。参考编译和转换应在隔离副本执行，不将 `.aux`、`.log`、PDF 或中间文件写回这些项目。首次实际转换由 `corpus/exposure-ledger.json` 另记案例树哈希、转换器提交和运行时间；同一输入后续运行标为 retest。若某案例被用于后续诊断/修复，应在暴露账本中另记，不能继续声称该案例仍是本轮首次盲测。
