# 第二轮内容修复与原生复测

日期：2026-11-28。本轮已实现下述定点修复，并用同一冻结版本重新运行 ACM、REVTeX、Tufte 三个完整项目。三例均为**已曝光回归集**，不是新盲测。首次结果、输入和验收阈值未因本轮修复而替换。

**严格机器验收和最终产品通过仍为 0/3。** 三例六个阶段均执行完成，解决了先前 ACM 转换和 REVTeX 参考编译的阻塞，但不能据此声称“任意完整 LaTeX 项目一键可靠转 Word”已经完成。来源：[正式批次及 aggregate](../output/holdout-v2/native-retest-cycle2-20261128/batch-report.json)。

## 实际实现

1. **ACM 书目。** 识别 bibitem 标签和 key 之间的 TeX 注释换行；递归剥离 bibfield/bibinfo 的元数据包装并保留可见内容；保留书目标题中的零参数 TeX/LaTeX 名称。本次成功编译生成的 BBL 有 40 条，派生转换树注入相同 SHA 的 BBL，转换器报告确认使用，DOCX 有 40 个 bib_ 书目书签。逐条存在不等于逐条内容和引用样式完整。
2. **EPS 参考编译及嵌图。** 在三遍参考编译中按实际失败诊断补建项目内 EPS，借助 fls 唯一定位省略路径的来源；固定 argv、关闭 shell escape、不执行日志中的 Command，输出限定 reference-build。修正 Ghostscript 参数、无 showpage 和无 EPSF 标记时的边界裁切。正式 REVTeX 参考编译成功，4 个 EPS 补建和 4 个 DOCX 媒体均有记录；原项目不变。这四个输入原本就是 Test Figure 占位资源，只证明这些原资源恢复，不能证明任意 EPS 或图像语义保真。
3. **Tufte 字面代码与数量。** 增加 Verb 的字面参数解析，保护 Verbatim 不被宏收集/展开误执行，保留控制词参数边界；区分 units 的可选量值与 siunitx 的选项。另补正文假包声明、未启用条件、未选选项和条件选项组合的反例。依赖判断是有深度/大小限制的保守静态判断，不能当作任意宏包程序的执行器。
4. **REVTeX 原生公式。** 按本机 revsymb4-2.sty 定义处理 alt/agt，并把 openone 转为可编辑的 double-struck 1。完整复杂公式有真实红绿回归；openone 保留语义，不复刻原 TeX 叠字的精确字距。未改回退统计规则，也未把公式换成图片。
5. **可观察的边注降级。** sidenote/marginpar/marginnote 仍降为页底脚注，但现在产生具体 warning；普通 footnote 不误报。降级诊断匹配也补上 degraded，保留实际消息。此项是补报，尚未恢复旁注位置。

来源：[书目修复记录](../output/local-product/repair-cycle-2/bibliography/repair-record.json)、[书目名称有效红](../output/local-product/repair-cycle-2/bibliography-tex-logos-red-valid.log)与[绿](../output/local-product/repair-cycle-2/bibliography-tex-logos-green.log)、[EPS 真实参考回归](../output/local-product/repair-cycle-2/eps-final-green.log)、[EPS 嵌图回归](../output/local-product/repair-cycle-2/eps-embedding/revtex-regression-final.json)、[Tufte 修复记录](../output/local-product/repair-cycle-2/tufte/repair-record.json)、[units 范围与局限](../output/local-product/repair-cycle-2/units-scope.md)、[公式修复记录](../output/local-product/repair-cycle-2/revtex-math/repair-record.json)、[边注记录](../output/local-product/repair-cycle-2/layout-analysis.md)、[降级统计红](../output/local-product/repair-cycle-2/degradation-metrics-red.log)与[绿](../output/local-product/repair-cycle-2/degradation-metrics-green.log)。

子任务中的文件 SHA 是当时的中间快照；后来有统一格式化、边注、units 范围和书目名称修复。它们不冒充正式评测身份，以本文的最终冻结清单为准。bibliography-tex-logos-red.log 最初因测试字符串转义错误失败，不作为行为红证据；有效行为红是上述 red-valid 日志。

## 正式复测结果

| 已曝光样例 | 参考 / WPS 页数 | 报告 OMML 路径 / raw | DOCX 的 m:oMath 对象 | warning | 已报告降级条目 | 比较页 mean ink F1 | 严格验收 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| ACM sigconf | 6 / 15 | 8 / 0 | 8 | 10 | 11 | 0.327272 | 未通过 |
| REVTeX APS | 7 / 16 | 48 / 0 | 46 | 36 | 39 | 0.262795 | 未通过 |
| Tufte handout | 5 / 7 | 35 / 0 | 35 | 12 | 15 | 0.184170 | 未通过 |

prepare/reference/convert/render/verify/metrics 均为 3/3 执行完成。verify 阶段正常完成不等于其内部质量检查通过；三例 visual_layout 和 searchable_text 均不通过。上述 mean ink F1 是验证器比较页的诊断值，不能脱离页数不一致的失败解释为整份文档已相似。

三个有效报告记录 91 个已识别公式节点走 OMML 路径，image=raw=0；实际 XML 有 89 个 m:oMath 对象，二者不是同一计数口径。零已识别公式回退不证明全部源公式被识别、公式语义全部正确或文档版面正确。首次仅两份有效指标报告、共 80 个识别节点，本次增加 ACM 并改变 REVTeX 解析数量，不能把 2/80 与 0/91 当成固定分母的改善率。

当前已报告降级合计 65 条，含 warning 和信息级的栅格化消息，不是 65 个互异源对象，也没有完整源对象分母可计算“总降级率”。新增边注消息会增加显式降级统计，不能用 warning 下降量替代质量判断。

字符多重集诊断覆盖 3/3：参考字符 56,979，候选 56,134，缺 2,956、多 2,111；两者不能相互抵销。加权缺字诊断为 5.19%，**不是源对象缺失率**，也不能证明阅读顺序或实际可见性。Tufte 缺字诊断由首次 1,171 变成本次 1,207，mean ink F1 也没有改善；局部内容恢复没有变成整份指标改善。

真人结论审阅为 0/3，人工修复率与工时仍 unknown/null；0–100% 只是未知样本的全样本上下界。Agent、XML 抽查和 CUA 不计真人审阅。来源：[aggregate](../output/holdout-v2/native-retest-cycle2-20261128/batch-report.json)、[ACM 指标](../output/holdout-v2/native-retest-cycle2-20261128/acmart-sigconf/metrics.json)、[REVTeX 指标](../output/holdout-v2/native-retest-cycle2-20261128/revtex-apssamp/metrics.json)、[Tufte 指标](../output/holdout-v2/native-retest-cycle2-20261128/tufte-handout/metrics.json)、[首次历史报告](../output/holdout-v2/native-first-20261128/batch-report.json)。

## 仍然阻止可靠交付的问题

- ACM 和 REVTeX 的类隐含双栏没有进入布局元数据；类/def 里的实际版心和字体也没有完整进入 Writer。三份默认单栏与参考结构明显不同。正确切口是带来源、可核验的已求值 layout metadata；不能简单拼接全部 cls/def 再正则扫描，否则未激活的条件布局也可能被误用。
- Tufte 旁注仍为脚注，marginfigure、字体/大小写行为和 lipsum 等仍未完整支持；图尺寸、页边布局和分页均有明显差异。
- ACM citation style 仍错误推成 author-year：类文件明确选择 acmnumeric，而 BBL 标签推断没有尊重它。恢复 40 个条目和两个技术名不代表书目整体保真。
- REVTeX 还有 onlinecite、特殊 citation key、widetext、ruledtabular 等未支持/降级。联系宏、交叉引用和书目中的可见噪声也不能因 raw 数为零而忽略。

来源：[布局根因与后续切口](../output/local-product/repair-cycle-2/layout-analysis.md)、[独立核查](../output/local-product/repair-cycle-2/independent-audit.md)、各例 conversion-report.json 和上述正式指标。

主任务另已离线查看三例全部参考/候选页的缩略总览；它们支持布局仍明显不同的观察，不支持逐字或逐公式完整验收。来源：[六组总览清单](../output/local-product/repair-cycle-2/visual-review/manifest.json)。

## 测试与冻结身份

- Rust 七个相关包：50 个 test-result suite，295 passed、0 failed、1 ignored；不是全 workspace 数字。
- Python scripts 全量回归：93 passed，含 8 个实际 TeX/EPS 参考编译场景；特定环境下实际运行的范围以原始日志为准。
- CLI 最终重建、cargo fmt --all -- --check、git diff --check 均通过。

来源：[测试汇总与日志 SHA](../output/local-product/repair-cycle-2/test-summary.json)。测试通过不是产品保真验收通过。

冻结于 2026-11-28T13:40:47.596589Z，执行源码 3,716 文件、28,443,652 字节，工具/二进制 20 项。转换器 SHA-256：4811a942e14a2ffa11beac257e3182e13fa91beff3a3088b767d6704ed01f5b7；dirty source tar SHA-256：f86ab551d7cab157ab950aaa239bb7eebc5aef3325a8954e48d0adfd65a3961f。没有声称这份 dirty tree 已 commit。来源：[冻结清单](../output/local-product/repair-cycle-2/frozen-tooling/manifest.json)、[实际运行 provenance](../output/holdout-v2/native-retest-cycle2-20261128/run-provenance.json)。

正式结果位于独立新目录 native-retest-cycle2-20261128，仍采用 native 默认模式和原验收门槛，没有用整页图片或 pdf-layout 替代原生结果。现有目标应用证据仅覆盖本机 macOS WPS，不外推为 Microsoft Word 或跨平台验证。

## 本轮真实 WPS CUA 抽查

已用新上下文的 Agent computer use 打开三份正式 DOCX，只读查看且未保存。正文没有通过 AX 暴露，因此内容观察使用真实 WPS 截图；没有拿导出 PDF 或 DOCX XML 代替 GUI。主任务随后亲自查看了保存的全部七张截图，并独立核对截图字节、MIME、SHA 和三份 DOCX 的当前身份。

| 抽查项 | 实际观察 | 范围与限制 |
| --- | --- | --- |
| Tufte 五个长度 | WPS 状态页 5/7 可见 8 1/2 inches、11 inches、6 1/2 inches、3/8 inches、2 inches | 数值恢复；表格文字仍有挤贴，不是表格版式通过 |
| Tufte 字面代码 | marginfigure、includegraphics、caption、end 代码样例，以及 margintable 说明可见；状态页 1/7 可见 newthought 字面示例 | 相邻代码视口滚动后状态栏仍为光标页 5/7，不另推定每段的实际页面；不能证明代码字体或整体格式等价 |
| REVTeX 四媒体 | WPS 状态页 9/16 可见 Test Figure、Wide Test Figure，页 12/16 可见 Clip A Frame、Clip B Frame | 确认这四份输入占位资源实际显示，不外推科学图像语义或视频功能 |
| ACM 书目名称 | WPS 状态页 14/15 可见 LaTeX: A Document Preparation System | 只确认这一条显示；TeX Users Group 在本次视口中未观察到，不能据此判定缺失 |

抽查同时确认了尚未解决的问题：WPS 状态栏仍提示缺失字体；Tufte 实际 marginfigure 的图注可见原始 caption 命令包装和数学定界符，REVTeX 的视频图注也仍有 setfloatlink/caption/label 包装及 Video ??。这些实际图注与文档中有意展示的代码样例必须分开判断，不能因样例字面内容恢复而忽略实际图注错误。Tufte 原源文件的实际图注与随后 Verbatim 样例分别位于第 151 行与第 159 行附近。

CUA 没有打开 About 核验 WPS 版本，现场版本为 not_observed；前文 12.1.29697 来自正式导出回执，二者来源不同。本次未进行整份逐页验收，也不计真人审阅，不改变 manual review、人工修复率或最终验收。

来源：[CUA 观察记录](../output/local-product/repair-cycle-2/CUA/observations.json)、[原始 AX](../output/local-product/repair-cycle-2/CUA/raw-ax.json)、[七张原始 JPEG 清单](../output/local-product/repair-cycle-2/CUA/screenshot-manifest.json)、[独立证据身份核对](../output/local-product/repair-cycle-2/CUA/evidence-integrity.json)、[Tufte 图注与代码视口](../output/local-product/repair-cycle-2/CUA/tufte-literal-code-context.jpg)、[REVTeX 视频图注视口](../output/local-product/repair-cycle-2/CUA/revtex-page12-figures.jpg)、[Tufte 原源文件](../corpus/holdout-v2/projects/tufte-handout/sample-handout.tex)、[查看前后文件身份](../output/local-product/repair-cycle-2/CUA/input-after.json)。

## 最终完整性核验

CUA 停止界面操作后，于 2026-11-28T14:02:01Z 执行最终只读核验，结果 passed=true：3,716 个执行源文件没有缺失、新增或内容漂移，20 项工具及冻结副本匹配；三例原始输入、暂存输入、派生源不变检查和 18 项指标/阶段产物身份核对均通过。首轮历史目录仍为 140 个文件，集合哈希与基线一致。本机工作台 API 返回 HTTP 200，核验时没有 running/queued 作业。

这里的 passed 只表示工具、输入和证据的对应关系完整，**不改变三例严格验收 0/3 的结论**。来源：[最终完整性记录](../output/local-product/repair-cycle-2/final-integrity.json)、[核验脚本](../output/local-product/repair-cycle-2/verify_integrity.py)、[独立审计](../output/local-product/repair-cycle-2/independent-audit.md)。
