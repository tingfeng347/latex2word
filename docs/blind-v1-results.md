# blind-v1 原生转换首轮结果

**结论：当前项目没有达到“上传完整 LaTeX 项目后一键可靠转换”的产品目标。** 2026-11-28 完成的这轮六例测试中，5 例生成 DOCX 并通过真实 macOS WPS 导出，1 例转换失败；严格机器验收为 **0/6**。能够生成文件和跑完评测，不等于内容、布局或语义正确。

来源：[完整批次结果](../output/blind-v1/native-first-20261128/batch-report.json)、[运行版本与环境](../output/blind-v1/native-first-20261128/run-provenance.json)、[产品目标](product-goal.md)。本报告保留失败、未知项和评测干扰因素，不以旧 DeTikZify 单篇固定布局结果代替本轮证据。

后续实现、CUA 及独立目录中的旧六例复测见[2026-11-28 实现与实测](local-product-results.md)。本文以下仍为原始首轮记录；这些样本首轮后已用于修复，此后运行仅计复测。

## 测试范围与身份

- 模式：native，未用 pdf-layout 回退救场，未在批次内修引擎或修改验收阈值。
- 输入：article、report、book、beamer、IEEEtran、ctexart 六类官方原始示例/模板，共 21 个文件、316,105 字节；逐文件和输入树 SHA 已在转换前冻结并在暂存后复核。
- 六例均为本轮冻结后首次记录的运行，previous_events=0；它们未用于本轮引擎调试。**不声称公开示例在任何模型或维护者的整个历史里绝对未见。**
- 目标：WPS 12.1.29697（build 29697），macOS；五份导出均有原生 UI 导出回执，输入 DOCX SHA 未变，PDF 页数、文件 SHA 与回执一致。该结论不覆盖 Microsoft Word 或其他平台。
- 转换器 SHA-256：8bd45506b51376761e745a37d150a29ea4c45007e48fde37e46f7d7278e7844c。
- manifest SHA-256：0b2a23913c702a77ab7204d578c024565410e9cb67f9628a582a6cd3c5df6666。

来源：[冻结清单副本](../output/blind-v1/native-first-20261128/frozen-manifest.json)、[来源与许可](blind-corpus.md)、[首次暴露账本](../corpus/exposure-ledger.json)、[运行环境](../output/blind-v1/native-first-20261128/run-provenance.json)。参考 PDF 全部由原始项目在隔离的输出目录实际编译生成，未修改源文件以获得通过。

## 六例逐项结果

“缺字/多字”是参考 PDF 与 DOCX 原生 XML（包括 OMML、脚注、尾注、页眉和页脚）的规范化字符多重集差值；它不等于丢失对象个数，也不证明可见性或阅读顺序。页数变化本身也不等于丢页，但结合内容检查可定位实质问题。

| 输入与逐例证据 | 参考 → WPS 页数 | warning/error | 已识别公式回退 | 缺字 / 多字诊断 | 机器验收 |
| --- | ---: | ---: | ---: | ---: | --- |
| [article / sample2e](../output/blind-v1/native-first-20261128/article-sample2e/result.json) | 3 → 3 | 1 / 0 | 0/5，5 OMML | 53 / 37 | 失败；纸张、版式和文字差异 |
| [report / glossaries-noidx](../output/blind-v1/native-first-20261128/report-glossaries-noidx/result.json) | 6 → 2 | 17 / 0 | 5/5 raw | 138 / 293 | 失败；文字、版式及已报告降级 |
| [book / KOMA remarkbox](../output/blind-v1/native-first-20261128/book-koma-remarkbox/result.json) | 10 → 1 | 19 / 0 | 未识别公式，率未知 | 4,454 / 26 | 失败；大量内容未保留、版式差异 |
| [beamer / conference-talk](../output/blind-v1/native-first-20261128/beamer-conference-talk/result.json) | 31 → 无产物 | 无报告，未知 | 未知 | 未知 | 转换失败；原始 Latin-1 输入触发 invalid UTF-8 |
| [IEEEtran / bare_conf](../output/blind-v1/native-first-20261128/ieee-bare-conf/result.json) | 1 → 2 | 1 / 0 | 未识别公式，率未知 | 108 / 14 | 失败；标题/分页、文字差异 |
| [ctexart / tabular2](../output/blind-v1/native-first-20261128/chinese-tabular2/result.json) | 13 → 13 | 249 / 0 | 0/11，11 OMML | 1,813 / 13,096 | 失败；宏源码残留、文字及版式差异 |

Beamer 的原始编码没有预先改成转换器容易接受的 UTF-8。其参考项目可编译，转换器实际报错为 invalid utf-8 sequence of 1 bytes from index 299，见 [convert.log](../output/blind-v1/native-first-20261128/beamer-conference-talk/convert.log)。该样本仍在六例总分母内，不能按无报告记成零降级。

## 全样本统计与未知项

| 指标 | 首轮结果 | 解释 |
| --- | ---: | --- |
| 项目暂存 / 参考编译完成 | 6/6 / 6/6 | 源项目在本机可构建，不表示转换正确 |
| DOCX 生成 / WPS 导出完成 | 5/6 / 5/6 | 83.33% 是执行完成率 |
| 差异报告生成 | 5/6 | 五份报告均判失败；stage.status=passed 只表示报告正常产生 |
| 严格机器验收 | 0/6 | 未降低门槛，未删除失败例 |
| 已识别公式回退 | 5/21，23.81% | 有效报告中的 16 OMML、0 image、5 raw；另 1 例无报告 |
| 字符缺失诊断 | 6,566/16,672，39.38% | 仅 5 份有效诊断加权；另一例未知；含下述日期干扰 |
| 字符多余诊断 | 13,466/23,572，57.13% | 不与缺失抵消；同样不是源对象降级率 |
| 完整源构件缺失率 / 未报告降级率 | 未知 / 未知 | 尚无完整 source-object oracle |
| 实际人类审阅覆盖率 | 0/6 | Agent 看图和 CUA 不是人类审核 |
| 实测人工修复率 / 实际修复时间 | 未知 / 未知 | 全样本修复率只知 0%–100% 边界，无可用点估计；未计时不是零分钟 |

以上均取自 [batch-report.json 的 aggregate](../output/blind-v1/native-first-20261128/batch-report.json)。六份 manual_review 均保持 unreviewed、repair_needed=null、minutes=null。Agent 的缺陷观察单独记录，不导入为人类审阅，不改变首轮 verdict。

结构检查通过只说明当前有限的 ZIP、CID、全页图片等检查未发现对应问题，**不能证明原生表格、公式、引用及全部源对象正确保留**。没有公式的样本，其公式成功/回退率为 null，而非 100% 成功或 0% 失败。

## 首轮评测的日期干扰与后续修正

首轮给参考 TeX 与转换器都设置了 SOURCE_DATE_EPOCH=315532800，但没有给 TeX 设置 FORCE_SOURCE_DATE。实际观察到，中文例的参考 PDF 显示“2026年11月28日”，转换器的候选显示“January 1, 1980”。因此其日期部分差异含有评测环境策略混杂，**不能把首轮全部缺字、多字归因于转换引擎**；中文日期的本地化是否正确则是另一个转换问题。

IEEE 例的源文件没有活跃 date/today，参考没有候选额外插入的 January 1, 1980，属于标题日期与文档类语义问题，不能仅靠统一评测日期解释。article 的固定 January 21, 1994 在两份 PDF 中一致；report/book 未发现对应日期输出；beamer 无候选，不能判断转换后日期。证据见各例 project/、reference-build/ 和 target-export.pdf，及独立 [Agent 视觉审查](../output/blind-v1/native-first-20261128/agent-visual-assessment.json)。

发现问题后，先把首轮实际使用的转换器、runner、verifier 和支撑脚本按运行开始 SHA 校验后完整归档，再修改**后续运行**的 runner，让参考与转换共用 SOURCE_DATE_EPOCH、FORCE_SOURCE_DATE=1、TZ=UTC。新增真实 TeX 日期回归验证。**本轮没有重跑、替换 PDF、重算指标或改成复测后的数字。**

修正后的非盲开发正控中，真实 TeX PDF 与原生 DOCX 均包含 January 1, 1980，见 [日期策略开发正控](../output/blind-v1/native-first-20261128/post-run-controls/date-policy/result.json)；它没有调用 WPS，也不计入六例。当前脚本的 [58 项 Python 测试日志](../output/blind-v1/native-first-20261128/post-run-controls/python-tests.log) 包含真实 TeX 日期回归、失败统计、冻结输入/版本、ZIP、回执、人工审核绑定及验收正负控。测试通过不等于产品样例通过。

首轮历史实现见 [frozen-tooling/manifest.json](../output/blind-v1/native-first-20261128/frozen-tooling/manifest.json)，其中保存原脚本、二进制及绑定 Git HEAD 的 tracked source patch。当前工作区脚本的 SHA 已因日期修正而不同，应按归档版本复核首轮；日期修正后的完整项目测试需要另开运行目录，并明确标为 retest。

独立的[最终完整性核对](../output/blind-v1/native-first-20261128/final-integrity.json)完成 220 项检查，均通过：冻结输入、原始与暂存项目、产物哈希/大小/页数、WPS 回执、工具归档及未填写的人审状态没有发现异常。完整性通过仅说明这些证据仍相互对应，不改变 0/6 的质量验收结论。

## CUA 与人工修复的边界

真实 WPS 导出通过本机 Accessibility 自动操作完成；导出适配器的单页、多页开发正控、源文件不变、全页范围和回执约束见 [wps-renderer.md](wps-renderer.md)。首轮另有 [CUA.md](../output/blind-v1/native-first-20261128/CUA.md) 和 [CUA Agent 检查记录](../output/blind-v1/native-first-20261128/CUA/agent-assessment.json)。

独立 CUA 实际打开五份 DOCX，观察到 report/book/中文例的字面宏命令残留、IEEE 作者块从参考的横向并排变为纵向堆叠，以及 article 嵌套枚举从参考的 1./2. 变为 (a)/(b)。Article 当前 GUI 的外层 bullet 另有显示异常，但冻结导出 PDF 中的 bullet 看起来是正常点，不能把两者混为同一个已证实的导出缺陷。IEEE 的参考正文只占左侧，现有观察也不足以断言“双栏正文丢失”。具体页面、范围及证据身份以 CUA 记录为准。

中文例首次 CUA 界面一度显示 1/10 页，而冻结导出 PDF 与原回执均为 13 页。通过 Finder 完整路径重新打开同一份 DOCX 后，首屏为 1/13，跳至文末连续两次稳定为 13/13；复核前后 DOCX SHA 相同。首次读数的原因仍不确定，后台加载或分页仅是推测，不能写成已证实原因；原始观察被保留，没有重新导出、覆盖 PDF 或修改本轮页数统计。来源：[分页复核记录](../output/blind-v1/native-first-20261128/CUA/remaining-observations.json)。

CUA 可证明实际目标应用中观察到了什么，以及哪些操作成功；有限页面的截图、搜索或 XML 中出现 OMML 都不能证明整篇语义完好。无 DOCX 的 beamer 应记为不可检查，不虚构目标应用验收。实际人类修复率需后续由人类逐例完成审阅/修复并记录耗时后，再通过绑定四个文件身份的 review 导入；这一步本轮尚未发生。

独立 Agent 还检查了五份候选的全部 21 页及对应参考的 33 页（区分单页精读与页面总览，54 张页面图绑定 SHA），五份均发现可见的必要修复。它是 [agent-visual-assessment.json](../output/blind-v1/native-first-20261128/agent-visual-assessment.json) 中的模型观察，不是实测人类修复率，也没有把机器判定或人审字段改成通过。

## 下一轮应解决什么

首轮已经能否定“当前可对任意 LaTeX 无缝转换”的说法，但六类公开示例不是代表性抽样，不可把 0/6 外推成所有 LaTeX 的总体成功率。

覆盖还有一个明确缺口：这六例没有活跃的外部图片、外部书目或多源章节输入；21 个冻结文件中包含许可和说明文件，不能把文件总数解读成复杂依赖覆盖。带章节 input 和 BibTeX 的完整 ZIP 只用开发正控跑过，没有计入盲测。因此本轮尚不能提供真实多文件/图片/书目项目的盲测可靠性证据；下一份未用于修复的冻结集必须补齐这些维度。来源：[冻结文件与静态依赖说明](../output/blind-v1/native-first-20261128/frozen-manifest.json)、[独立审查范围](../output/blind-v1/native-first-20261128/agent-visual-assessment.json)。

优先修复可复现的能力缺口：输入编码预检与明确支持；自定义宏、glossaries 和 KOMA 内容展开/降级诊断；中文 tabular2 等复杂宏与原生表格映射；文档类的纸张、标题、日期、枚举和分页语义；完整源对象对应检查。具体定位应使用本轮产物作开发回归，不能再把它们称为新的未见样本。

修复后，本批只能做 retest；通用能力的新增证据必须来自**另外冻结、未参与这些修复的项目集**，继续保留全部失败、未知项及环境差异。真实人类修复数据和跨目标应用结果也需另补。当前已交付的是本地评估流程与一轮失败基线，HTTP 上传服务、不可信 TeX 强隔离和可靠产品质量均尚未达成。
