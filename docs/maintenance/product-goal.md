# 产品目标与可靠性验收边界

产品目标是：**用户上传完整 LaTeX 项目后，一键得到可在目标 Word/WPS 中可靠使用的 DOCX；无法完成时，得到可定位原因的失败结果。** 完整项目包括主文件、章节、项目内宏文件、图片、书目及其路径关系，不能只把单个 .tex 文件转换成功视为达成目标。

使用入口见[本地工作台](../features/local-product.md)和[完整项目转换与验收流程](../features/project-pipeline.md)。当前验证结果见[开发状态](development-status.md)。

## 默认交付语义 DOCX

默认路线是 native：标题和段落、列表、表格、公式、脚注、引用等应成为目标应用中可理解、可编辑的原生对象，并保持内容、层级及相互关系。默认行为必须围绕这一目标改进；仅生成可打开的文件或看起来相似的页面不构成语义转换成功。

pdf-layout 是单独选择的固定布局路线，用 PDF 坐标重建可见页面，存在自然重排和原生公式、表格语义限制。它可以作为用户明确选择的另一种交付形式，但不得用于替代 native 失败、并仍将结果计为 native 语义成功。两种模式的结果和限制应分别报告。

当前状态：runner 的 --mode 默认为 native；pdf-layout 明确单列。严格 native 机器验收会阻止已识别公式的 image/raw 回退，以及转换报告中的 warning/error。但识别范围和报告本身仍有限，不能据此证明所有源对象均已保留。来源：[project_pipeline.py](../../apps/latex2word/project_pipeline.py)、[blind_metrics.py](../../apps/latex2word/blind_metrics.py)、[PDF 布局构造器](../../apps/latex2word/pdf_to_positioned_docx.py)。

## 完整项目与依赖预检

产品应在转换前判断输入是否完整且可构建，明确主文件、引擎、项目内外依赖、字体、书目和额外构建步骤。缺失文件、路径冲突、编码问题、多主文件歧义和不支持的构建需求应有具体诊断；不能靠静默忽略依赖或改写源码掩盖问题。需要用户补充信息的情况，应返回可行动的缺失项。

当前状态：本地目录和 ZIP 会暂存、核对文件清单与哈希；路径、文件类型、大小和条目数有约束。主文件可显式指定，仅在唯一候选时自动选择；引擎可指定或按现有线索判断。参考编译保存日志与 .fls 实际依赖及 SHA，在最多 8 遍 TeX 中检查辅助状态收敛，并处理现有 bibtex/biber 分支、默认 MakeIndex 索引及已声明的 glossaries 术语表。辅助输入、产物和日志另存哈希，具体范围见[索引和术语表的参考构建](../features/reference-auxiliary-builds.md)。

这些构件尚不等于完整静态依赖预检或任意 LaTeX 项目构建器。当前不会自动安装宏包、修复源码，或通用解释 latexmk 配置、自定义排序选项及任意额外步骤。产品仍需补齐构建计划、依赖诊断和支持边界。来源：[project_pipeline.py 的 prepare()/detect_main()/compile_reference()](../../apps/latex2word/project_pipeline.py)。

## 无静默降级

产品应为不支持的命令、宏包、对象和关系给出明确结果：正确转换、用户事先认可的降级，或可诊断失败。丢字、丢公式、漏图、表格变平、引用关系失效，以及把源内容当普通文字残留，均不能在没有报告的情况下被记为成功。

报告需要说明受影响的位置、对象、原因和影响范围。失败案例也应保留可检查产物，帮助区分源项目不能编译、转换器不支持和目标应用显示异常。产品验收不能只检查“报告中没有错误”，还需要独立检查源对象与结果的对应关系。

当前状态：已有转换报告、结构/文字诊断和阶段日志；严格验收对已报告 warning/error 和已识别公式回退设置门槛。**完整源对象丢失率仍为 unknown，未报告降级状态仍为 unknown**，因为尚无完整的 source-object oracle。证明无静默降级仍是待完成能力。来源：[blind_metrics.py 的 summarize_conversion()/aggregate_cases()](../../apps/latex2word/blind_metrics.py)。

## 用真实目标应用验证

可靠性声明必须绑定实际目标应用及版本。DOCX 应由该目标应用打开和导出，再检查页面、文字、结构与可编辑性；仅由另一渲染器生成的相似 PDF 不能代表目标应用已验证。不同应用、平台或版本的结果不能相互代替。

视觉检查用于发现分页、位置、字形和布局差异，文字检查用于发现内容差异，结构检查与人工审阅用于判断可编辑语义。它们分别提供证据，不能把某一项分数直接解释为完整语义正确或逐像素一致。

当前状态：默认适配器使用 macOS 真实 WPS 导出，并检查输入/输出哈希、应用身份、PDF 页数及回执；未知对话框、权限或验证问题会失败。支持显式外部 renderer 命令，但仓库尚无实际 Word 导出适配器。回执是本地适配器报告，并非密码学意义的真实应用证明。

当前 verifier 已进行页面、尺寸、文字和 DOCX 结构检查，native 文字检查包含 OMML 等内容。机器通过后仍需人工审阅显示、可编辑性和语义。来源：[WPS 适配器](../../apps/latex2word/export_wps_pdf.py)、[macOS Accessibility worker](../../apps/latex2word/export_wps_pdf_macos.py)、[verify_pdf_replica.py](../../apps/latex2word/verify_pdf_replica.py)、[project_pipeline.py](../../apps/latex2word/project_pipeline.py)。

## 失败必须可诊断

一次操作应留下明确的阶段、错误、日志和产物身份，使用户能回答“失败在哪里、缺什么、能否继续、需要改什么”。失败不能被包装成成功，也不能因为后续生成了 DOCX 而覆盖前面的构建失败。输出身份还应足以把审阅结论关联到那一次转换。

当前状态：本地 runner 记录 prepare、reference、convert、render、verify、metrics 六阶段及 run provenance。机器判断、人工判断和最终验收分开；参考构建失败时，即使 native 留下诊断 DOCX，也不能整体验收。review 可导入绑定输入树、DOCX、参考 PDF 和目标导出 PDF 哈希的人工记录，不重跑转换。

人工未审阅或未计时必须保留未知值。机器通过不能自动变为最终通过；产物身份改变时，既有人工结论不得继续使用。来源：[project_pipeline.py 的 _run_project()/validate_review()/adjudicate()](../../apps/latex2word/project_pipeline.py)、[blind_metrics.py](../../apps/latex2word/blind_metrics.py)。

## 可靠性需要冻结语料与全样本证据

可靠性必须由可复核的输入、执行环境、全样本统计和人工证据支持。验收语料应在本轮调试前冻结原始输入及哈希，记录选择依据和首次暴露；不得看到失败后删改输入，再把同一输入的复测当成首次盲测。公开示例是否在模型或维护者历史上出现过通常无法证明，必须明确这一限制。

所有尝试均进入统计分母，包括准备、编译、转换、目标导出和验证失败。机器通过率、最终通过率、人工覆盖率、已审阅修复率、全样本修复率边界和修复耗时应分别披露；未审阅不是无需修复，未计时不是零分钟。应用、模式和环境也应随结果列明。

当前状态：blind-v1 冻结清单记录输入文件及树哈希；batch 校验清单并在每例开始前写全局暴露记录，相同输入再运行标为 retest。普通 project 入口不会自动登记冻结语料的暴露，因此受控盲测应使用 batch。人工 review 导入不新增转换暴露。来源：[语料与冻结边界](blind-corpus.md)、[manifest](../../corpus/blind-v1/manifest.json)、[project_pipeline.py](../../apps/latex2word/project_pipeline.py)。

## 当前交付与待完成范围

| 范围 | 当前已实现的本地构件 | 达成产品目标仍需完成 |
| --- | --- | --- |
| 输入与作业 | 可信目录/ZIP 的 project/batch 入口；本机 loopback HTTP 上传工作台、持久化串行队列、阶段进度、诊断与下载 | 经过真实项目验收的交付体验；面向不可信上传者的服务部署、隔离和运维 |
| 安全边界 | ZIP 路径/类型/容量检查，参考构建关闭 shell escape 并限制 TeX 文件读写策略 | 不可信 TeX 的强隔离、资源限制及服务侧安全设计；现有检查不能称为恶意输入沙箱 |
| 项目构建 | 主文件和引擎选择、参考编译、现有书目分支、实际依赖记录 | 完整依赖预检、更广的构建步骤支持及具体缺失项诊断 |
| 转换质量 | 默认 native、转换报告、当前已识别回退和警告门槛 | 更完整的源对象对应检查和无未报告降级的证据 |
| 目标应用 | macOS WPS 导出适配器、外部 renderer 接口、现有差异验证 | 实际 Word 适配器及跨平台、跨版本目标验证 |
| 验收与可靠性 | 冻结批次、暴露记录、全样本汇总、哈希绑定人审导入 | 足量且未用于调试的项目证据、人工语义审阅和可支持声明的统计结论 |
