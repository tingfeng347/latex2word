# 当前验证状态

最近一次本机验证于 2026-12-10 运行，覆盖原生公式、WPS PDF 文字提取和完整项目流水线。

| 范围 | 观察结果 | 本机证据 |
| --- | --- | --- |
| 原生公式 | 有两侧操作数的关系符恢复数学间距，短样例经真实 WPS 导出检查，DOCX 保留原生 OMML。 | `output/formula-regression/` 的 `math-tests.log`、`rust-integration.log` 和 `probe-fixed-wps.json` |
| WPS PDF 文字 | 短样例的 U+FFFD 从 20 个降为 0，`sample2e` 从 22 个降为 0。原始与可搜索副本在 144 dpi 下逐像素一致。字符映射无法唯一确认时会保留原状。 | `output/formula-regression/` 的 `probe-*-wps*.pdf`、`probe-fixed-searchable.pdf`、`article-fixed-wps.pdf` 和 `article-fixed-searchable.pdf` |
| 完整项目 | [示例](../../examples/complete-project)的六个阶段均已完成。机器与最终验收均未通过。 | `output/formula-regression/pipeline-smoke/result/result.json` |
| 全量回归 | 迁移后的 Rust 全量回归曾被旧路径构建缓存中断。受影响用例重新编译后单独通过，完整工作区和严格 golden 仍待复核。 | `output/formula-regression/workspace-tests.log`、[golden 基准说明](../../crates/tex2word-goldens/README.md) |

可供本地试用和转换评估。正式交付需用实际目标文档运行[完整验收](../features/project-pipeline.md#产物与验收状态)，并完成目标应用人工审阅。
