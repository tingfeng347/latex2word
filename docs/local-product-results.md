# 完整项目上传工作台：实现与实测（2026-11-28）

本轮已实现可运行的本地上传入口和自动验收链路；**通用可靠转换尚未达标**。新冻结三例首次批次的严格机器验收为 0/3，不能用开发样例、单项回归或固定布局模式替代这个结果。

## 实际入口与代码

本机服务入口为 <http://127.0.0.1:8765>，启动和依赖说明见[本地工作台](local-product.md)。工作台接收完整项目 ZIP，保存目录关系，支持主文件与引擎选择，按队列串行执行六阶段，并提供 DOCX、参考 PDF、WPS PDF、差异报告和日志下载。服务仅面向可信本地项目。

实现来源：[HTTP 服务与持久队列](../scripts/project_server.py)、[上传页面](../scripts/project_web/index.html)、[页面状态与下载](../scripts/project_web/app.js)、[完整项目流水线](../scripts/project_pipeline.py)、[真实 WPS 导出](../scripts/export_wps_pdf.py)、[差异检查](../scripts/verify_pdf_replica.py)、[保守指标](../scripts/blind_metrics.py)。

本轮修复了混合列表编号和 Unicode 项目符号、声明过的旧编码和章节继承、部分宏实现代码泄漏及标题解析，以及书目简化导致备注静默丢失的问题。书目采用本次成功参考构建的传统 BibTeX .bbl，仅注入独立派生项目，并记录来源、SHA、排除项和原树不变检查；若转换器未确认使用，则明确判失败。这个结果归属于完整流水线，不能称作裸 .tex 转换器独立完成。

## 真实 CUA 验收

通过新上下文 computer use 任务实际操作了浏览器文件选择器、上传页面、下载面板和 WPS。此次 CUA 是 Agent 观察，不是人类语义审阅。

- 开发正控作业 eff12bf30d9a48c1b027fe05354596ce：六阶段均执行完成；四项下载文件的 SHA 与正式产物一致。WPS 第二页可见 Test Example 及完整 synthetic note。参考 1 页，WPS 导出 2 页，机器验收仍为 false；缺失字体提示和表格列挤贴仍存在。
- 负控作业 2d66444da68a4b6899550964dfa9b2d7：显式指定 missing.tex，预检在 0.009 秒失败，错误为 main must be a .tex file inside project；后五阶段全部跳过，WPS 未运行。
- 观察的是流水线打开的候选临时 DOCX，未确认下载副本重新打开；这一区别保留在记录中。

来源：[CUA 原始记录与哈希](../output/local-product/CUA/second-run-observation.json)、[CUA 说明](../output/local-product/CUA/second-run-observation.md)、[WPS 第二页截图](../output/local-product/CUA/second-run-04-wps-second-page.jpg)、[负控 AX 记录](../output/local-product/CUA/second-run-negative-result-ax.txt)、[正控正式结果](../output/local-product/jobs/eff12bf30d9a48c1b027fe05354596ce/run/result/result.json)。

首轮开发正控及其书目缺失证据保留于旧作业目录，没有用修后结果覆盖：[首轮记录](../output/local-product/CUA/first-run-observation.json)。两次正控均不计盲测或一般成功率。

## 新三例首次批次

[冻结清单](../corpus/holdout-v2/manifest.json)在转换前固定了三个本轮未用于修复的项目和全部输入哈希。采用固定候选顺序，没有依据转换结果删换样本；共 42 文件、2,678,458 字节。选择时读过源码，公开示例在模型或维护者历史上是否出现过不确定，故不声称绝对未见。

[完整批次报告](../output/holdout-v2/native-first-20261128/batch-report.json)中 complete=true、planned_documents=3、documents_total=3，三例暴露记录均为冻结后首次有记录。严格机器验收 0/3，最终通过 0/3，三例均因机器检查失败而为 false；没有真人审阅。

| 新项目 | 参考编译 | 转换阶段 | 真实 WPS 导出 | 机器验收 | 具体阻塞 |
| --- | --- | --- | --- | --- | --- |
| ACM sigconf | 成功，6 页 | 失败 | 跳过 | 未通过 | 转换器未确认使用注入的参考书目；保留诊断产物，未把它算成成功转换 |
| REVTeX APS sample | 失败 | 完成 | 完成，14 页 | 未通过 | pdflatex 在源第 485 行缺少 fig_1-eps-converted-to.pdf；当前关闭 shell escape，没有自动补 EPS 构建步骤；无参考真值可比较 |
| Tufte handout | 成功，5 页 | 完成 | 完成，7 页 | 未通过 | 布局、文字与语义降级门槛未通过；mean ink F1 为 0.220625 |

来源：[ACM 结果](../output/holdout-v2/native-first-20261128/acmart-sigconf/result.json)、[REVTeX 结果](../output/holdout-v2/native-first-20261128/revtex-apssamp/result.json)、[REVTeX 编译日志](../output/holdout-v2/native-first-20261128/revtex-apssamp/reference-build/pass-1.log)、[Tufte 结果](../output/holdout-v2/native-first-20261128/tufte-handout/result.json)。

### 缺失、降级与修复指标

| 指标 | 本次观测 | 解释边界 |
| --- | --- | --- |
| 已识别公式回退 | 有效指标覆盖 2/3 文档；80 个已识别公式中 78 OMML、0 图片、2 raw，回退 2.5% | ACM 没有正式有效指标，不能当零回退；分母不涵盖未解析源对象 |
| 已报告降级 | REVTeX 42 条 warning，Tufte 45 条 warning | 条目不是互不重复的丢失对象，也不是完整降级 oracle |
| 字符诊断 | 仅 Tufte 1/3 文档有参考与有效指标；缺 1,171、多 137，参考字符缺额诊断为 15.05% | 归一化字符多重集指标；不是源对象丢失率，也不证明阅读顺序或可见字形缺失 |
| 完整源对象丢失率 | unknown | 尚无完整源对象对应 oracle |
| 未报告降级 | unknown | 报告无错误不能证明内容完整；开发正控的书目问题已经展示过这一风险 |
| 人类审阅覆盖 | 0/3 | CUA 和 Agent 评估不计真人审阅 |
| 人工修复率与工时 | unknown / null | 未观察到真人修复；0–100% 仅为未知值的全样本上下界，不能当作测得修复率 |

来源：[批次 aggregate](../output/holdout-v2/native-first-20261128/batch-report.json)、[REVTeX 指标](../output/holdout-v2/native-first-20261128/revtex-apssamp/metrics.json)、[Tufte 指标](../output/holdout-v2/native-first-20261128/tufte-handout/metrics.json)。

离线目视检查覆盖 Tufte 全部参考/候选页面的缩略总览，并放大对照参考第 3 页与候选第 5 页。候选页上本应显示为代码示例的内容错误出现 textbackslash 和 Verb 指令包装；Length 列只见 inches 而无对应数值，图号也有偏差。不能仅因 LaTeX 命令出现在这个教学模板中就断言泄漏，因为参考本身也包含代码示例。来源：[全页总览](../output/local-product/visual-review/holdout-tufte-contact.jpg)、[参考第 3 页](../output/holdout-v2/native-first-20261128/tufte-handout/comparison/reference/page-3.png)、[候选第 5 页](../output/holdout-v2/native-first-20261128/tufte-handout/comparison/candidate/page-5.png)。

随后使用新上下文 CUA 从 Finder 按确切路径打开同一份 Tufte DOCX，在真实 WPS 第 5/7 页再次确认指令包装错显、Length 列五行只有 inches 而无数值、图号偏差，以及缺失字体提示。WPS 辅助功能树未暴露正文，这些正文结论来自截图目视；输入 DOCX 前后 SHA 相同，未保存或修改文档。此次仍为 Agent 抽查，不计真人审阅。来源：[CUA 原始观察](../output/local-product/CUA/holdout-tufte-20261128-review.json)、[真实 WPS 页面截图](../output/local-product/CUA/holdout-tufte-20261128-wps-page5.jpg)、[AX 记录](../output/local-product/CUA/holdout-tufte-20261128-ax.txt)。

输入来源的限制完整保留于[语料说明](../corpus/holdout-v2/README.md)：REVTeX 安装版四幅 EPS 为极小 Test Figure 占位资源；Tufte 安装包缺独立完整 Apache-2.0 文本，只冻结原 README 许可声明。没有把随附旧 PDF 当作本次参考编译真值。

## 旧六例复测（不计新盲测）

[本次复测报告](../output/blind-v1/native-retest-20261128/batch-report.json)已完整结束：complete=true、planned_documents=documents_total=6，六例暴露资格全部为 retest。六例均完成参考编译、DOCX 转换、真实 WPS 导出、验证执行及指标生成，但严格机器验收和最终通过均为 0/6。verify 阶段的 passed 表示验证器正常执行，不能解释为其内部质量检查通过。

| 旧样例 | 参考页 / WPS 页 | OMML / raw | warning | 机器验收 |
| --- | --- | --- | --- | --- |
| article-sample2e | 3 / 3 | 5 / 0 | 1 | 未通过 |
| report-glossaries-noidx | 6 / 2 | 10 / 0 | 16 | 未通过 |
| book-koma-remarkbox | 10 / 1 | 0 / 0 | 19 | 未通过 |
| beamer-conference-talk | 31 / 8 | 45 / 1 | 41 | 未通过 |
| ieee-bare-conf | 1 / 1 | 0 / 0 | 1 | 未通过 |
| chinese-tabular2 | 13 / 9 | 11 / 0 | 168 | 未通过 |

六例有效报告共识别 72 个公式，71 OMML、0 图片、1 raw，已识别公式回退率为 1/72（1.39%）。这不能直接与旧首轮的 5/21 作同分母改善比较：旧首轮 Beamer 转换失败，修复也改变了成功解析的公式数量。六例均无人审，修复率、工时未知。

Beamer 旧编码阻塞已解除，现已完成实际导出，但 31→8 页、回退与警告仍使其未通过。中文样例仍为 0 个原生表格；glossary 和 KOMA 自定义环境也仍存在内容/结构问题。因此局部宏修复、原生对象增加与流程完成均不能替代最终可靠性证据。

来源：[六例全量结果和汇总](../output/blind-v1/native-retest-20261128/batch-report.json)、[Beamer 结果](../output/blind-v1/native-retest-20261128/beamer-conference-talk/result.json)、[中文指标](../output/blind-v1/native-retest-20261128/chinese-tabular2/metrics.json)、[首轮历史报告](blind-v1-results.md)。旧首轮产物目录保持原样，本次复测写入独立新目录。

## 测试与复现身份

- Rust 相关五个包共 37 个 test-result suites：221 passed、0 failed、1 ignored；这不是全 workspace 测试数。
- Python 脚本完整回归：84 passed，包括真实 TeX/BibTeX 回归、HTTP 上传队列/下载和停止时子进程清理。
- 最终措辞更正后 py_compile 与 git diff --check 通过。单项测试通过不等于通用转换通过。

来源：[测试汇总与日志哈希](../output/local-product/test-summary.json)、[Rust 原始日志](../output/local-product/rust-tests.log)、[Python 原始日志](../output/local-product/python-tests.log)、[书目修复记录](../output/local-product/bibliography-regression-record-20261128.json)。书目子任务记录中的 runner SHA 早于最终 provenance 范围措辞更正，最终版本以冻结清单为准。

执行前保存了[工具冻结清单](../output/local-product/frozen-tooling-20261128/manifest.json)、转换器副本、19 个工具文件的哈希、dirty source archive 和 tracked diff。转换器 SHA-256 为 eb3fe20e710a5a98e4a9d9548546765e1b42220cbab937dc3adc6b8b97e13b02，源码快照 SHA-256 为 ce1c8e0846ac2be6c27396932365d9e91dfca731bf767ae81c98d53cc47542bc。运行期间 runner 会检查受评工具漂移。

运行后[完整性核验](../output/local-product/final-integrity.json)确认 19 个受评工具文件及源码快照内 3,693 个执行源文件均无漂移，两批转换器身份一致，九例原始与暂存输入均匹配冻结清单。此后仅整理报告和证据名称，未重新运行或覆盖首次结果。

本次实际导出环境仅为 macOS WPS 12.1.29697 / build 29697，不能外推为 Microsoft Word 或跨平台验证。来源：[首次批次 provenance](../output/holdout-v2/native-first-20261128/run-provenance.json)、[Tufte 目标应用回执](../output/holdout-v2/native-first-20261128/tufte-handout/renderer-report.json)。

独立口径核查另见[measurement-audit.md](../output/local-product/measurement-audit.md)。产品支持边界与尚缺能力见[产品目标](product-goal.md)。

## 后续修复复测

第二轮内容修复、冻结版本和三例正式原生复测见[第二轮结果](repair-cycle-2-results.md)。本页以上数字保留为先前运行的历史记录；新三例复测不再计为未见盲测。

第三轮已求值布局接入、旧三例回归及另三例固定输入的首次有记录评估见[第三轮结果](repair-cycle-3-results.md)。旧三例与新三例分别为 0/3 严格验收；新三例的参考编译失败仍保留在分母，不能把已生成、可打开的 DOCX 当作可靠转换完成。该页使用独立冻结版本、批次目录和证据，不覆盖本页历史数字。

后续[第五轮结果](repair-cycle-5-results.md)另行记录了图注、引用和 WPS 单文件预览导出的修复，以及旧三例回归、新两例首次有记录评估。两组均完成实际导出，但严格验收仍为 0/3、0/2；本页历史数据保持原样。

第六轮冻结了 `holdout-v5` 三例并完成新的 CAS 前置元数据、`subequations`、布局采集和空列表 numbering 修复；三例均完成真实 WPS 导出，但严格机器验收为 0/3。前两例参考构建存在未解析引用/附录书目警告，第三例参考 28 页而 WPS 候选 29 页。完整记录见[第六轮结果](repair-cycle-6-results.md)。
