# 第四轮验收：全宽公式与边栏图注修复

日期：2026-11-29。**产品总验收未通过。** 三份已曝光项目均已完成转换、真实 macOS WPS 导出和差异检查，但严格机器验收与最终产品验收均为 **0/3**。本轮确认了局部修复，不能据此声称“上传完整 LaTeX 项目后一键可靠转换”已经达成。

来源：[正式重跑批次](../output/holdout-v2/native-retest-cycle4-20261129-retry1/batch-report.json)、[本轮摘要与第三轮对照](../output/local-product/repair-cycle-4/retest-summary.json)、[独立结论复核](../output/local-product/repair-cycle-4/acceptance-verdict-review.json)。

## 真实目标导出与原门槛

| 项目 | 参考页数／本次 WPS 页数 | 第三轮 mean ink F1 | 本次 mean ink F1 | warning／已报告降级条目 | 严格验收 |
| --- | --- | --- | --- | --- | --- |
| ACM sigconf | 6／9 | 0.376574 | 0.376574 | 12／11 | 未通过 |
| REVTeX APS | 7／10 | 0.326480 | 0.329605 | 37／38 | 未通过 |
| Tufte handout | 5／6 | 0.288355 | 0.276980 | 13／14 | 未通过 |

三例的 prepare、reference、convert、render、verify、metrics 阶段均完成。verify 阶段的 passed 只表示验证器执行成功；其内部版面与搜索文字检查仍为 false。原阈值未放宽：144 dpi、1 pt 容差、逐页 ink F1 至少 0.90、平均至少 0.95，文字 coverage 与 precision 至少 0.995，且页数、纸张、结构等检查须通过。Tufte 整体版面 F1 下降，不能把本轮概括成全稿保真改善。

mean ink F1 只对按页序可配对的页面求平均，额外页面不计入该均值；页数差异另行直接判为失败。因此，表中均值不能掩盖未配对页面。来源：[验证器配对与均值实现](../scripts/verify_pdf_replica.py)。

目标应用回执绑定 WPS 12.1.29697、build 29697，三份输入 DOCX 导出前后哈希一致。该证据只覆盖本机 macOS WPS，没有 Microsoft Word 或跨平台验收。来源：[三例摘要](../output/local-product/repair-cycle-4/retest-summary.json)、[验收标准与代码位置](../output/local-product/repair-cycle-4/acceptance-criteria-audit.json)、[独立批次完整性检查](../output/local-product/repair-cycle-4/independent-review/retry1-batch-integrity-20261129T035031.778021Z.json)。

## 两项修复的实际边界

REVTeX 的 widetext 进入显式 LayoutRegion。正式 DOCX 中，eq:wideeq 位于单栏全宽区域，公式定位宽度为 10162 twips，之前和之后均有双栏区域；公式仍为原生 OMML，分节不嵌在区域内容控件内部。CUA 已在 WPS 第 5/10 页确认公式 (12) 跨满版心，之后恢复双栏。主任务亲自查看了原始截图。

Tufte 的 marginfigure／margintable 现在形成原生图表与图注。正式 helix 图注含普通文字及三个原生数学对象，没有把 caption／label 包装泄漏成实际图注正文；其后的灰底 Verbatim 样例仍保留源代码。主任务检查了本次导出 PDF 的实际图注。**图片仍从右侧边栏降级到正文，未恢复原边栏定位；本轮没有完成 Tufte 的现场 CUA。**

来源：[正式产物结构检查](../output/local-product/repair-cycle-4/artifact-check-retry1.json)、[旧产物反例](../output/local-product/repair-cycle-4/artifact-red-cycle3.json)、[主任务保存截图复查](../output/local-product/repair-cycle-4/root-cua-image-review.json)、[离线全页与关键页观察](../output/local-product/repair-cycle-4/visual-review/root-observations.json)、[widetext 修复记录](../output/local-product/repair-cycle-4/widetext/repair-record.json)、[边栏图表修复记录](../output/local-product/repair-cycle-4/margin-floats/repair-record.json)。

反向 LaTeX 导出也保留明确的支持边界：双栏 strip 中含脚注／尾注的区域会报错，因为真实编译反例证明 cuted 可在成功退出时吞掉脚注正文；无法安全回放到固定 article／report 的 marginfigure 原始源同样明确报错，不把有损结果当成功。margintable 可走普通 table 路径。来源：[反向导出修复记录](../output/local-product/repair-cycle-4/margin-floats/reverse-export-repair-record.json)、[真实编译与正文检查](../output/local-product/repair-cycle-4/root-latex-content-and-test-counts.json)、[独立代码复核](../output/local-product/repair-cycle-4/independent-review/review-resolution-20261129T022438.678984Z.json)。

## CUA 实际完成范围与阻塞

本轮采用新的专用 computer use 上下文。已观察到 REVTeX 的标题页和公式 (12) 关键视口；没有逐页、逐字或逐公式验完整份文档。最初命名为 revtex-wide-view.jpg 的截图实际仍是标题页 1/10，已保留并明确排除，不能以文件名证明定位成功。有效的公式截图为 revtex-wide-equation-confirmed.jpg，底栏 5/10。

随后 CUA 在滚动时报告应用状态变化，重取 WPS AX 状态连续超时；只读应用清单仍显示进程运行。独立三次进程采样为 100.0%、99.4%、99.5% CPU。**无响应原因不确定**，不能直接归因于输入文档、用户操作或某段转换代码。没有强退、重启、保存或关闭这个已有大量标签的 WPS 进程。Tufte 与 ACM 现场视口未观察，不能计作 CUA 已通过。

原 DOCX 在 REVTeX 关键视口显示缓存交叉引用“Section 0 on page 0, Table 3”；本次导出的 PDF 同处则显示“错误！未定义书签。”。这是两个不同阶段的显示结果，均不能当作有效引用；CUA 未更新字段或保存文件。

来源：[CUA 观察与覆盖边界](../output/local-product/repair-cycle-4/CUA/observations.json)、[输入前身份](../output/local-product/repair-cycle-4/CUA/input-before.json)、[输入后身份](../output/local-product/repair-cycle-4/CUA/input-after.json)、[原始截图清单](../output/local-product/repair-cycle-4/CUA/screenshot-manifest.json)、[主任务截图复查](../output/local-product/repair-cycle-4/root-cua-image-review.json)、[WPS 只读进程采样](../output/local-product/repair-cycle-4/CUA-recovery/wps-process-samples-during-final-cua.json)。Agent CUA 不计真人审阅，人工修复率与工时仍为 unknown／null。

## 尚未通过的内容与统计口径

ACM 的作者与机构前置区、teaser 图尺寸和位置、字体、书目分页与参考差异明显。本次目标 PDF 首图图注仍可提取出原始 caption 和 Description 命令包装。REVTeX 除交叉引用失效外，窄数字表仍拥挤；Tufte 的边栏图被放大移入正文，旁注落为页底脚注。主任务已查看三例参考与候选共六组全页缩略图，以及 REVTeX、Tufte 两张关键页原图；这属于离线版面检查，不冒充现场 CUA。

本次已识别数学为 94/94 OMML，无 image／raw 路径；实际全 story 对象为 ACM 8、REVTeX 48、Tufte 38。Tufte 上轮为 35，**对象数增加本身不能证明三条公式的完整语义均已恢复**，也不覆盖未识别数学。

字符多重集诊断为参考 56979 字符、候选 56114、缺额 2960、额外 2095；加权缺额约 5.1949%。这不是完整源构造缺失率、逐字可见漏字率或阅读顺序证明，额外字符不能抵消缺额。运行中 pypdf 报 CFF 字体解码依赖警告；字符诊断实际使用 pdfplumber，未做受控解码对照，因此该警告对字符诊断的影响不确定，没有通过安装依赖或改旧批次来抹去它。

来源：[本轮摘要](../output/local-product/repair-cycle-4/retest-summary.json)、[六组总览身份](../output/local-product/repair-cycle-4/visual-review/manifest.json)、[离线观察](../output/local-product/repair-cycle-4/visual-review/root-observations.json)、[ACM 本次目标 PDF](../output/holdout-v2/native-retest-cycle4-20261129-retry1/acmart-sigconf/target-export.pdf)、[解码警告边界说明](../output/local-product/repair-cycle-4/independent-review/retry1-audit-run-notes-20261129T035154.951519Z.json)。

## 工程测试与受评身份

Rust 排除 tex2word-goldens 后 71 个 suites，共 389 passed、0 failed、2 ignored；另显式运行真实 TeX 引擎测试 1 passed。CLI build、cargo fmt --check、git diff --check 通过。全 workspace 仍失败：golden 比较 496/496 有差异，未更新或归一化 golden 来消除失败。独立展开第三轮封存源码后，同一套测试也复现 496/496 差异；仅实际打印的前 40 条说明和 parts 已比较，剩余 456 条及实际 XML 未逐例对照，所以不能据同一失败总数声称本轮没有新增回归。

Python 首次全套 113 tests 中 111 通过，两项 EPS 测试在原 20 秒限制下超时。随后只对原两项、保留原限制重跑，2/2 通过、耗时 12.42 秒。超时根因不确定，不能表述为“首次全套一次通过”。来源：[完整测试摘要](../output/local-product/repair-cycle-4/test-summary.json)、[旧源码真实复现](../output/local-product/repair-cycle-4/cycle3-golden-baseline-20261129T022730.865394Z/result.json)、[旧新日志可比范围](../output/local-product/repair-cycle-4/independent-review/golden-log-comparison-20261129T023305.739078Z.json)。

第四轮冻结 manifest SHA-256 为 2b08cca7620349dc7107d56fd198516165295869e7aa5dd29c7fb69b2aefebd2，包含 3725 个源文件、28594633 字节、22 项工具／二进制。受评 converter SHA-256 为 8f049a1c029782c859cbe369c64b9163df574c573be630efb661a8f84e777aa0。重跑没有修改生产源码、转换器、输入模板、阈值或 renderer；没有声称 dirty tree 已提交。

首次批次三例因已有对话框保护导致 render failed／verify skipped，未被覆盖；保留 199 个文件。后续只读 CUA 与原生快照未见可取消对话框，同版本在新 retry1 目录成功导出；首次阻止的具体原因仍不确定。来源：[冻结清单](../output/local-product/repair-cycle-4/frozen-tooling/manifest.json)、[首次执行](../output/local-product/repair-cycle-4/batch-execution.json)、[失败执行保全](../output/local-product/repair-cycle-4/failed-execution-before.json)、[正式重跑执行](../output/local-product/repair-cycle-4/batch-retry1-execution.json)、[恢复诊断](../output/local-product/repair-cycle-4/CUA-recovery/observations.json)。

本轮三例已参与先前调试，只能算回归，不是新的盲测。第三轮另三例首次有记录评估为 0/3，不能把本轮局部改善追写成其通过。当前缺少新的通过样本与真人修复率证据，产品通用可靠性仍未被证明。来源：[第三轮结果与输入边界](repair-cycle-3-results.md)、[本轮冻结目的](../output/local-product/repair-cycle-4/frozen-tooling/manifest.json)。

## 最终完整性核验与验收状态

2026-11-29 12:09（Asia/Shanghai），最终核验报告完成并读回，SHA-256 为 7ae4d804f82922c34dae0ea5e8a3bdfead55280d0e93719cb4e16303fab85e93。508 项完整性检查通过、0 项失败，integrity_passed=true；由于 CUA 覆盖仍有三项 pending，整体 status=pending、passed=false，退出码为 2。这表示证据身份与保全检查通过，不表示产品质量或 CUA 全面验收通过。

CUA 记录了三份文档身份，确认实际观察一份（REVTeX 局部），完成所有要求视口的文档为零；ACM、Tufte 未观察，REVTeX 尚有未覆盖部分。五张原始 JPEG 与十五份 AX 记录的身份核验通过，其中只有 revtex-wide-equation-confirmed.jpg 可作为全宽公式局部版式证据。human_acceptance=false、whole_document_acceptance=false，产品质量验收保持 0/3。

冻结身份 61 项、四个历史目录 12 项、首次失败执行 26 项检查均通过；冻结源码、历史证据及首次失败目录的 199 个文件均未改动。最终核验未访问或重启 GUI，未修改生产源码或正式批次。来源：[最终完整性报告](../output/local-product/repair-cycle-4/integrity-checks/final-retry1-cua-status-integrity-20261129T040900.038711Z.json)、[执行回执与退出状态](../output/local-product/repair-cycle-4/independent-review/final-retry1-cua-status-result-20261129T040849.736086Z.json)。
