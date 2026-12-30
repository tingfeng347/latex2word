# 当前验证状态

## 2026-12-30 当前主线回归

当前分支 `codex/tingfeng347-latex2word` 已合并 `flow-publishing-1215`。该分支提供只读的 ACM publication 证据提取和严格拒绝条件，不参与 DOCX 写入。使用包根目录和工作台依赖运行 Python 测试：

| 检查 | 本机结果 |
| --- | --- |
| Python 工作台全量回归 | 620 个测试通过，耗时约 187 秒。 |
| ACM publication 新增回归 | 5 个测试通过，覆盖元数据冲突、DOI 链接、字体、几何和文档不变性。 |
| Python 字节码编译 | `python -m compileall -q apps/latex2word` 通过。 |
| Rust workspace 全量回归 | `cargo fmt --all --check`、`cargo test --workspace --locked --no-fail-fast` 和 `cargo clippy --workspace --locked --all-targets -- -D warnings` 均通过。golden 套件中的此前 6 个失败在当前主线已全部通过。 |

这次回归没有重新进行 WPS 图形界面整篇排版验收。复杂论文的分页和版式结论仍以具体项目的 WPS 验收报告为准。

## 2026-12-14 代码整理回归

本机以 `3a53cf9` 为整理前的基线，按[架构文档](../ARCHITECTURE.md#local-workbench)中的入口运行测试。

| 检查 | 本机结果 |
| --- | --- |
| Python 3.12 工作台 | 288 个测试通过，其中 6 个为新增回归。覆盖运行脚本清单、批次快照、人工审阅、独立布局探针、流式哈希和写入失败清理。 |
| Rust 格式与静态检查 | `cargo fmt --all --check` 通过。Rust 1.82.0 和本机 stable 的工作区所有目标均通过 `clippy --locked -- -D warnings`。 |
| Rust 全量回归 | `cargo test --workspace --locked --no-fail-fast` 在整理前后均为 1,167 个通过、6 个失败、23 个忽略。失败集中在 `tex2word-goldens` 的 `convert`、`functions`、`parse`、`reverse` 和 `reverse_all`。去除线程编号后，6 段失败诊断相同。详见 [golden 基准说明](../../crates/tex2word-goldens/README.md)。 |
| 转换前后对照 | 固定 `SOURCE_DATE_EPOCH=315532800`，使用[完整项目](../../examples/complete-project)、[amsart 样例](../../crates/tex2word/tests/fixtures/amsart_paper)和[标题间距样例](../../crates/tex2word/tests/fixtures/source_heading_spacing.tex)。两版 CLI 输出的 DOCX、转换报告和反向生成的 TeX 均逐字节一致。 |

本次没有重新运行 WPS 图形界面导出和整篇排版验收。上述对照只覆盖列出的样例。

## 2026-12-10 原生公式和 WPS 导出

以下为当时的本机记录。

| 范围 | 观察结果 | 本机证据 |
| --- | --- | --- |
| 原生公式 | 有两侧操作数的关系符恢复数学间距，短样例经真实 WPS 导出检查，DOCX 保留原生 OMML。 | `output/formula-regression/` 的 `math-tests.log`、`rust-integration.log` 和 `probe-fixed-wps.json` |
| WPS PDF 文字 | 短样例的 U+FFFD 从 20 个降为 0，`sample2e` 从 22 个降为 0。原始与可搜索副本在 144 dpi 下逐像素一致。字符映射无法唯一确认时会保留原状。 | `output/formula-regression/` 的 `probe-*-wps*.pdf`、`probe-fixed-searchable.pdf`、`article-fixed-wps.pdf` 和 `article-fixed-searchable.pdf` |
| 完整项目 | [示例](../../examples/complete-project)的六个阶段均已完成。机器与最终验收均未通过。 | `output/formula-regression/pipeline-smoke/result/result.json` |

可供本地试用和转换评估。正式交付需用实际目标文档运行[完整验收](../features/project-pipeline.md#产物与验收状态)，并完成目标应用人工审阅。
