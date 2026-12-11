# 修复第六轮结果（2026-11-29）

本轮围绕“上传完整 LaTeX 项目后一键可靠转换”继续实现并验收，冻结了三份此前未进入既有 manifest 的项目：`thuthesis-example`、`abntex2-technical-report`、`bxjscls-manual`。冻结清单 SHA-256 为 `e83b51f1a112b9e85f310edc1e87e9b88f81e4b5a940dccf2b7dbb6891c57549`，首次评估分母固定为 3。准备阶段共 327 个文件、20,428,828 bytes；输入树和原始来源核验记录见 [holdout-v5 manifest](../corpus/holdout-v5/manifest.json) 与 [准备报告](../output/local-product/repair-cycle-6/new-holdout-preparation/report.md)。

本轮代码修复包括：

- CAS 前置元数据：消费作者尾随 `O{}`、区分标题模式、过滤空 keywords/fntext/highlights，并对命名 `\cortext`/`\fntext` 做前置标记预扫描；`cas_frontmatter` 7/7、`author_macros` 4/4、`title_frontmatter` 4/4 通过。
- `subequations` IR 与 DOCX 编号：父公式和子公式标签可解析，普通 `\ref` 输出裸公式编号，`\eqref` 保留括号；定向测试 `subequations` 1/1、`crossref_target_ownership` 2/2 通过。
- `resolved_layout` 与多栏区域：完整 17 个布局测试通过；旧 IEEE 探针证明最终连续 section 属性可将参考布局从 2 页压到 1 页，但该探针不是正式 converter 结果。
- 空列表的 numbering XML 保持原模板字节，避免无列表文档产生无关差异；包含列表的 Unicode 项目符号和独立列表编号仍属于新的输出契约，旧 goldens 需要单独更新。

## 新三例首次完整流水线

运行目录：[holdout-v5-native-wps-001](../output/local-product/repair-cycle-6/holdout-v5-native-wps-001)。转换器、目标应用和回执均使用本机 macOS WPS；三例都完成了 DOCX 转换和真实 WPS PDF 导出。严格机器验收为 **0/3**：

| 项目 | 参考编译 | 转换 | WPS 导出 | 差异检查 | 结论 |
| --- | --- | --- | --- | --- | --- |
| `thuthesis-example` | 失败：附录书目/引用未解析；参考 PDF 仍保留 | 完成，DOCX 生成 | 完成，15 页 | 跳过（参考阶段失败） | 未通过 |
| `abntex2-technical-report` | 失败：`NBR14724:2005` 引用未解析 | 完成，DOCX 生成 | 完成，16 页 | 跳过（参考阶段失败） | 未通过 |
| `bxjscls-manual` | 成功，28 页 | 完成 | 完成，29 页 | 执行但未通过页数/差异门槛 | 未通过 |

前两例的失败不是被后续 DOCX 覆盖：runner 保留了 reference failure、日志和转换产物，未把“可打开的 DOCX”记为可靠成功。三例的 DOCX 均通过 ZIP/结构指标检查；例如 `bxjscls-manual` 含 190 个 OMML 公式、1 个原生表格、0 个文本框。完整阶段状态和错误见各例 `result.json` 与批次 `batch-report.json`。

## CUA/WPS 目视验收

使用新的短 CUA 上下文读取真实 WPS 窗口并滚动检查首屏与后续页面。当前窗口中观察到的旧 IEEE 回归文档仍有明显分页留白，并在正文中出现 `\CLASSOPTIONcaption...` 一类命令残留；这证明 WPS 打开/导出成功不能替代内容验收。该截图来自真实 WPS 观察，不计真人语义审阅，也不覆盖本轮三例的机器结果。

本轮真实目标应用仅验证 macOS WPS 12.1.29697（build 29697），没有 Microsoft Word 或其他平台的证据。

## 当前判断

第六轮尚未达到“完全能使用”或“任意完整 LaTeX 项目可靠转换”的标准。当前可以使用的是：可信本地目录/ZIP 上传、主文件识别、参考构建、语义 DOCX 生成、真实 WPS 导出、差异检查、冻结语料统计和可诊断失败结果。当前不能承诺：三例首次盲测通过、任意宏包/文档类无降级、Microsoft Word 等价表现，或完整源对象丢失率为零。

后续应继续按冻结输入和独立新语料处理具体失败，保留失败分母和人工未知值；不能把本轮单例的结构通过、WPS 导出成功或局部回归测试改写为通用可靠性证明。
