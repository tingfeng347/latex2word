# 2026-12-07 提交整理记录

本轮以原分支的 `cdf7a13` 为基点，把此前未提交的代码和本轮图注修复按职责与依赖顺序提交。下列提交均为本地提交。完整项目语料单独保存，运行产物和诊断日志由 `.gitignore` 排除。

| 提交 | 内容 |
| --- | --- |
| `0c9b927` | `chore(repo): exclude local evaluation artifacts` |
| `fa3e480` | `test(corpus): add frozen complete-project fixtures` |
| `c459eed` | `fix(io): decode declared LaTeX source encodings` |
| `3659874` | `fix(fidelity): restore compatible PDF rendering` |
| `4b90b7e` | `fix(review): validate endpoints and page comparisons` |
| `da16bb8` | `fix(latexwalker): parse static char primitive arguments` |
| `cd0f1b4` | `fix(frontend): preserve macro scopes and source declarations` |
| `82989c9` | `feat(ooxml): track native column state and symbol fonts` |
| `a18dd92` | `fix(math): preserve complete operators and editable symbol runs` |
| `12770df` | `fix(bib): preserve public bbl fields and extended dates` |
| `ef58280` | `feat(tikz): emit editable native paths and text groups` |
| `dc614bc` | `feat(conversion): preserve source-owned layout and class pages` |
| `4dd9d08` | `fix(roundtrip): reconcile native edits without reviving stale content` |
| `9f46984` | `feat(cli): expose layout and font conversion options` |
| `38069c0` | `test(goldens): report complete regression differences` |
| `6cfb55f` | `feat(validation): verify PDF layout and native document semantics` |
| `efc3938` | `feat(wps): export native PDFs with verified application settings` |
| `a6d1d37` | `feat(workbench): add complete-project conversion and local upload queue` |
| `ec5b7d2` | `fix(roundtrip): preserve formulas and formatting in native captions` |

最后的 `docs(project)` 提交收录使用指南、历史验证记录及[当前开发状态](development-status.md)。

转换核心的共享 IR 增加了枚举变体和字段，parser、DOCX 读取器、原生 writer、LaTeX writer 及管线需要同步采用这些类型，因此合在 `feat(conversion)` 中。核心和回读两个提交分别从暂存文件导出后通过全目标编译检查。

本轮图注修复独立为 `ec5b7d2`，便于单独查看和回退。此前改动未通过严格 golden 的地方照实保留，没有更新期望值、归一化规则、白名单或门槛来消除失败。普通测试、严格回归和真实 WPS 的证据边界见开发状态。

查看完整顺序：

~~~sh
git log --reverse --oneline cdf7a13..HEAD
~~~

## 后续原生公式和项目构建

在前轮文档提交 `49c1225` 之后，继续按缺陷和功能边界拆分：

| 提交 | 内容 |
| --- | --- |
| `fb0becb` | `fix(math): preserve native function names and arguments` |
| `7b6dcb9` | `fix(math): honor explicit script defaults and boolean properties` |
| `2cdb17e` | `fix(roundtrip): recover every active display math fragment` |
| `d7e2b6f` | `fix(math): retain every native delimiter argument` |
| `13434e1` | `fix(roundtrip): reject unsupported native math without losing content` |
| `9767170` | `feat(math): read native equation arrays bars and grouping boxes` |
| `51ae145` | `fix(math): retain sans and typewriter alphabets through native math` |
| `2aa5163` | `fix(roundtrip): preserve unedited legacy limit expressions` |
| `3227b5b` | `feat(pipeline): build reference indexes and glossaries to convergence` |

每个功能提交包含对应回归；构建支持与使用文档同批提交，最终验证和工作台版本记录单独收录到文档提交。全部为本地 Conventional Commits，未推送远端。具体通过／失败数量与未执行的 WPS GUI 验收见[开发状态](development-status.md)。

## 2026-12-07/08 原生属性与嵌套依赖

| 提交 | 内容 |
| --- | --- |
| `d0859ee` | `fix(math): keep left superscripts and subscripts in their correct slots` |
| `3737029` | `fix(math): preserve phantom visibility and independent box extents` |
| `2867a44` | `fix(latex): discover dependencies in nested content and frontmatter` |
| `572601c` | `fix(math): preserve native no-bar fraction types` |

三项均附独立回归，先复现具体错误再修复。固定发布版完成 23 个 CLI 用例；普通 Rust 1,141 项及 Python 261 项通过，严格 golden 仍有 7 个失败测试。WPS 八公式专项的显示检查通过，严格布局与搜索文字失败，另存未完成。结果按阶段记入[原生公式说明](native-math-readback.md)和开发状态，仍为本地提交，未推送。

`572601c` 另加 6 项分数类型回归和 2 个原生 DOCX 回读回归：普通横线分数、`noBar` 堆叠、二项式和零厚度 `genfrac` 保留结构；当前无法表达的线性／斜分数明确失败。
