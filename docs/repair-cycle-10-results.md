# 第十轮修复：原生分页、独立摘要与通栏标题

起始日期：2026-12-01。本文记录已经运行的结果；完整项目目标仍未达成。所有复测均为已暴露输入，不计作新盲测。

## 009 已冻结、已真实导出

- 冻结程序：`output/local-product/repair-cycle-10/toolchain/tex2word-forward-009`。SHA256：`0bd3efae9423e278a120325ddd0d70297d8ad72e6f252fd725d6492167ff19d0`。
- 全 workspace：662 通过、0 失败、8 ignored；release 构建成功。严格 golden：23 通过、6 个测试目标失败；3483 个 fixture 文件未改。不能将常规测试全绿解释为严格回归全绿。
- [冻结与验证证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-009.provenance.json)。
- 两例均由 macOS WPS 12.1.29697 / build 29697 实际打开并导出，输入 DOCX 导出前后哈希不变。

| 已暴露项目 | 参考 PDF 页数 | WPS 页数 | 严格验收 | 已确认的本轮变化 |
| --- | ---: | ---: | --- | --- |
| thuthesis-example | 34 | 17 | 未通过 | 委员会先于摘要；中英文摘要分别保留标题、正文、关键词并在第 2、3 页起页 |
| tikz-paper | 4 | 3 | 未通过 | 通栏标题采用真实单栏段落和连续 section，不再被右栏正文裁盖；标题与正文同页 |

### 清华：可打开的实际产物

- [原生 DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/converted.docx)；[真实 WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/target-export.pdf)。
- [WPS 回执](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/renderer-report.json)；[严格验收](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/acceptance-report.json)。
- [原生内容专项检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/native-content-check-009.json)：44 个 OMML 公式；仍有 9 处可见 char 命令残留，分布于 7 个段落，这些段落没有误插入的换行。
- [书目专项](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-009-r1/result/bibliography-strict-oracle-check.json)：67/67。该结果不代表整本文档通过。
- 已查看 WPS 导出第 2、3 页图片，确认摘要标题、关键词与起页可见。英文摘要后目录仍接在同页；普通章节、封面、声明、类宏生成内容、奇偶空白页及页码仍不完整。
- 首次 009 尝试在导出前被旧临时文档窗口阻断；原失败保留在 `thuthesis-example-native-wps-009`。检查并关闭工具生成的临时工作副本后，新目录 `009-r1` 完成所有阶段，没有覆写失败记录。

### TikZ：可打开的实际产物

- [原生 DOCX](../output/local-product/repair-cycle-10/tikz-paper-native-wps-009/result/converted.docx)；[真实 WPS PDF](../output/local-product/repair-cycle-10/tikz-paper-native-wps-009/result/target-export.pdf)。
- [WPS 回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-009/result/renderer-report.json)；[严格验收](../output/local-product/repair-cycle-10/tikz-paper-native-wps-009/result/acceptance-report.json)。
- [原生分页专项](../output/local-product/repair-cycle-10/tikz-paper-native-wps-009/result/native-pagination-009.json)：3 个媒体、1 个 OMML、5 个引用均有有效目标；References 和 Protocol 的显式分页分别落实在 WPS 第 2、3 页。
- 已查看真实 WPS 第 1 页，标题裁切消失；短双栏 section 仍被 WPS 自动平衡，出现标题在左栏、紧随正文在右栏的布局缺陷。onecolumn、浮动队列和源版式亦未完全实现。
- 隔离 DOCX 中分别试加直接 keepNext 与 noColumnBalance 后，真实 WPS 均未改善该问题；这些试验没有混入生产源码或被记作修复。证据目录：`tikz-paper-native-wps-009/diagnostics/column-balance-001`。

## 009 阶段工作台

009 阶段工作台已切换至冻结 009，4 个已有作业全部保留、状态为 completed。该阶段进程参数与 converter SHA256 已复核：[运行回执](../output/local-product/repair-cycle-10/diagnostics/workbench-009-runtime.json)。本机入口：`http://127.0.0.1:8765`。后续候选与升级记录见下文；入口仍是本地试用工作台，不代表任意完整项目均可可靠交付。

## 010：章节与目录起页已真实验证

冻结程序 SHA256：`0a23800e1a949fa10b4f88fa695e1184efe19106d6efe4001257b3ff0bcc642a`。workspace 为 693 通过、0 失败、12 ignored；严格 golden 仍为 23 通过、6 个失败目标。所有生产源码、runtime 脚本、测试与 3483 个 golden fixture 在验证／构建前后哈希一致，没有更新 fixture。[冻结证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-010.provenance.json)。

三份产物均完成真实 WPS 导出与全部 pipeline 阶段：[本轮实际运行](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-010.json)。

| 已暴露输入 | 参考／WPS 页数 | 严格验收 | 实际确认 |
| --- | --- | --- | --- |
| report 三页探针 | 3／3 | 未通过 | 显式 newpage 紧接 chapter 没有重复空白页，三章分别起页；默认 plain 页码尚未导出，标题格式与参考不同 |
| thuthesis-example | 34／20 | 未通过 | 英文摘要第 3 页、目录独立第 4 页；正文第 1–4 章分别在第 7、9、12、14 页，附录第 18 页；44 个 OMML 与书目 67/67 保持 |
| tikz-paper | 4／3 | 未通过 | 通栏标题裁切没有回退；短双栏 section 自动平衡及 onecolumn 等问题仍在 |

清华新产物：[DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-010/result/converted.docx)、[WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-010/result/target-export.pdf)、[内容与实际页位置](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-010/result/native-content-check-010.json)。已查看实际第 3、4、7 页，确认目录不再挤在英文摘要后。9 处 char 残留仍在，不计作已修复。

010 日志已完整输出 convert／reverse_all 差异。[009→010 比较](../output/local-product/repair-cycle-10/diagnostics/golden-diff-009-010.json)确认 convert 71→73、reverse_all 226→242，可证新增为两个 report 输入及其 16 个 reverse key；convert 首差异为新增章身份字段。旧日志隐藏尾部仍无法恢复，不能声称全部差异均属预期。

动态 PAGE 验收另已完成 39 项正反测试，原 verifier 16 项测试保持通过；复用旧三页真实 WPS 产物重新核验后四个 gate 全过，旧报告未改，不冒充新导出。[专项证据](../output/local-product/repair-cycle-10/diagnostics/page-field-010/validation.json)。

## 011：反斜杠可读性、默认页码与实际交付

011 已冻结并切换到本地工作台。程序 SHA256 为 `a4f672e1529bd71fd61b141e92fcd0266768a922b3e6247ac6191842b616c331`；workspace 为 **711 通过、0 失败、13 ignored**，release 构建成功。严格 golden 仍为 23 通过、6 个失败目标；两轮日志列出的 347 条差异完全相同，但这不证明旧日志未显示的差异也相同。3483 个 fixture 未更新，生产源码、runtime 脚本和测试在验证／构建前后保持一致。[冻结证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-011.provenance.json)、[golden 对比](../output/local-product/repair-cycle-10/diagnostics/golden-diff-010-011.json)。

本轮实际修复：

- 静态 slot 92、typewriter 范围但字体未获证明的 `char`，现在以单个反斜杠显示；精确原始 LaTeX、RawInline 身份、reason 和 warning 均保留。这是明确的可读性降级，不是字体已证明或无损转换。未证明的其它 slot 和动态操作数仍不猜测。
- 编辑／删除该反斜杠后不会从 manifest 复活旧 primitive；未编辑且同段含普通书目引用时，原始 RawInline 和 Cite 均保留。独立复查实际发现了这一引用回读回归，新增真实 DOCX 测试先红后绿；char 相关定向共 26 项通过。[定向证据](../output/local-product/repair-cycle-10/diagnostics/char-residual-010/implementation-011-validation.json)。
- 受限的系统 report 默认 plain 路径输出原生居中 PAGE 页脚；标题页、摘要、宏包、页码覆盖等情况拒绝推断。新增 red→green 后，页码 lib 为 11 通过、1 ignored，integration 为 4 通过。book 默认页眉及任意外部加载不在该新增路径的承诺范围。

三份新目录均完成真实 WPS 打开／导出及六个 pipeline 阶段，没有覆盖旧失败记录。[实际运行结果](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-011.json)。

| 已暴露输入 | 参考／WPS 页数 | 严格验收 | 本轮成品确认 |
| --- | --- | --- | --- |
| report 三页探针 | 3／3 | 未通过 | 章各占一页；真实页脚为 1/2/3，无重复空白页；纸张尺寸与章标题格式仍不一致 |
| thuthesis-example | 34／20 | 未通过 | 9 处可见 char primitive 残留降为 0；9 个原 RawInline 和 warning 保留；44 个 OMML、书目 67/67 保持 |
| tikz-paper | 4／3 | 未通过 | 通栏标题裁切没有回退；浮动体源序插入造成的双栏截断与 onecolumn 缺失仍在 |

可直接检查的新产物：[清华 DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-011/result/converted.docx)、[真实 WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-011/result/target-export.pdf)、[九处字符与内容检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-011/result/native-content-check-011.json)、[书目 67/67](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-011/result/bibliography-strict-oracle-check.json)。已查看 WPS 导出第 9、12、14 页，九处文档中应显示的命令前缀均为单反斜杠；没有把这些用于介绍命令的正文误称为命令残留。数学字形、单位、类宏内容和整本版式仍有缺陷。

三页探针的 PAGE 严格 gate 仍失败，原因是参考 PDF 为 A4，而布局侧车只采到逻辑 Letter，DOCX／WPS 因此为 Letter；010 已有相同差异。这是物理／逻辑纸张采集缺口，不能忽略尺寸门槛，也不能把实际页码 1/2/3 单独当成整体验收通过。[探针检查](../output/local-product/repair-cycle-10/chapter-pages-native-wps-011/result/native-content-check-011.json)、[纸张根因](../output/local-product/repair-cycle-10/diagnostics/paper-size-logical-physical-011-diagnosis.json)。

TikZ 根因另已定位：通栏浮动图在源码位置立即触发 `2→1→2` 栏连续 section，提前结束短双栏段落；真实参考将两幅通栏图延后至第 2 页。后续需要处理浮动体 placement 与持续列状态，不能靠 keepNext 或把所有图拖至 clearpage。[只读诊断](../output/local-product/repair-cycle-10/diagnostics/tikz-columns-011-readonly.json)。本轮没有将其计作已修复。

011 阶段工作台使用冻结 011，四个已有作业及其元数据均保留；进程参数和实际 converter SHA 已复核。[工作台回执](../output/local-product/repair-cycle-10/diagnostics/workbench-011-runtime.json)。该阶段三例严格验收仍为 **0/3**，完整项目可靠转换目标仍未达成。

## 012–013：物理纸张、完整 lim 与页脚位置

013 冻结程序 SHA256 为 `85e96c7e4eef88cd1aa74ac7a9d7d4edbc99354d69e932df4251695e0b823d27`。workspace **720 通过、0 失败、13 ignored**；Python **216/216**；release 成功。严格 golden 仍为 23 通过、6 个失败目标，3483 个 fixture 未更新。源码、测试及 runtime 在验证和构建前后哈希一致。[冻结证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-013.provenance.json)。

实际修复与验证：

- 纸张改为绑定权威参考 PDF 的物理 MediaBox，不再把逻辑 Letter 误作实际 A4。三份真实导出的尺寸已核对；混合尺寸、旋转、裁切或正文越界均拒绝套用。[物理纸张专项](../output/local-product/repair-cycle-10/diagnostics/physical-page-size-012/real-paper-binding.json)。
- `lim` 不再写入只接受单字形的 n-ary `chr`。清华两处公式完整显示 lim 与下限；真实 WPS 界面及导出 PDF 均已查看，审阅副本和原件哈希不变。[CUA 回执](../diagnostics/cua-012/lim-review-result.json)。013 清华 DOCX 与该已审阅 012 文件逐字节相同。
- 采集实际 `footskip`，仅为本轮生成的受限 plain 页脚推导原生距离。三页探针的页码底边由约 807pt 移至 703.202pt，参考为 704.456pt；原 PAGE gate **通过**，没有改阈值。模板、running head 与旧 sidecar 路径保持兼容。[探针验收](../output/local-product/repair-cycle-10/chapter-pages-native-wps-013/result/acceptance-report.json)。

三份真实 WPS 导出均完成六阶段：report 探针 3/3 页、清华 34/20 页、TikZ 4/3 页；整体严格验收仍为 **0/3**。探针仍缺章标题中的 Chapter 字样且版式不同，清华仍有单位和类宏内容缺口，TikZ 仍有浮动图与持续栏状态问题。44 个 OMML、可见 char primitive 为 0、原 9 个降级节点及警告、书目 67/67 均保持。[本轮交付检查](../output/local-product/repair-cycle-10/diagnostics/delivery-013-validation.json)。

工作台已升级至冻结 013，四个旧作业及 job.json 哈希均保留。[运行回执](../output/local-product/repair-cycle-10/diagnostics/workbench-013-runtime.json)。新成品：[清华 DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-013/result/converted.docx)、[WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-013/result/target-export.pdf)。本节为已暴露输入复测，不计作新盲测。

## 014：单位上标与持续单／双栏状态

014 冻结程序 SHA256 为 `f06bebf627252e6970e314a950f801eb41b7e416d44d5716b81f51944dd63554`。workspace **755 通过、0 失败、13 ignored**；release 与 help smoke 成功。3483 个 fixture 未更新，验证／构建前后生产源码、测试、runtime 哈希一致。21 个 runtime 脚本与 013 逐文件相同，Python 216/216 沿用其已绑定证据，没有冒充重新运行。[冻结证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-014.provenance.json)。

实际修复：

- 清华 `\si{kg.m.s^{-1}}` 现在生成可编辑正文 `kg m s⁻¹`。未把 `units` 包自由文本入口改成 siunitx；复杂或不明确的相邻结构不猜测。[单位定向证据](../output/local-product/repair-cycle-10/diagnostics/units-014/README.md)。
- 正文裸 `onecolumn`／`twocolumn` 以有序 ColumnChange 表达，native section 按位置切换，不再取整个文档的最大栏数。执行布局只在有初始证据时为该有序路径提供初始栏数；前导可选通栏标题与透明分组组合均有真实红绿测试。[初始栏状态](../output/local-product/repair-cycle-10/diagnostics/initial-columns-014/README.md)。
- 回读绑定原生栏属性与 section 位置。普通同段文字修改仍可回读；栏结构变化、标记删除或位置漂移明确拒绝从旧 manifest 恢复声明。[原生栏状态保护](../output/local-product/repair-cycle-10/diagnostics/column-state-014/README.md)。

三例新目录 `014-r1` 均完成真实 WPS 打开／导出及六阶段，整体严格验收仍为 **0/3**。report 探针参考／WPS 为 3／3 页，清华为 34／20 页，TikZ 为 4／3 页。[实际运行](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-014-r1.json)。

- 清华 WPS 第 12 页提取到准确单位及上标字形，DOCX 其余可见文字相对 013 保持；44 个 OMML、可见 char primitive 为 0、9 个原降级节点与警告、书目 **67/67**、两处完整 lim 保持。`SIrange` 仍错误显示 `10 to 20 °C`，不能宣称 siunitx 已完整支持。
- TikZ 的 Protocol 在 WPS 第 3 页，标题和正文完整同页；其有效与最终原生 section 均为单栏。该短句原本也放得进旧双栏，不能凭单行外观声称已验证整页宽的长文流动。通栏图仍在源码处立即插入，首面短双栏自动平衡仍在。
- 三页探针各章独占一页，页码 1/2/3；原动态 PAGE gate 继续通过，没有放宽阈值。

[单位、原生栏与原有对象保存检查](../output/local-product/repair-cycle-10/diagnostics/unit-column-014-check.json)绑定旧新 DOCX／PDF SHA，检查媒体、OMML、REF／PAGEREF、书签、内部 anchor 和脚注尾注引用的原有项未丢失或变化；不等于所有原生结构完整无损。实际 PDF 第 12 页、TikZ 第 1、3 页已查看，图片在 `diagnostics/visual-014`。

首次 014 尝试在 WPS 打开阶段因累积临时文档使 AX 树超出安全检查界限而失败，没有生成 PDF。该失败保留在 [014 原始运行](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-014.json)，没有覆盖或排除出尝试记录。仅关闭明确工具生成的临时文档、保留其余标签并恢复后，才运行上述三例；[恢复证据](../diagnostics/cua-014/recovery-result.json)。

014 共 **4 次尝试、3 次真实 WPS 导出成功、0 次严格通过**。两处原生 WPS CUA 审阅亦已完成：清华第 12／20 页的单位与 TikZ 第 3／3 页的标题、正文均已目视检查；原件和两份独立审阅副本前后 SHA 全部一致，副本已关闭且未保存。[CUA 审阅记录](../diagnostics/cua-014/native-review/review-result.json)。

本地工作台已升级至冻结 014，实际进程参数、binary SHA、30 份核验输入身份及四个旧作业的状态／元数据均已核对。[运行回执](../output/local-product/repair-cycle-10/diagnostics/workbench-014-runtime.json)、[本轮交付检查](../output/local-product/repair-cycle-10/diagnostics/delivery-014-validation.json)。可直接打开：[清华 DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-014-r1/result/converted.docx)、[清华 WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-014-r1/result/target-export.pdf)、[TikZ DOCX](../output/local-product/repair-cycle-10/tikz-paper-native-wps-014-r1/result/converted.docx)。

严格 golden 仍为 **23 通过、6 个失败目标**，但不能据目标名称相同宣称没有回退：013→014 的 convert 差异 75→76／496，parse 34→36／671，reverse paths 253→256。可见新增涉及有序 ColumnChange；parse 只输出前 30 项，第二条新增没有直接展示，尚不能说全部新增差异已逐项闭环。

清华整本缺口另已区分：参考 4 张 print 双面空白不能算丢字；两张封面、授权页、声明页则确有内容未进入 DOCX，后置环境还缺标题和起页。其余净页差包含重排，不能按页数推算丢失量。上述缺口尚未计作修复。

## 015–016：恢复授权／声明原生正文，修正签字线和简历起页

016 已冻结，程序 SHA256 为 `05b72ead83e0c8e9aedd7eacdef2f3a7604238f014df6ace984f5a499f19ea16`。常规测试 **784 通过、0 失败、13 ignored**，29 项类页面定向测试全部通过；release 与 help smoke 成功。3483 个 fixture 未改，验证／构建前后的生产源码、测试和 runtime 哈希一致。[冻结证据](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-016.provenance.json)、[定向日志](../output/local-product/repair-cycle-10/diagnostics/class-pages-015/green-016-attempt-2.log)。

本轮实际恢复了已核验本地 thuthesis 7.6.0 研究生静态分支的两页正文。授权页、声明页是原生可编辑段落，签名和日期保持空白；声明以不编号标题进入原生目录。未知类版本、扫描页、动态选项或未经证明的覆盖仍保留诊断，不套用这份法律正文。原生当前文字、删除和可表达的格式编辑参与回读，不用旧 manifest 复活已删除内容。

015 曾完成三例真实 WPS 导出，但新增页面有实际失败，**没有部署**：签名同时使用下划线运行和 underscore leader，授权／声明页额外提取出 56／22 个下划线；声明与简历挤在同页。016 改为保留原生下划线、取消重复 leader，并在通过类审计的 resume 环境入口恢复原生起页。首次 016 发布构建又因发现正文首行缩进缺失而主动取消，旧日志保留后重新完整验证；未把取消构建算作已冻结。[015 失败记录](../output/local-product/repair-cycle-10/diagnostics/class-pages-015/real-wps-failures.json)、[取消记录](../output/local-product/repair-cycle-10/diagnostics/freeze-016-attempt-1-cancelled.json)。

两种正文分别输出明确的 28pt／24pt 首行缩进。独立检查用参考 PDF 的完整段落定位首字，四段实际 WPS 横坐标与参考差均不超过 0.161pt；将相同检查用于原 015，四段均失败。明确置零或删除原生缩进后再次导出，不会恢复旧默认值。[015 负对照](../output/local-product/repair-cycle-10/diagnostics/class-pages-015/first-line-negative-control.json)、[016 页面与几何检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-016/result/class-pages-native-check-016.json)。

三份全新输出目录均完成真实 WPS 导出及六阶段，均为已暴露输入复测；**严格整体验收仍为 0/3**，不是新的盲测通过率。

| 已暴露输入 | 参考／WPS 页数 | 严格验收 | 定向核验 |
| --- | --- | --- | --- |
| report 三页探针 | 3／3 | 未通过 | 章各占一页，页脚 1/2/3，动态 PAGE gate 保持通过 |
| thuthesis-example | 34／22 | 未通过 | 授权第 2 页、声明第 21 页逐字匹配参考且各自独页；简历从第 22 页起 |
| tikz-paper | 4／3 | 未通过 | 相对 014 的原生 XML／关系／媒体及栏结构保持 |

清华 44 个 OMML、两处完整 lim、书目 **67/67**、9 个原 char 降级节点和警告均重新检查；没有把沿用的旧检查冒充新导出结果。新增两页以外的原生文字顺序保持，目录只精确允许声明新增一项。[三例运行](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-016.json)、[原生对象检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-016/result/native-content-check-016.json)、[书目检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-016/result/bibliography-strict-oracle-check.json)。

已直接查看实际 WPS PDF 与参考的四张页面图：正文、首行缩进和空白签字线可见，没有观察到裁切或重叠。但**两页的源版式仍未完全复现**：授权长段参考 6 行、WPS 7 行，标题字重不同；声明正文整体约高 28.519pt。该有限视觉检查不能扩展为排版完全一致或整本通过。[PDF 对照及限制](../output/local-product/repair-cycle-10/diagnostics/visual-016/pdf-visual-review.json)。

真实 WPS 界面也已复核第 2／22 页授权页及第 21／22 页声明页；两页正文、可见首行缩进、空白签字线及独页范围通过有限检查。唯一审阅副本已关闭且未保存，原件／副本前后 SHA256 全部一致，未用这次两页审阅宣称全文通过。[CUA 回执与截图](../diagnostics/cua-016/class-pages-review/review-result.json)。

工作台已从 014 升级至冻结 **016**。实际进程参数和 binary SHA 一致，36 份部署核验输入身份通过，原有四个 completed 作业及其元数据原样保留；独立交付检查再次确认三例真实导出、两页专项、GUI 回执和运行进程身份。[016 运行回执](../output/local-product/repair-cycle-10/diagnostics/workbench-016-runtime.json)、[016 交付检查](../output/local-product/repair-cycle-10/diagnostics/delivery-016-validation.json)。这份交付记录明确标记 `certifies_general_conversion_reliability=false`。

严格 golden 仍为 **23 通过、6 个失败目标**。015→016 的六组可见差异文本、顺序和重复次数一致，完整日志只存在耗时与运行时线程编号变化；functions 隐藏 60 项、parse 隐藏 6 项、crossref 首差异之后未知，仍不能声称所有隐藏差异均无变化。[独立比较](../output/local-product/repair-cycle-10/diagnostics/golden-diff-015-016.json)。

两张封面、committee 可选标题参数残留、其它后置环境的标题与格式、`SIrange`、浮动图调度及整本版式仍未解决。resume 本轮只恢复已审计入口起页，没有把其标题／格式 warning 清除；法律页也未泛化为任意页眉页脚规则。可检查实际新文件：[清华 DOCX](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-016/result/converted.docx)、[真实 WPS PDF](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-016/result/target-export.pdf)。

## 017–018：委员会原生页面与内部标签修复（未部署）

017 恢复了已审计清华类的委员会页标题和三张原生可编辑表格，移除了可见的 `[name=]` 参数残留；三例实际 WPS 导出均完成，整体验收仍为 **0/3**。但原生对象保护检查发现，委员会内三个无显式 label 的小标题错误获得了内部 slot 书签，因此没有部署。该问题是转换器缺陷，未通过白名单允许新增书签。[实际三例运行](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-017.json)、[书签调查](../output/local-product/repair-cycle-10/diagnostics/committee-017/bookmark-investigation.json)。

018 在 Builder 的引用解析中补上 ClassPage 标题和子块的递归，保留显式 label 与 alias，同时清除没有用户标签的内部占位。单元及 source integration 均有真实失败／通过日志，独立审查未发现实质问题。[定向证据](../output/local-product/repair-cycle-10/diagnostics/committee-018/fix-review.json)。018 冻结程序 SHA256 为 `6d7bd4db9d91b965d00006bd66f4f79905bf74d6a4e796a9754905f9cb63b247`；常规测试 **814 通过、0 失败、13 ignored**，release 成功，3483 个 fixture 未更新。[冻结记录](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-018.provenance.json)。严格 golden 为 23 通过、6 个失败目标；016→018 的完整可见 panic payload 一致，未输出的差异尾部仍未知。[差异证据](../output/local-product/repair-cycle-10/diagnostics/golden-diff-016-018.json)。

018 没有运行真实 WPS 导出，也没有部署：冻结后又证实两份内容错误反例。对已实际加载 thuthesis 类的 `\ifdefined`／`\ifcsname` 查询，真实 TeX 选择 TRUE，冻结 017 却成功退出并生成 FALSE 原生委员会正文，且报告未提示条件定义不确定。后续 019 必须先处理这条静默选错路径，不能只凭委员会页外观通过就升级工作台。[真实 TeX／DOCX 对照与 SHA](../output/local-product/repair-cycle-10/diagnostics/committee-018/conditional-probe/README.md)。

## 019：委员会修复已部署，完整项目仍未通过

019 已冻结并部署至本机工作台。程序 SHA256 为 `34cdaa137a9e36e87b58055f402eeb8cb3a84722f06bd306ef5bdc22b6611aeb`；常规 workspace 为 **844 通过、0 失败、13 ignored**，严格 golden 为 **23 通过、6 个失败目标**，3483 个 fixture 未更新。[冻结记录](../output/local-product/repair-cycle-10/toolchain/tex2word-forward-019.provenance.json)、[部署与独立交付核验](../output/local-product/repair-cycle-10/diagnostics/delivery-019-validation.json)。

委员会长标题、三个原生表格、内部标签清理和不确定条件定义的完整 Raw 保留已经落入真实产物。后者避免把无法证明的类定义查询静默选成 FALSE，但不代表已支持任意条件执行。三例真实 WPS 导出完成：章节探针参考／WPS 为 3／3 页、清华为 34／22 页、TikZ 为 4／3 页，严格机器验收仍为 **0/3**。章节探针首次导出失败保留在原目录；另建 `019-r1` 完成，因此共保留四次尝试。[实际三例结果](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-019-r1.json)、[首次失败记录](../output/local-product/repair-cycle-10/diagnostics/real-project-runs-019.json)。

44 个 OMML、书目 67/67、原生 lim、法律页及引用／书签身份专项通过；委员会页真实 CUA 审阅完成，但仍有整体偏下和跨行文本偏上的源版式差异。这些专项不替代整体验收。[原生内容检查](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-019/result/native-content-check-019.json)、[委员会专项](../output/local-product/repair-cycle-10/thuthesis-example-native-wps-019/result/committee-native-check-019.json)、[CUA 回执](../diagnostics/cua-019/committee-review/review-result.json)。工作台保留四个旧 completed 作业；其运行身份以 [019 工作台回执](../output/local-product/repair-cycle-10/diagnostics/workbench-019-runtime.json) 为准。

## 尚未通过的检查

008→009 的严格 golden 失败目标仍为 convert、crossref、functions、parse、reverse、reverse_all。convert 差异数 72→71，reverse_all 225→226；两个测试只打印前 40 项，不能仅凭这些日志断言没有新回归。现有 golden 输入没有 thuthesis，其摘要行为另由定向测试和上述真实导出验证。

三页原生分页 smoke 的 PDF 页脚实际为 1/2/3，但旧原生文字检查只计 DOCX 单份 PAGE 缓存 1，因此还误报缺少数字 2/3。旧验收原样保留；独立 PAGE 精准核验模块只在绑定和逐页字形验证成立时区分动态页码与静态正文，不全局忽略数字，也不向 DOCX 补隐藏文字。该专项不用于解释上述两份完整项目的全部失败。

## 045–047：限制样式传播、阻断摘要编号继承与严格失败清理

本节补记 2026-12-06 的最近续修，不把上文 019 的旧冻结结果当作当前源码结果，也不补造中间轮次的通过记录。047 release SHA256 为 `f2f7d56ff35afc23c8a8c91bdbb3eaf4cef778b8f3fb09c141ad1618deff17b4`。

已修复一个会污染无关文档的样式缺陷：基础 `styles.xml` 恢复原始内容，`ArticleAbstractHeading` 仅在文档实际引用该 pStyle 时补缺；默认 Caption 的直立修正仅作用于实际使用 Caption 且没有 reference-doc 的输出，reference 自定义样式保持。初版定向为 131 通过、2 忽略，均有先红后绿日志。[样式传播审查](../diagnostics/golden-failure-audit-045.md)、[按需生成修复证据](../diagnostics/repair-045-style-scope/summary.json)。

随后用带编号 Heading1 的实际 reference 文档证明，初版摘要样式会继承编号3。因此明确中止 046 全量验证并保留记录，没有把它的部分结果算完整通过；最小补修在摘要派生样式加入原生 `numId=0`，仍继承字体／间距、outlineLvl=9。047 相同输入与 reference 的实际 DOCX 已核验：Heading1 定义保留，摘要有效编号为0。该专项是 OOXML 实物验证，尚不是该 reference 在 WPS 中的视觉验收。[046 中止记录](../diagnostics/repair-046-validation/interruption.json)、[047 反例复验](../diagnostics/style-reference-numbering-047/summary.json)。

047 完整 workspace：**1020 通过、0 失败、23 忽略，Cargo exit0**。完整 strict-goldens-all：**22 通过、7 失败，6 个失败目标，Cargo exit101**；目标为 convert、crossref、functions、parse、reverse、reverse_all，其中 reverse 有两个失败测试。convert 差异由 045 的 496/496 降到 **133/496**，parse 仍 **114/671**，reverse_all 为 **148/496** 个 case、446 个 stage/error。所有结果保留完整日志；测试没有输出的差异不能算作已解释。Rust、非 Rust crate 输入、3483 个 golden 文件及 release 在验证前后均未变；golden tree SHA256 仍为 `48c19242aa4506b17d4067b4e82f0f3bbbdb5146e42238198e9632a49f466d1c`。[047 冻结全量记录](../diagnostics/repair-047-validation/summary.json)、[各目标明细](../diagnostics/repair-047-validation/strict-target-details.json)、[045 旧冻结对照](../diagnostics/repair-045-validation/summary.json)。

WPS 046 独立浮层取证找到真正的“效果预览设置 → 显示为列表”，单文档即可取得真实页范围1/4；不需要把“多文件输出”误作模式开关，也无需添加 companion 文档。实际 CUA 已选出主窗可见的高清标签，但 AXTitle 恒高清，AXValue／AXSelected 等仍无选中值。完整标签的离线 Vision confidence 为0.5，视觉探针没有接入产品成功路径；没有恢复标题假判。[原生浮层、列表、高清及关闭证据](../diagnostics/wps-floating-menu-046/observations.md)。

使用 047 release 从完整输入工程新跑正式目录 `tikz-paper-native-wps-047`：prepare、reference、convert 通过；render 在高清选中值不可核验处失败，verify 跳过，整体验收仍未通过。没有发布 `target-export.pdf`；输入 DOCX SHA256 不变，本次 UUID 工作副本已关闭，回执为 `failed-export-cleaned-up`，约9.6秒。转换保持1个 OMML、0图像／Raw公式，但仍有7条 warning。后续 worker 补上 `verify-pdf-settings` 阶段记录，避免将品质失败误标为等待列表；43项控制测试通过。[正式项目结果](../output/local-product/repair-cycle-10/tikz-paper-native-wps-047/result/result.json)、[WPS失败回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-047/result/renderer-report.json)、[控制回归](../diagnostics/wps-failure-stage-047-green.log)。

target 清理在全部 Cargo 验证结束后执行。先前仅删10个未占用 TeX 中间文件，本轮另仅移除可再生成的 `target/debug/incremental`，共12960个文件条目、逻辑1,072,870,890 bytes；按独占 inode 计算的可回收估计为726,593,536 bytes（约693 MiB），不是 APFS 实际空闲空间增量的因果测量。清理前后3504个受保护文件哈希一致，包括 golden、现有源码样例、诊断产物及 debug/release 转换器；没有按 hash 不同就删旧测试二进制。活动 Cargo 时的拒绝路径也已实测。[中间文件清理](../diagnostics/target-cleanup-045-intermediates.json)、[incremental 清理回执](../diagnostics/target-cleanup-046-incremental.json)、[活动构建拒绝证据](../diagnostics/target-cleanup-046-active-refusal.json)。

完整交付目标仍未达成。真实 WPS 浮动页布局、全部严格 golden 差异、7条 warning 和自动品质选中值核验仍需继续闭环；手动 CUA 诊断 PDF 不能填补正式自动流水线的失败状态。

### 047 的独立真实 WPS 诊断回验

随后另在 UUID 副本上手动完成4份真实 WPS 高清、普通 PDF、全范围导出，每份导完立即关闭，047 诊断批次最终窗口菜单仅有首页；源文件和副本前后 SHA 全部不变。该批次明确标记 `MANUAL_CUA_DIAGNOSTIC_NOT_FORMAL_PIPELINE`，正式047的 render 失败和缺少 target-export.pdf 的状态没有被覆盖。[GUI原生来源、时间与关闭汇总](../diagnostics/wps-native-float-047/gui-export-summary.json)、[关闭证据](../diagnostics/wps-native-float-047/all-closed-raw.json)。

原样运行 `verify_pdf_replica.py --native-semantic-text`，保留144dpi、1pt容差、每页F1≥0.90、平均F1≥0.95、文字coverage/precision≥0.995：

| 手动诊断输入 | 参考／WPS页数 | 平均F1 | 严格结论 |
| --- | --- | --- | --- |
| 当前047完整DOCX | 4／4 | 0.4447315093 | 未通过；4页视觉均失败，第1页搜索文字亦失败 |
| 041独立浮动页 native-frames | 1／1 | 0.7106854542 | 未通过；视觉失败，动态PAGE证明不支持frame |
| 041独立浮动页 section-margins | 1／1 | 0.4077575209 | 未通过；视觉及动态PAGE证明失败 |
| 041独立浮动页 paragraph-before | 1／1 | 0.4077575209 | 未通过；视觉及动态PAGE证明失败 |

后三项对照原样抽出的参考第2页，参考页脚2、独立DOCX的PAGE起点1不一致；没有改参考页码或剔除数字掩盖失败，也不把单页诊断当047完整项目候选。[完整严格报告汇总](../diagnostics/wps-native-float-047/strict-summary.json)。

当前047四页F1分别为0.3184377558、0.0285207517、0.6692006674、0.7627668623。第1页公式在页面上可见，DOCX的OMML仍有ASCII c/n/t，但真实WPS PDF的DejaVuMathTeXGyre字体ToUnicode把三个字形写为FFFD，导致可搜索文字失败，不能把它描述成公式视觉缺失或用验证器剔除。源TeX隔离showoutput的四页在144dpi与参考逐像素相同，暴露出section前后胶和页首topskip规则尚未完整映射；这些胶随normal／small作用域变化，不能直接修改共享Heading1追图。[逐页坐标、原生XML及字体CMap](../diagnostics/wps-native-float-047/current-layout-analysis.md)、[TeX诊断非干扰证明](../diagnostics/wps-native-float-047/tex-page-metrics/noninterference.json)。

浮动页诊断另表明：native frame能将第一幅流程图和首个条形图的外框top放到参考约0.06pt以内；但第二幅条形图和题注仍偏高。`render_tikz` 对各picture分别建段落，未恢复源两图间的 `\par\vspace{2mm}`；这成为后续隔离组合布局实验的具体切口。frame整体F1仍不足，现有页码证明亦不支持它，因此没有将该实验接入产品或宣称交付通过。

## 048–049：原生绘制顺序与文本属性命名空间（未部署）

048 修正 SVG 到原生 DrawingML 的绘制顺序：按源文档 DFS 顺序处理 path/text，保留文字与遮挡路径交错，不再先输出全部 path、再输出全部 text。回归先在旧逻辑复现失败，再通过；ID 分配与支持的 SVG 子集没有扩大。[先红后绿证据](../diagnostics/repair-048-native-paint-order/red.log)、[最小补修审查](../diagnostics/wps-native-composite-048/safety-review.md)。

相同源文件分别用冻结047、048的正常CLI生成DOCX，然后逐份真实WPS高清、普通PDF、完整1页导出并立即关闭。实际整页PNG确认：047错误露出 behind，048正确盖住，front/visible-marker保留；两份1224×1584候选仅678个像素变化，全部在behind字样范围，其余页面像素相同。**两份整页严格验收仍失败**，F1分别为0.1712881524、0.1583820461，不能将遮挡修复说成整页通过。[真实GUI回执](../diagnostics/wps-paint-order-048/gui-export-report.md)、[实际PNG与原严格核验](../diagnostics/wps-paint-order-048/visual-strict-report.md)。

049 补修 `append_text_shape` 的9类WordprocessingML属性QName：spacing的before/after/line/lineRule、rFonts的ascii/hAnsi/eastAsia、color与sz的val均使用w命名空间。回归经过序列化再解析，旧逻辑先红，新逻辑TikZ组10/10通过；同时守住DrawingML的a:off/@x仍无前缀。未改0.82基线系数、字号、行高数值、文本框几何或组合策略。[049红绿记录](../diagnostics/repair-049-native-text-attributes/green.log)、[字体度量与基线独立审查](../diagnostics/wps-native-composite-048/text-baseline-review.md)。

完整项目的048/049正常DOCX，只有word/document.xml不同；171个属性实例改正命名空间，46个几何节点、79个文字节点、43个shape身份及其他ZIP部件逐项相同。在内存中仅反向改回这9类QName后，整个document canonical相同；没有写回DOCX，也没有修改验收归一化。[完整项目结构对照](../diagnostics/repair-049-native-text-attributes/full-project-comparison.json)、[专项正常CLI产物绑定](../diagnostics/wps-native-text-049/preparation-report.md)。

| 冻结版本 | workspace完整运行 | strict golden完整运行 | release SHA256 |
| --- | --- | --- | --- |
| 048 | 1021通过、0失败、23忽略；exit0 | 22通过、7失败；exit101 | 902b13bf0285506b8c6560b0afe8069cf84eb6b7efd19d1fa3811f39d02df5a8 |
| 049 | 1022通过、0失败、23忽略；exit0 | 22通过、7失败；exit101 | 5869b9dcbcef06a636bbcde121687214c028ada80356c0d0d0ee87c53ecf8da8 |

049相对048仅tikz.rs发生产品源码变化。构建、测试前后的Rust源码、golden、非Rust crate输入与release哈希均一致；golden树仍为48c19242aa4506b17d4067b4e82f0f3bbbdb5146e42238198e9632a49f466d1c。047→048→049的29个严格函数状态和13个目标已提取的打印差异保持；functions未打印268项、parse未打印84项，以及crossref首次panic后未执行的2个候选仍不能算作已解释或完整相同。[048冻结审计](../diagnostics/repair-048-validation/final-audit.md)、[049冻结审计](../diagnostics/repair-049-validation/final-audit.md)、[049同字节归档回执](../diagnostics/repair-049-native-text-attributes/release-preservation.json)。

两个新正式完整项目目录均保留失败：prepare/reference/convert/metrics通过，render在verify-pdf-settings因无法读取实际高清AXValue而失败，verify跳过，没有target-export.pdf。048约7.487秒、049约12.191秒；两次UUID副本均已关闭且源DOCX SHA未变。049保持1个OMML、0媒体、7条warning。手动诊断PDF不填补正式失败。[048正式回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-048/result/renderer-report.json)、[049正式回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-049/result/renderer-report.json)。

048完整项目另在独立UUID上完成真实WPS诊断导出，4页F1为0.3184377558/0.0285207517/0.6692006674/0.7627668623，均值0.4447315093；视觉与第1页可搜索文字仍失败。其4张候选PNG和4张参考PNG与047分别逐字节相同。[048独立GUI报告](../diagnostics/wps-current-048/gui-export-report.md)、[严格报告](../diagnostics/wps-current-048/strict-summary.json)、[PNG同字节对照](../diagnostics/wps-current-048/visual-equivalence-to-047.json)。

049两份正常CLI产物也已分别完成真实WPS普通PDF、高清、全范围诊断导出，并原样运行严格verifier；未裁页、未指定局部regions，阈值仍为144dpi、1pt容差、每页F1≥0.90、平均F1≥0.95、文字coverage/precision≥0.995。结果均未通过：

| 049手动诊断输入 | 参考／WPS页数 | 平均F1 | 严格失败 |
| --- | --- | --- | --- |
| 完整项目 | 4／4 | 0.4447315093 | 4页视觉及第1页可搜索文字失败 |
| 文本属性命名空间专项 | 1／1 | 0.1583820461 | 整页与平均视觉门槛失败；搜索文字、结构通过，动态PAGE不适用 |

完整项目4页F1仍为0.3184377558/0.0285207517/0.6692006674/0.7627668623。其4张参考和4张候选PNG与048分别逐字节相同；专项参考和候选PNG也与048分别逐字节相同。因此049可计作属性结构修复，**不能计作这些真实WPS输入的像素改善**，048已修正的遮挡则保持。[完整项目严格报告](../diagnostics/wps-current-049/strict-summary.json)、[完整项目PNG对照](../diagnostics/wps-current-049/visual-equivalence-to-048.json)、[专项严格报告](../diagnostics/wps-native-text-049/strict-summary.json)、[专项PNG对照](../diagnostics/wps-native-text-049/visual-equivalence-to-048.json)。

两份导出均有实际高清画面、普通PDF及全范围的CUA操作员审阅链；原生PDF与诊断副本同字节，源DOCX及UUID副本哈希未变。对应测试文档已在各自导出后关闭，最终窗口菜单仅列首页、菜单已收起，GUI已释放。该回执明确属于手动诊断，不覆盖正式流水线失败，也不证明真实用户修稿或保存回读通过。[GUI事实报告](../diagnostics/wps-native-text-049/gui-export-report.md)、[操作员及关闭聚合回执](../diagnostics/wps-native-text-049/gui-export-audit.json)。

049交付检查脚本已运行exit0，其含义是证据身份和失败状态核对完成，**不是验收通过**：`all_requested_delivery_gates_passed=false`。冻结输入、release归档、workspace及测试文档关闭门槛通过；严格golden、正式导出／验收、两份独立WPS严格验收仍失败，7条warning仍在；真实WPS保存文字／公式／原生图形编辑后的LaTeX回读尚未验证。[最终交付检查](../diagnostics/repair-049-native-text-attributes/delivery-validation.json)。

section前后胶的新只读诊断已在最小反例与原047项目复现：两个同名、同样14.4pt标题因外层normal／small作用域不同，after胶分别为648987sp、584088sp，现有role聚合仍无法逐段表达；原项目普通标题与small书目的after也不同。安全应用还需确定性的源owner与执行实例一对一绑定，穿过collector、前端、IR和原生writer；不能按标题文字或共享Heading1追图。该链路**尚未产品化**，页首topskip与首行字形metric仍是独立缺口。[section胶诊断及实施边界](../diagnostics/section-skip-diagnosis-049/report.md)、[重复反例证据](../diagnostics/section-skip-diagnosis-049/evidence.json)、[原项目非干扰复核](../diagnostics/section-skip-diagnosis-049/original-047/evidence.json)。

多picture组合仅做隔离诊断，未接入产品。native-frames整页F1由0.7106854542升至0.8579344303，但仍失败；第二幅图区域改善不能代替整页门槛。题注、图内基线、动态PAGE的frame证明和源绑定安全边界均未闭环。[组合实际布局与限制](../diagnostics/wps-native-composite-048/layout-observations.md)。

所有Cargo结束后，049清理仅删除可再生成的target/debug/incremental：4692个文件条目、逻辑359790335 bytes，独占inode回收估计237219840 bytes；不是APFS实际空闲增量的因果测量。执行前检查进程、路径、symlink及lsof，活动Cargo模拟反例确实拒绝；4669个既有受保护文件在删除后哈希一致，debug/release转换器及047/048/049归档保留。[049清理回执](../diagnostics/target-cleanup-049-incremental.json)、[活动拒绝](../diagnostics/target-cleanup-049-active-refusal.json)、[删除后独立哈希检查](../diagnostics/target-cleanup-049-guard-check.json)。

## 050：累积SVG祖先平移，数学字体方案仍未生效（未部署）

050修复`tikz.rs`忽略SVG祖先transform的确定性错误：按`parent × local`累积root／g／leaf矩阵，同时保持path/text的DFS绘制顺序及shape ID顺序。仍只接受原有受限matrix平移；祖先缩放、旋转及原始／累积非有限矩阵明确拒绝，沿用有原因的fallback，不静默丢掉变换。没有改字号、0.82基线系数、文本框几何、字体默认或验收参数。[本轮产品差异](../diagnostics/repair-050-svg-ancestor-transforms/product-diff-from-049.patch)、[独立安全审查](../diagnostics/repair-050-svg-ancestor-transforms/safety-review.md)。

三个新增回归实际经历先红后绿：初次嵌套平移与不支持祖先变换测试为1通过、2失败；有限值guard前的非有限矩阵测试为0通过、1失败；最终TikZ组为**13通过、0失败**。嵌套与等价扁平SVG比较完整序列化DrawingML，并覆盖退出分组后的兄弟节点，守住几何与绘制顺序；这不是完整SVG兼容性证明。祖先样式、defs可见性、nested-svg viewport和多picture组合仍未解决。[红绿与范围回执](../diagnostics/repair-050-svg-ancestor-transforms/regression.json)。

050冻结release SHA256为`73daedb17d7229c08533c76030b61a0045cc9c4d2a37a1d1a02fc80c930f2c56`，10,910,736 bytes，保留同字节可执行归档，049归档未变。完整workspace为**1025通过、0失败、23忽略，exit0**；完整strict-goldens-all为**22通过、7失败，exit101**，仍为convert、crossref、functions、parse、reverse、reverse_all六个失败目标。29个严格函数状态及13个目标已提取的打印证据与049保持；functions未打印268项、parse未打印84项、crossref后续未到达2个候选仍未闭环。构建和测试均显式关闭incremental、清空golden更新／过滤环境；263个Rust类输入、3483个golden、36个其他crate输入最终重新扫描一致，golden树仍为`48c19242aa4506b17d4067b4e82f0f3bbbdb5146e42238198e9632a49f466d1c`。[完整验证及独立日志复核](../diagnostics/repair-050-validation/final-audit.md)、[冻结明细](../diagnostics/repair-050-validation/final-audit.json)、[release归档保持](../diagnostics/repair-050-svg-ancestor-transforms/release-preservation.json)。

050正常CLI重新生成完整项目与遮挡专项，两份DOCX均与049对应包**整文件逐字节相同**，所有ZIP部件亦相同，源工程及sidecar未变。因此本轮不能宣称这两份输入获得WPS像素改善；049同字节包的既有真实WPS严格失败仍是相关历史证据，不能冒充050新导出或新指标。[正常CLI逐部件对照](../diagnostics/repair-050-svg-ancestor-transforms/normal-cli-comparison.json)。

另从完整源项目运行全新正式目录`tikz-paper-native-wps-050`：prepare／reference／convert／metrics通过，render在`verify-pdf-settings`因高清选中值不可核验而失败，verify跳过，机器与总验收均false，没有`target-export.pdf`。约11.923秒完成失败清理，本次UUID副本已关闭，源DOCX及留存工作副本SHA相同；1个OMML、0媒体、7条warning保持。050回执没有本轮popup原始AXValue，不能以049空值快照补作本轮原始证据。[正式项目结果](../output/local-product/repair-cycle-10/tikz-paper-native-wps-050/result/result.json)、[失败及关闭回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-050/result/renderer-report.json)。

050正式参考PDF与049参考PDF字节不同；用相同`pdftoppm -r 144 -png`路径实际新渲染后，4页参考PNG均与049 verifier留存PNG逐字节相同，都是1224×1584。初始诊断驱动的渲染子进程exit0，末尾因tuple／JSON list读回比较报错exit1；该失败保留，另用只读validator核对15个文件哈希、4对PNG与尺寸，exit0，未重跑或覆盖原图。执行链后补读还明确原`native_executable`字段实际是第二层wrapper，真正Mach-O的事后哈希另存，不能当作事前冻结快照。参考像素同一不改变050正式verify skipped，也没有产生050新WPS严格指标。[正式流水线独立审计](../diagnostics/repair-050-svg-ancestor-transforms/pipeline-audit.md)、[像素对照](../diagnostics/repair-050-svg-ancestor-transforms/reference-pixel-comparison.json)、[只读恢复验证](../diagnostics/repair-050-svg-ancestor-transforms/reference-pixel-validation.json)、[执行链补充](../diagnostics/repair-050-svg-ancestor-transforms/reference-execution-chain.json)。

数学搜索字符另做受控字体实验：只改049正常包的`word/settings.xml`，追加`m:mathPr/m:mathFont=STIX Two Math`，其他ZIP部件（含OMML和图形）同字节。独立UUID在真实WPS完成普通PDF、高清、1–4页导出，原生PDF与归档同字节，源／副本哈希不变，导出后测试文档已关闭。该会话关闭证据仅覆盖此诊断，不替代随后正式050的关闭回执。[实验绑定](../diagnostics/wps-math-font-050/manifest.json)、[操作员及关闭审计](../diagnostics/wps-math-font-050/gui-export-audit.json)。

后验确认实际PDF仍使用DejaVuMathTeXGyre，没有STIX资源；三个公式字形的ToUnicode仍映射FFFD，逐页替代字符数为[3,0,0,0]。故只证明本输入的settings-only选择未生效，没有测试到STIX实际渲染，不能说STIX字体本身失败，也不支持改产品默认。原严格verifier无阈值或regions覆盖，实际exit1；4页F1仍为0.3184377558／0.0285207517／0.6692006674／0.7627668623，均值**0.4447315093**，4页视觉及第1页可搜索文字失败。新生成的4张参考及4张候选PNG与049分别逐字节相同。[实际字体与严格后验](../diagnostics/wps-math-font-050/post-export-analysis.md)、[绑定和8张PNG对照](../diagnostics/wps-math-font-050/post-export-analysis.json)、[原严格报告](../diagnostics/wps-math-font-050/stix-050-verification/report.json)。

两项被怀疑“正文丢失”的golden差异也做了正常CLI证据核对：`ad395e60f7faad07`的and及后句保留，差异涉及源italic组中真实空行的分段；`ae6612d37618eb58`已报首差异是正文apostrophe从U+0027到U+2019，整句保留。后者只解释已报首差异，没有据此声称整case全部相同；没有回退合法分段或修改golden追过。[原生正文及边界核对](../diagnostics/native-text-loss-050/report.md)。

050独立交付证据聚合已实际运行exit0并读回，`all_requested_delivery_gates_passed=false`；exit0仅表示绑定和失败状态核对完成。冻结源码／release、常规测试、两个输入包未变和各次测试文档关闭记录核对通过；严格golden、正式WPS导出与总验收、数学字体诊断及历史真实WPS严格报告均不通过，7条warning仍在。新增祖先变换几何尚无真实WPS专项渲染，真实WPS保存文字／公式／原生图形编辑后的LaTeX回读也尚未验证。没有部署，完整交付目标仍未达成。[050最终交付检查](../diagnostics/repair-050-svg-ancestor-transforms/delivery-validation.json)、[真实执行及退出回执](../diagnostics/repair-050-svg-ancestor-transforms/delivery-check-run.json)。

全部Cargo结束后的050 target收尾仅用一次`rmdir`删除空`target/debug/incremental`：确认父路径无symlink、inode稳定、目录为空，两轮全局活动consumer均为0，lsof无占用。实际删除**0个文件、0 logical bytes**，不声称回收空间；3782个冻结输入和12个保护文件前后相同，debug／release及047–050归档均保留。没有扩大到其他target缓存或历史证据。[050空目录清理回执](../diagnostics/target-cleanup-050-empty.json)、[只允许空目录rmdir的脚本](../diagnostics/cleanup_target_empty_050.py)。
