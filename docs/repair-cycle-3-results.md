# 第三轮：已求值布局接入与新保留集评估

日期：2026-11-28。产品目标仍是“上传完整 LaTeX 项目后一键可靠转换”。本轮已将真实 TeX 求值后的版心、栏数、栏距和正文尺寸接入原生 DOCX 路径，并完成旧三例回归和另三例固定输入的首次有记录评估。**旧三例严格机器／最终验收为 0/3，新三例也为 0/3；产品目标尚未达成。**

来源：[旧三例正式批次](../output/holdout-v2/native-retest-cycle3-20261128/batch-report.json)、[新三例正式批次](../output/holdout-v3/native-first-cycle3-20261128/batch-report.json)。两批使用同一冻结转换器、native 模式、原有差异阈值和真实 macOS WPS 导出；未以整页图片或 pdf-layout 替代失败。

## 已实现的切口

原始参考构建仍直接编译原主文件三遍。之后在独立目录运行 TeX 布局探针，采集标题前后、外层正文段落、shipout 和结束状态；按实际 textwidth、columnwidth、columnsep 的等宽关系识别栏数，不靠模板名称或 if@twocolumn 猜测。普通正文最常见几何作为代表模式，其他快照和限制保留在 sidecar。

探针必须通过逐页页框、decoded 内容流、提取文字、递归字体／图像资源图的非干扰检查。相同内容操作流但字体映射不同、图片像素不同的真实反例均已补入测试并被拒绝。最初遗漏内容流或资源图的 smoke 记录仅作历史，不作通过证据；最终有效 fresh 采集是三份新参考构建，均 source_unchanged、noninterference.passed。

Rust 文件入口校验 sidecar 的主文件原字节、实际本地依赖和完整项目文件集合；新增 shadow class/package、删除文件或任何文件内容变化都会拒绝旧元数据。权威 BBL 注入派生树时仅允许已记录的书目差异，并另写派生 sidecar，不修改原采集记录。流水线还要求转换报告明确确认消费元数据；采集不可用时明确记录 static-fallback 原因。

原生 Writer 让 sectPr 栏距、公式定位、图像 extent、表格网格使用同一可用栏宽；标题、figure*、table* 使用全宽区域，后续恢复正文栏数。合并显式栏数和 reference DOCX 后再次检查实际栏宽。已求值字号、基线和段距补入正文样式；不从 TeX 内部字体名称猜测 Word 系统字体。正段首缩进因 IR 不能区分 noindent／标题后首段暂不应用并报警；旁注、镜像边距、字体家族和任意混合布局仍有限制。

来源：[模块说明与代码入口](evaluated-layout.md)、[最终 fresh 采集](../output/local-product/repair-cycle-3/layout-probe-fresh/results.json)、[有效非干扰反例](../output/local-product/repair-cycle-3/audit/guard-counterexamples-after.json)、[消费者独立审计](../output/local-product/repair-cycle-3/consumer-audit.md)。

## 已曝光三例回归

| 样例 | 参考／本次 WPS 页数 | 上轮 WPS 页数 | 比较页 mean ink F1 | 全 story OMML | warning／降级条目 | 严格验收 |
| --- | --- | --- | --- | --- | --- | --- |
| ACM sigconf | 6／9 | 15 | 0.376574 | 8 | 12／11 | 未通过 |
| REVTeX APS | 7／10 | 16 | 0.326480 | 48 | 38／39 | 未通过 |
| Tufte handout | 5／6 | 7 | 0.288355 | 35 | 14／15 | 未通过 |

三例六阶段均执行完成；verify 的阶段 passed 只表示验证器执行并产出报告，其进程 exit=1、内部 visual_layout 和 searchable_text 检查仍失败。ACM 和 REVTeX 的 DOCX section 栏数均为 1、2、1、2，实际双栏栏距分别为 478、359 twips。页数收敛与双栏写入成立，但标题区、字体、引用、图注、表格和分页差异仍明显，不能把页数接近当成完整保真。

报告中 91 个已识别公式均走 OMML，无 image/raw 路径；全 story 实际 m:oMath 也是 91。REVTeX 是正文 46＋脚注 2＝48：验收报告 native_structure 的 46 只计正文。上轮结果页写的 89 个实际对象也是正文口径，**不能把 89→91 宣称为本轮恢复了两个公式**。识别节点／XML 对象也不等于公式语义全部正确。

已报告降级共 65 条；布局快照和正缩进限制新增 6 条 warning，未借改变统计规则降低警告。字符诊断仍是参考 56,979、候选 56,134、缺 2,956、多 2,111，缺额诊断约 5.19%；不是完整源对象缺失率，也不证明阅读顺序。三例都没有真人结论，修复率与工时 unknown/null。

来源：[本次摘要](../output/local-product/repair-cycle-3/retest-summary.json)、[独立结果审计](../output/local-product/repair-cycle-3/retest-audit.md)、[上轮结果](repair-cycle-2-results.md)、[六组离线全页总览及身份](../output/local-product/repair-cycle-3/visual-review/manifest.json)。主任务已查看全部六组缩略图；此项仅为离线版面检查。

## 另三例首次有记录评估

转换器先于输入准备冻结。随后按固定顺序复制本机 TeX Live 的现代简历、期刊文章和短信函项目原始文件；244 份来源字节、7 个完整目录及三个主文件均独立核验。没有依据编译／转换结果换样、修改输入或调整阈值。moderncv 先前列为未选备用，KOMA 与历史不同文档存在包级重叠，公开模板在模型或维护者历史上是否出现不确定，因此只称“冻结版本后的首次有记录评估”，不称绝对历史未见。

| 固定输入 | 参考构建 | 真实 WPS 导出 | mean ink F1 | warning／降级条目 | 严格验收 |
| --- | --- | --- | --- | --- | --- |
| moderncv template，xelatex | 失败：找不到 Latin Modern Roman | 7 页诊断候选 | unknown | 26／26 | 未通过 |
| elsarticle num，pdflatex | 成功，4 页 | 2 页 | 0.038058 | 4／3 | 未通过 |
| KOMA letter 00-en，pdflatex | 成功，1 页 | 1 页 | 0.000000 | 0／0 | 未通过 |

三例 prepare、convert、render、metrics 均完成，参考构建和差异验证覆盖 2/3；moderncv 没有参考真值，verify 跳过，不按零差异计。字体 OTF 文件在 TeX Live 中存在，更深层为何无法按名称找到它目前不确定，不能把日志直接解释为字体文件没有安装。其布局明确 static-fallback；elsarticle 确认消费已求值布局；KOMA 的探针因“column width does not describe equal-width text columns”返回不可用并明确 fallback，没有强行接受错误几何。KOMA 参考为 A4、候选为 Letter，F1 按纸型不等规则记零，不等价于测得全部墨迹完全不重叠；elsarticle 的 F1 只覆盖能配对的两页，其余参考页仍由页数检查判失败。

moderncv 原始模板含照片、社交图标、技能矩阵和求职信；当前 26 条告警包括 cvskillentry、cvcolumns、makelettertitle 等未支持项。elsarticle 保留空标题／作者原占位，参考中的 Graphical Abstract 与 Highlights 专页未被候选保留为相同页面结构。KOMA 本例主文件只有 230 字节、收件人与称呼，不能作为长信函覆盖；参考有日期而候选缺少，即使零 warning、零已报告降级也不能证明内容完整。独立检查确认该日期为类默认生成的 1st January 1980，规范化后 14 字符恰好解释此例全部缺额；转换报告漏报了它，但外部文字／版面检查已使整体验收失败。F1 为零也不代表候选是空文件，候选仍显示收件人与称呼。

新三例共 11 个已识别公式全部走 OMML；这一分母没有包含未解析对象。字符诊断只有 2/3 文档，参考 697 字符、缺 89、多 3，已知样本加权缺额约 12.77%；moderncv 的未知值没有当作零缺失。完整源对象缺失率、未报告降级总体比例及人工修复率仍不确定；真人结论为 0/3。

来源：[新输入 manifest](../corpus/holdout-v3/manifest.json)、[逐文件准备核验](../output/local-product/repair-cycle-3/holdout-v3-preparation/verification.json)、[新批次](../output/holdout-v3/native-first-cycle3-20261128/batch-report.json)、[紧凑摘要](../output/local-product/repair-cycle-3/holdout-v3-summary.json)、[独立统计与差异审计](../output/local-product/repair-cycle-3/holdout-v3-audit.md)、[moderncv 原编译日志](../output/holdout-v3/native-first-cycle3-20261128/moderncv-template/reference-build/pass-1.log)、[新两例离线全页总览](../output/local-product/repair-cycle-3/visual-review-v3/manifest.json)。

批次第一次启动时当前 shell 的 Python 缺少 lxml，尚未进入任何文档评估；错误保留在 startup-attempt.log。随后使用已验证的 bundled Python 启动正式批次，未覆盖已存在的批次或暴露记录。来源：[启动诊断](../output/local-product/repair-cycle-3/holdout-v3-startup-attempt.log)、[正式执行日志](../output/local-product/repair-cycle-3/holdout-v3-batch.log)。

## 测试与受评身份

Python scripts 全套 113 tests 通过。Rust 本轮相关三个包 25 个 test-result suites：130 passed、0 failed、1 ignored，其中 tex2word 72＋1 ignored、backend 39、CLI 19；不是全 workspace 测试数。最终 CLI 构建和 git diff --check 通过。测试证明本轮接口与回归场景，不代替文档质量验收。

受评执行源码冻结于 2026-11-28T15:16:28.055986Z（北京时间 23:16:28），3,722 文件、28,544,307 字节，22 项工具／二进制；dirty source tar SHA-256 为 fd5f195950b7041192a926c12cda86dc6f0d21d07377fff8866dca3ef93a43b5，转换器 SHA-256 为 9cebabc4800b3edb61767622ab2ce240241b16194c54e1e04436f36848fef1d7。没有声称 dirty tree 已 commit。新输入冻结时间为 2026-11-28T15:23:51.116942Z，晚于转换器冻结；首次冻结清单的 purpose 保留原“旧三例回归”文字，本轮后续对新三例复用相同版本，未修改该历史清单。

来源：[测试汇总](../output/local-product/repair-cycle-3/test-summary.json)、[源码及工具冻结清单](../output/local-product/repair-cycle-3/frozen-tooling/manifest.json)、[执行前独立完整性记录](../output/local-product/repair-cycle-3/initial-freeze-integrity.json)、两份批次 run-provenance.json。目标应用证据仅覆盖本机 macOS WPS，不能外推为 Microsoft Word 或跨平台验证。

## 真实 WPS CUA 抽查

已用独立 computer use 上下文只读打开六份正式 DOCX 并检查关键视口，未保存。六份文件的打开前后 SHA-256 均一致。17 张截图与 45 份非空 AX 记录已保存；其中一张命名为 moderncv 的截图实际仍显示 Tufte，保留原字节并明确排除，不作为 moderncv 的证据。正文没有通过 AX 提供可读内容，因此版面观察使用真实 WPS 截图；不能把截图清单或 XML 计数本身当成质量通过。

| 样例 | 实际观察 | 尚未通过的部分 |
| --- | --- | --- |
| ACM | 正文双栏、公式可见 | 实际首图图注仍泄漏 caption、Description 命令包装 |
| REVTeX | 跨栏图、宽表和之后恢复双栏可见 | 公式 (12) 仍从左栏排起并越入栏间／右侧，窄表数字拥挤 |
| Tufte | 窄正文及右侧留白可见 | 旁注落成页底脚注；实际 helix 图注泄漏命令，与随后有意展示的代码样例不同 |
| moderncv | 正确候选首屏可见，WPS 显示共 7 页 | 只抽查首屏；参考编译失败，不能判断保真 |
| elsarticle | 两页候选中的公式、表格、图片、图注、附录与引用可见 | 摘要和 highlights 直接接正文，没有保留参考的独立前置页；公式有虚线空框、表格数字拥挤 |
| KOMA | 唯一页可见收件地址和称呼 | 整页未看到参考中的日期，位置也与参考不同 |

主任务另亲自查看了 REVTeX 公式、Tufte 实际图注和 KOMA 整页三张保存截图，与上述具体缺陷相符。这是 Agent CUA 关键视口抽查，并非全稿逐页／逐字验收，也不计真人审阅或人工修复率。现场未打开 About，WPS 版本仍为 not_observed；正式导出版本以对应 renderer 回执为准。两批严格验收继续各为 0/3。

来源：[CUA 观察与范围](../output/local-product/repair-cycle-3/CUA/observations.json)、[打开前身份](../output/local-product/repair-cycle-3/CUA/input-before.json)、[打开后身份](../output/local-product/repair-cycle-3/CUA/input-after.json)、[截图与原始 AX 对应清单](../output/local-product/repair-cycle-3/CUA/screenshot-manifest.json)。

## 最终完整性核验

CUA 停止后，于 2026-11-28T15:58:29Z 完成只读核验，1,181 项全部通过，failed=[]、pending=[]。3,722 个执行源文件、22 项工具、归档逐成员、两个正式批次及六例的原始／暂存／派生输入、阶段日志与导出回执、布局元数据消费身份、指标及 aggregate 重算均匹配。两份历史目录没有漂移；CUA 六份 DOCX 未改动，17 张截图与 45 份 AX 文件保持原字节；本地服务 HTTP 200，无 running／queued 作业。该记录封存的是本轮受评版本，之后的修复应写入新轮次，不能把新代码或新结果追写成第三轮通过。

首次核验有 7 项误报：脚本要求旧输入清单也含汇总 bytes 字段，并误要求 REVTeX EPS 资产准备期间的每次参考尝试均 exit=0。独立比对确认旧清单逐文件及 tree 身份相同，四次 EPS 失败尝试之后合法重试、书目和第二／三遍均成功。仅修正输出目录内的核验脚本，按逐文件身份和实际重试终态复核；首次失败报告与诊断保留，未覆写正式批次、原始日志或冻结源码。

来源：[最终完整性报告](../output/local-product/repair-cycle-3/integrity-checks/final-integrity-20261128T155829.742254Z.json)、[首次失败记录](../output/local-product/repair-cycle-3/integrity-checks/final-integrity-20261128T155441.381124Z.json)、[逐项诊断](../output/local-product/repair-cycle-3/integrity-checks/first-run-diagnosis-20261128T155441.381124Z.json)、[核验脚本](../output/local-product/repair-cycle-3/verify_integrity.py)。

完整性通过不改变两组严格机器／最终验收均为 0/3 的结论，也不提供人工修复率或跨目标应用的可靠性证明。
