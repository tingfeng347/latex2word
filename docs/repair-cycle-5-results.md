# 第五轮：图注、引用与目标导出修复验收

日期：2026-11-29。**当前可作为本地转换工作台试用，尚不能作为“一键可靠转换、直接交付 Word”的产品。** 本轮旧三例回归与新两例首次有记录评估都已完成六阶段执行和真实 macOS WPS 导出；严格机器验收分别为 **0/3、0/2**，最终通过也分别为 0/3、0/2。流程完成不等于质量通过。

2026-11-29 15:21（Asia/Shanghai），本机首页与作业接口均实测 HTTP 200，队列无运行作业；15:43 再次只读请求首页与作业接口，均为 HTTP 200，接口返回 3 个历史作业。这仅证明当时 HTTP 可访问，不证明任意项目可可靠转换。入口与依赖见[本地工作台](local-product.md)，实测见[首次 HTTP 回执](../output/local-product/repair-cycle-5/status-http-check.json)与[收尾 HTTP 回执](../output/local-product/repair-cycle-5/status-http-final-check.json)。

## 实际修复与未解决的边界

ACM 的 teaserfigure 现在进入原生 Figure 路径，caption 正常显示，Description 进入图片 drawing 的 descr；实际目标 PDF 第二页已显示正常图注。REVTeX 的三个被检查章节标签已锚定正确标题，实际 WPS PDF 第五页显示“Section 1 on page 2, Table 3”，第二页的全宽公式页引用为 page 5。输入 DOCX 的 PAGEREF 缓存仍是明确未知的 ?，不能混称为 DOCX 已缓存正确页码。

subequations 的组号和字母编号仍未实现。eq_whole 不再错绑前一标题，而是显示 (??) 并记录 warning；引用字段数量从 28 变成 27，不能把减少一个不支持的引用算成完整支持。实际三份 DOCX 与第五轮首批失败导出前的对应 DOCX 逐字节相同。Tufte DOCX 与第四轮相同，本轮没有新增 Tufte 修复。

来源：[实际 DOCX 前后审计与限定范围](../output/local-product/repair-cycle-5/actual-artifact-audit/notes.md)、[实际导出文本复核](../output/local-product/repair-cycle-5/actual-artifact-audit/retry1-target-audit.json)、[ACM 修复记录](../output/local-product/repair-cycle-5/acm-caption/repair-record.json)、[引用修复记录](../output/local-product/repair-cycle-5/crossrefs/investigation-record.json)。这些局部结果不能替代整份文档的公式语义与版式检查。

新增独立 native 引用门槛，检查 REF／PAGEREF／NOTEREF 与文内链接的缺失或歧义目标、书签结构及未解析字段。真实诊断 DOCX 在旧验证器中被错误通过，新门槛明确拒绝；原测试输入未变。嵌套字段漏放经独立探针发现后已先红后绿修复。门槛不证明标签语义归属、缓存数值或页码正确性。来源：[先红执行](../output/local-product/repair-cycle-5/crossref-gate/baseline-execution.json)、[修后执行](../output/local-product/repair-cycle-5/crossref-gate/fixed-execution.json)、[独立探针复跑](../output/local-product/repair-cycle-5/crossref-gate/independent-review/parser-probes-rerun-20261129.json)。

## 旧三例回归

这三例已经参与调试，**不是新盲测**。原门槛没有放宽：144 dpi、1 pt 容差、每页 ink F1 至少 0.90、平均至少 0.95，文字覆盖率和精确率至少 0.995，并检查页数、纸张、结构与已报告语义降级。

| 项目 | 参考／WPS 页数 | 第四轮 mean ink F1 | 本轮 mean ink F1 | warning／降级条目 | 严格验收 |
| --- | --- | --- | --- | --- | --- |
| ACM sigconf | 6／9 | 0.376574 | 0.400119 | 9／8 | 未通过 |
| REVTeX APS | 7／10 | 0.329605 | 0.329287 | 42／42 | 未通过 |
| Tufte handout | 5／6 | 0.276980 | 0.276980 | 13／14 | 未通过 |

平均 F1 仅按页序配对的页面求均值，额外页面不计入该均值，页数差异另行直接判失败。ACM 局部改善，但标题／机构前置区仍占一整页，teaser 从参考第一页移到第二页，书目分页与字体不同；REVTeX 整体指标略降，窄数字表仍拥挤并有可见 colrule 命令；Tufte 边栏图仍放大移入正文、旁注变为页底脚注。主任务查看了六组全页缩略图和 ACM 第一、二页及 REVTeX 第五页原尺寸图；这属于离线图片检查。

已识别数学仍为 94/94 OMML，实际 all-story 对象分别 8、48、38；这只覆盖已识别对象，不是每个公式语义完整性证明。字符多重集诊断为缺额 3039／参考 56979，约 5.3335%，额外字符 2087；这不是源结构缺失率或逐字可见漏字率。运行仍出现 CFF 字体解码依赖警告，其对字符诊断的影响未经受控对照，**不确定**。

来源：[回归批次](../output/holdout-v2/native-retest-cycle5-20261129-retry1/batch-report.json)、[与第四轮对照](../output/local-product/repair-cycle-5/retest-summary.json)、[离线观察](../output/local-product/repair-cycle-5/visual-review-regression/root-observations.json)、[原始执行日志](../output/local-product/repair-cycle-5/batch-retry1.log)。

## 新两例首次有记录评估

输入在求值前固定原字节和选择顺序；五个候选中 moderncv 已曝光，两个指定路径不存在，因此实际仅选两例，没有看到转换结果后换样例。IEEE 与旧语料共享 class／相邻模板，公开模板是否被模型或维护者历史看过也无法证明。两例都是较空的官方骨架，不能当作复杂真实长论文覆盖。

| 新输入 | 参考／WPS 页数 | mean ink F1 | warning／降级条目 | 严格验收 |
| --- | --- | --- | --- | --- |
| CAS 单栏模板 | 4／3 | 0.000000 | 10／9 | 未通过 |
| IEEE journal 骨架 | 1／2 | 0.254526 | 5／3 | 未通过 |

两例均完成 prepare、reference、convert、render、verify、metrics；verify 阶段 passed 只表示生成了差异报告，其验证子进程退出码为 1。CAS 原有 Highlights／作者／摘要区域未复刻，多个 class 命令仍可见；IEEE 标题页和正文被拆成两页，人物简介结构未还原。两例均没有已识别数学，数学回退率为 null，不是“公式全部支持”。字符多重集诊断缺额为 363／参考 5313，约 6.8323%，额外 76；完整源对象缺失率仍未知。

CAS 的 F1=0 来自纸张尺寸门槛：参考每页为 544.252×742.677 pt，WPS 目标为 612×792 pt，三对页面均在计算 ink precision／recall 前因尺寸不符返回 0。目标三页仍分别有 325、2334、1451 个规范化字符，不能把 0 分解释成“完全无内容”。IEEE 多出的第二页不计入配对页 F1 均值，但触发单独的页数失败。

独立只读审计共 190 项证据身份与口径检查通过，未发现冻结输入、staged 输入、工具或真实 WPS 导出身份不一致；这不是 190 项产品质量通过。metrics 的原始 DOCX 字符正则没有纳入 header_rh.xml／footer_rh.xml，而验收器通过 relationships 纳入，因此两种字符统计不得混用。两例人工状态仍为 unreviewed，修复率与工时未知。来源：[新批次独立审计](../output/local-product/repair-cycle-5/integrity-checks/new-first-batch-audit.json)。

来源：[输入选择、排除与冻结清单](../corpus/holdout-v4/manifest.json)、[首次执行](../output/local-product/repair-cycle-5/batch-new-first-execution.json)、[正式批次](../output/holdout-v4/native-first-20261129/batch-report.json)、[新例摘要](../output/local-product/repair-cycle-5/new-first-summary.json)、[离线观察](../output/local-product/repair-cycle-5/visual-review-new-first/root-observations.json)。

## CUA 现场观察

使用新短上下文任务，在 macOS WPS 中按精确绝对路径打开四份正式 DOCX，完成五个指定视口观察。四份输入的前后 SHA-256 均一致；未保存、关闭文档标签、更新字段或重启 WPS。WPS AX 未暴露完整文件路径、正文和底栏，身份由明确打开路径、文件哈希及独特正文共同支持，以下页码和版式来自原始截图。主任务另实际打开四张关键原图复核。

| 输入／视口 | 实际 WPS 页码 | 现场结果 |
| --- | --- | --- |
| ACM teaser | 2／9 | 横向图及 Figure 1 图注可见；该视口未见 teaser 包装宏残留 |
| REVTeX 引用 | 5／10 | 仍显示 Section 1 on page ?, Table 3；不能借已导出 PDF 的正确 page 2 宣称直接打开 DOCX 已解决 |
| REVTeX 全宽公式 | 5／10 | 公式 (12) 与编号在页宽内完整可见；不证明全部公式语义正确 |
| CAS 首屏 | 1／3 | shortauthors、tnotemark、credit、printcredits 等命令残留，存在空项目符号与空 caption |
| IEEE 首屏 | 1／2 | 标题、作者、摘要与脚注可见，正文区域大幅留白，Introduction 未在第一页可见 |

本轮 CUA 未检查 Tufte、IEEE 第二页或其余全文，不构成全篇通过或真人语义审阅。四个现场视图均可见缺失字体提示，未处理。原截图扩展名为 .png，实际字节编码为 JPEG、3584×2040；原清单错误的 header-offset 尺寸已在新增更正记录中明确取代，原字节和原记录保留。

来源：[CUA 覆盖矩阵、身份与局限](../output/local-product/repair-cycle-5/CUA-final/observations.json)、[主任务原图复核](../output/local-product/repair-cycle-5/CUA-final/root-review.json)、[截图编码与尺寸更正](../output/local-product/repair-cycle-5/CUA-final/screenshot-metadata-correction.json)、[ACM 原图](../output/local-product/repair-cycle-5/CUA-final/acmart-teaser-full.png)、[REVTeX 原图](../output/local-product/repair-cycle-5/CUA-final/revtex-wide-and-cross-reference.png)、[CAS 原图](../output/local-product/repair-cycle-5/CUA-final/cas-first-screen.png)、[IEEE 原图](../output/local-product/repair-cycle-5/CUA-final/ieee-first-screen.png)。

## 导出阻塞、工具修订与工程检查

首版冻结后的三例均 render failed，verify skipped，失败目录完整保留。CUA 随后发现 owned 导出对话框处于单文件“效果预览”模式，旧脚本只识别多文件列表。该观察晚于失败约两分钟，不能反推失败瞬间的 UI 时序。CUA 仅关闭本轮精确 UUID 所属导出对话框，未保存或关闭文档标签、强退或重启 WPS。

适配器现在先核对完整 UUID、输出名和一致页数，再切换一次“多文件输出”，等待唯一工作副本行就绪，继续既有选择／范围／普通 PDF／目录／不覆写检查。真实 run() 回归先复现原错误，修后 21 项测试通过，独立复核未发现已证实的同等级安全回退。本轮随后五份真实 WPS 导出都完成，但不能从五份推出一般稳定性。

首版 manifest SHA 为 66e8a6356f00a1460923909d6e853c0195cf6f1fd07b5675d64c5634bbdeb56a；修订版为 913ced66d7f4a1269846b608d159fc7a8c1c1c718564e6578e1bddcce9b45e61。两版差异恰为适配器和测试两文件，converter 相同。新输入静态准备在首版工具冻结后，适配器修订在两例首次求值前冻结，未利用新例转换输出调试。原失败和两版工具没有被覆盖。受评环境仅本机 WPS 12.1.29697、build 29697，尚无 Microsoft Word 或跨平台验收。

Rust 排除 tex2word-goldens 后 75 suites、399 passed、0 failed、2 ignored；CLI build、cargo fmt --check、git diff --check 通过。Python verifier／pipeline／server／metrics 共 86 项通过，另适配器 21 项通过。**没有宣称全 workspace 全绿**：第四轮记录的 golden 差异仍未解决，本轮没有重跑或更新 golden 来消除它。

来源：[首失败执行](../output/local-product/repair-cycle-5/batch-regression-execution.json)、[CUA 导出诊断](../output/local-product/repair-cycle-5/CUA-export-diagnosis/diagnosis.md)、[先红后绿证据](../output/local-product/repair-cycle-5/wps-preview-adapter/README.md)、[独立适配器复核](../output/local-product/repair-cycle-5/actual-artifact-audit/adapter-review.json)、[首版冻结](../output/local-product/repair-cycle-5/frozen-tooling/manifest.json)、[修订版冻结](../output/local-product/repair-cycle-5/frozen-tooling-retry1/manifest.json)、[修订身份独立审计](../output/local-product/repair-cycle-5/integrity-checks/revision2-initial-audit.json)、[Rust 工程检查](../output/local-product/repair-cycle-5/root-engineering-checks.json)、[Python 检查](../output/local-product/repair-cycle-5/python-targeted-results.json)、[适配器主任务复跑](../output/local-product/repair-cycle-5/adapter-root-checks.json)。

收尾只读完整性检查确认：历史 9 个目录、1712 个文件逐字节保留，首版冻结 28 文件与首失败 199 文件未变；修订版归档／索引／23 个声明工具一致，当前 3730 个执行源文件与修订版匹配，两个冻结版本仅相差上述适配器与测试。新输入 65 个原文件来源和 7 个完整来源目录仍一致。这里的“通过”是证据身份检查，不是产品验收。来源：[历史与首失败完整性](../output/local-product/repair-cycle-5/integrity-checks/final-audit.json)、[修订版与当前源码完整性](../output/local-product/repair-cycle-5/integrity-checks/revision2-final-audit.json)。

五份均未导入真人修复记录，人工修复率、所需工时和整体公式语义完整性仍未知；agent CUA 不等于真人审阅。当前适合拿来生成可编辑初稿并检查诊断，尚不适合承诺上传任意完整项目后无缝转换、无需修订或精确复刻 PDF。
