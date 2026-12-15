# 完整 LaTeX 项目转换与验收流程

产品目标、当前交付边界与可靠性证据要求见 [产品目标与可靠性验收边界](../maintenance/product-goal.md)。

目标是“上传完整 LaTeX 项目后一键可靠转换”：保留主文件、章节、宏包、图片和书目之间的关系，生成 DOCX，再用真实目标应用导出 PDF，依据差异和人工审阅决定交付。当前提供面向**可信本地目录或 ZIP** 的评估流程，由 [apps/latex2word/project_pipeline.py](../../apps/latex2word/project_pipeline.py) 串联；另有[本机 loopback HTTP 上传工作台](local-product.md)，提供 ZIP 上传、串行队列、阶段进度和结果下载。当前尚未提供公网作业平台、恶意 TeX 沙箱、自动修复引擎或普遍可靠性保证。

当前实测结果见[开发状态](../maintenance/development-status.md)。

## 两种模式的边界

| 模式 | 输入与产物 | 可编辑性与限制 |
| --- | --- | --- |
| native（默认） | Rust tex2word convert 读取项目主文件，生成语义 DOCX 和转换报告 | 面向原生 Word 段落、列表、表格和 OMML；实际保留程度依赖转换结果。公式图片/原始 LaTeX 回退以及 warning/error 会阻止当前严格机器验收。重排可能改变分页。 |
| pdf-layout | 整个项目先编译参考 PDF，再用 pdf_to_positioned_docx.py 生成固定布局 DOCX | 按 PDF 坐标放置可见文字，图形和不支持字形可局部栅格化。原生 OMML 与原生 Word 表格均为 0；修改后不具备语义文档的自然重排。视觉相似不能证明公式或表格语义完整。 |

pdf-layout 不能替代 native 的语义正确性证明。layout-profile 默认 portable；wps-mac 是针对 macOS WPS 的位置校准选择，仅影响 pdf-layout，不表示所有 WPS/Word 版本通用。两种模式都须经真实目标导出与差异检查。实现见 runner 的 _run_project() 与 [PDF 布局构造器](../../apps/latex2word/pdf_to_positioned_docx.py)。

### 原生模式的版式校准

`--mode native` 默认使用 `--native-layout reference`。有参考 PDF 时，流程先校准参考文献，再从参考页测量字体、段落、分栏、图表与脚注等属性。测量结果用于调整原生 Word 对象，不会把每行固定到页面坐标上。证据不足的步骤会跳过。可以用 `--native-layout source` 跳过第二步，比较同一项目校准前后的变化。`source` 仍保留先前的书目处理和参考文献校准。

在 `result/result.json` 的 `conversion_input.native_layout` 中可以核对各步骤的状态、跳过原因和改动的部件。仅当第二步实际写入改动时，流程才保留 `result/native-before-layout.docx` 作为校准前的副本。最终文档是 `result/converted.docx`。

参考 PDF 和真实导出 PDF 都可用时，指标阶段还会生成 `result/native-comparison.json`，记录文本覆盖、短语所在页与位置、字体和字形比较。重复短语、跨栏空隙以及缺少字形证据的情况会限制这些指标的解释范围。页数相同不能证明段落和浮动体在页内的位置正确。请同时检查 `acceptance-report.json` 和逐页对照，编辑后重排另见 [WPS 验证方法](wps-renderer.md#验证编辑后重排)。

## 环境准备

在仓库根目录用 uv 同步 Python 环境，然后单独构建 Rust 转换器。

~~~bash
uv sync --locked --python 3.12
cargo build --locked --release -p tex2word-cli
uv run --locked python apps/latex2word/project_pipeline.py --help
~~~

还需要：

- 项目要求的 TeX 发行版、类、宏包、字体，以及 pdflatex、xelatex 或 lualatex。参考构建按实际生成的控制文件调用 bibtex/biber、makeindex/makeglossaries；辅助构建范围和限制见[索引和术语表的参考构建](reference-auxiliary-builds.md)。当前 runner 不会自动安装包、改源码选项或解释任意自定义构建脚本。
- 若参考编译实际请求本地 EPS 依赖，还需要 epstopdf 和 Ghostscript（gs）。runner 在各遍 TeX 编译中都可识别 epstopdf 缺失产物诊断，以 .fls 核对省略目录的来源，在 reference-build/ 内显式生成 PDF 后重试；TeX shell escape 保持关闭。原项目和未引用的 EPS 不改动，非 EPS 错误仍失败。自定义 epstopdf 输出规则、外部 EPS 和无法唯一解析的同名依赖不在这一补建路径的支持范围内。
- Poppler 的 pdftoppm，由 PATH、环境变量 PDFTOPPM 或参数 --pdftoppm /absolute/path/to/pdftoppm 指定。
- 默认目标导出要求 macOS、/Applications/wpsoffice.app 中的真实 WPS，以及该 Python 进程所需的系统辅助功能权限。遇到权限缺失、未知对话框或无法验证导出时，适配器会失败；不能把其他渲染器的 PDF 标为 WPS 导出。

来源：[Python 依赖清单](../../pyproject.toml)和[锁定版本](../../uv.lock)、[WPS 导出适配器](../../apps/latex2word/export_wps_pdf.py)、[Accessibility worker](../../apps/latex2word/export_wps_pdf_macos.py)，以及[参考构建](../../apps/latex2word/pipeline/reference.py)和[导出命令](../../apps/latex2word/project_pipeline.py)。这些准备说明不是自动安装或跨平台支持已验证的声明。

## 运行完整项目

如果希望从浏览器上传，使用同一个已配置依赖的 Python 运行下列命令，然后打开 http://127.0.0.1:8765。页面会调用本文同一条 native 流水线，保留正式结果与未知的人审字段；具体约束见[本地工作台指南](local-product.md)。

~~~bash
uv run --locked python apps/latex2word/project_server.py --port 8765 --converter target/release/tex2word
~~~

替换下例输入路径。main 相对项目根；out 必须是**尚不存在的新目录**，且不能位于输入目录内部。显式指定 release 转换器，避免误用默认 target/debug/tex2word：

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py project \
  /absolute/path/to/trusted-project \
  --main main.tex \
  --engine xelatex \
  --converter target/release/tex2word \
  --mode native \
  --out output/project-native-001
~~~

ZIP 入口使用同一组参数，例如压缩包内有 paper/main.tex：

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py project \
  /absolute/path/to/trusted-project.zip \
  --main paper/main.tex \
  --engine pdflatex \
  --converter target/release/tex2word \
  --mode native \
  --out output/project-zip-001
~~~

省略 main 时，仅在候选 .tex 中恰好找到一个活跃 documentclass 时自动选择；多候选或零候选要求明确指定。ZIP 保留顶层目录，不会静默改变项目根。目录/ZIP 先暂存并检查文件清单和哈希。上限为 10,000 个文件/归档条目和 512 MiB；拒绝目录符号链接、非普通文件，以及 ZIP 绝对路径、..、反斜线、盘符、重复路径和非普通条目。这是可靠暂存检查，不能据此宣称恶意 TeX 安全隔离。实现见 snapshot()/extract_zip()/prepare()/detect_main()。

省略 engine 时优先读 TeX program 指令，其次按 fontspec/xeCJK/ctex 线索选择 xelatex，其余默认 pdflatex；冻结批次使用 manifest 的 main/engine。参考构建关闭 shell escape，设置受限的 TeX 文件读写策略，按辅助文件状态最多执行 8 遍引擎；每遍检查 .bcf 与各 .aux 中的书目任务，以及索引和术语表输入，变化时补建并继续 TeX。目录、索引、术语表和引用状态稳定后才结束；超过上限或最终仍有 runner 能识别的未解析引用/书目警告会失败。其他构建需求不会自动修复。

当前参考与转换共用 SOURCE_DATE_EPOCH=315532800、FORCE_SOURCE_DATE=1、TZ=UTC，以固定评测日为 1980-01-01。固定参考与候选的日期环境可以减少日期差异对比较的影响。

## 转换 → 目标应用导出 → 差异检查

每例记录 prepare、reference、convert、render、verify、metrics 六个阶段：

1. 参考编译在暂存项目定位主文件，产物写入独立 reference-build/，保存 .fls 解析出的依赖与 SHA。
2. native 调 Rust 转换器；若本次参考编译成功且生成主文件对应的传统 BibTeX .bbl，先复制为独立 conversion-project/，只在该副本的主文件目录中替换/排除冲突 .bbl，再交给转换器。原暂存项目与输入树哈希不变；conversion_input 保存派生树清单、书目 SHA、来源、选择理由和被排除文件身份，并核对转换报告确认使用该 .bbl。reference 失败时不注入半成品，外部提供 PDF 也不推断书目来源；没有权威生成书目时，多份现有 .bbl 会明确失败，不能悄悄回退。不支持的 biblatex 结构化 .bbl、空/无法识别条目也明确失败。pdf-layout 读取成功参考 PDF。两种模式保留 DOCX、转换报告和日志；参考失败时 native 仍可能留下诊断 DOCX，但不能整体验收，pdf-layout 缺少成功参考则不能转换。
3. 默认由真实 macOS WPS 导出 PDF，核对 DOCX 未变，再校验应用标识/版本、输入/输出 SHA、页数回执。回执是本机适配器报告，不是桌面应用的密码学证明。
   用户要求矫正原生版时，当前 Agent 以本轮 DOCX 和 WPS 导出为基线，按[原生 DOCX 排版迭代 SOP](../../sop/README.md)编辑候选并复验。
4. 比较参考与同一个 DOCX 的目标导出 PDF，分别记录视觉、可搜索文字、DOCX 结构，再统计转换器报告的语义降级。

验收实现为 [verify_pdf_replica.py](../../apps/latex2word/verify_pdf_replica.py)。runner 使用默认门槛：144 dpi、1 pt 邻域容差、每页 ink F1 ≥ 0.90、全页平均 ≥ 0.95、文字覆盖率/精确率 ≥ 0.995；还检查页数、纸张尺寸和结构。native 加 native-semantic-text，把 OMML 与脚注/尾注/页眉页脚计入 DOCX 原生文字。字符计数不能证明阅读顺序或公式语义，ink F1 不是逐像素相同；实际报告保存阈值与输入 SHA。

阶段 status: passed 说明该阶段完成并产出结果，例如 verify 可正常生成 passed: false 的差异报告；不能只数“阶段运行成功”当产品通过。失败和依赖缺失均保留，未执行阶段记为 skipped，不从分母删除。

其他目标应用通过无 shell 的 JSON argv 模板接入；必须有 {input}/{output}，应通过 {report} 产生绑定本次文件的回执。在已部署对应 Word 适配器时，可用：

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py project \
  /absolute/path/to/trusted-project \
  --main main.tex \
  --converter target/release/tex2word \
  --renderer-command '["/absolute/path/to/export-word", "{input}", "{output}", "--report", "{report}"]' \
  --renderer-label word-native \
  --out output/project-word-001
~~~

export-word 是部署者提供的适配器，仓库没有附带这个命令。仅设置 label 或生成 PDF 不证明用了目标应用。回执要求 schema_version 1、status passed、native-ui-export/native-api-export 方法、应用 bundle_id/version、文件 SHA 和输出页数；缺少有效回执不会完整机器通过。实现见 validate_receipt()。

## 冻结盲测与暴露账本

当前 [blind-v1 manifest](../../corpus/blind-v1/manifest.json) 覆盖 article、report、book、beamer、IEEEtran、ctexart；来源、包版本、许可和依赖见 [blind-corpus.md](../maintenance/blind-corpus.md)。它们在该批次冻结、首次运行前未参与本轮调试，冻结输入没有按转换结果修改。首轮后这些案例已用于诊断和修复，今后所有同树运行只算 **retest**，不能再充当新的盲测证据；首次运行时也没有“全历史未见”的声明。公开官方示例可能已被模型或维护者在其他语境看过。

正式 batch 从 manifest 读取。不能先用 project 转换同一冻结例，再把后来的 batch 称为首次盲测：

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py batch \
  corpus/blind-v1/manifest.json \
  --converter target/release/tex2word \
  --mode native \
  --out output/blind-v1-native-001
~~~

随后比较固定布局模式时使用新目录：

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py batch \
  corpus/blind-v1/manifest.json \
  --converter target/release/tex2word \
  --mode pdf-layout \
  --layout-profile portable \
  --out output/blind-v1-pdf-layout-002
~~~

第二次同树运行是 **retest**，包括切换模式、上次失败或尚未人工审阅。runner 在每例求值开始前即向 [corpus/exposure-ledger.json](../../corpus/exposure-ledger.json) 写 evaluation_started；这是保守暴露记录，不表示转换已经成功。它按输入树 SHA 或同一 manifest/case 的事件判定暴露，保存 manifest SHA、转换器二进制身份与运行目录。批次使用 corpus/.evaluation.lock 防止并发改账本，桌面导出另有独立锁。

暂存副本 path/size/SHA 与 tree_sha256 必须等于 manifest，否则拒绝。失败后不能修补原输入再冒充原始首次盲测；用于诊断/修复后，后续运行须保留 retest 事实。project 入口不自动维护 corpus 账本。实现见 validate_manifest()/_batch()/corpus_lock()。

## 产物与验收状态

project 的案例文件在 RUN/result/；batch 在 RUN/案例ID/：

| 文件 | 用途 |
| --- | --- |
| run-provenance.json | Git HEAD、工作区状态、tracked diff SHA、转换器、runner、verifier、两种模式的 Python 脚本和 WPS 资源的文件身份、Python/TeX 版本、日期策略和配置 |
| frozen-manifest.json（batch） | 启动时读取的清单原始字节。批次报告与暴露账本均使用这份副本的 SHA-256 |
| result.json（每例） | 阶段状态、错误、文件 SHA、机器与人工判断、最终状态 |
| reference-build/ | 按收敛情况最多编译 8 遍，保留每遍编译及依赖重试日志、参考 PDF、实际依赖记录。需要 EPS 时另有 asset-preparations.json，记录来源/输出 SHA、固定转换参数及请求所在遍次 |
| conversion-project/（native，有本次权威 .bbl 时） | 独立派生转换副本；result.json 的 conversion_input 记录完整树、书目来源 SHA、冲突隔离及使用确认，原 project/ 保留不变 |
| converted.docx / conversion-report.json | 候选 DOCX 与转换报告 |
| target-export.pdf / renderer-report.json | 真实目标导出及应用/文件回执 |
| acceptance-report.json / comparison/ | 视觉、文字、结构检查和页面差异材料 |
| metrics.json | 报告降级、DOCX 结构与文字诊断；pdf-layout 单列语义限制 |
| batch-report.json（batch） | 包含失败案例的全批次统计 |
| manual-review-template.json | 绑定本次输入树/DOCX/参考 PDF/导出 PDF 哈希的审阅模板 |

仅对应阶段完成后才有文件，缺失不是零错误。机器通过要求所有阶段成功、差异通过、目标回执通过；native 还要求已识别公式无 image/raw 回退，转换报告无 warning/error。machine_passed 为 true 仍不等于最终产品通过。

人工未审阅时，repair_needed 与耗时保留 null。机器通过但人工未知时，最终 acceptance.passed 为 null；机器不通过时为 false。只有机器通过、reviewed 且 repair_needed: false，最终才为 true。因此机器阶段完成但缺人工结论仍可退出 1。退出码：0 是所有案例最终通过；1 是至少一例失败或最终验收未完成；2 是顶层配置/输入等流程错误。

[blind_metrics.py](../../apps/latex2word/blind_metrics.py) 分开汇总机器通过率、最终通过率、人工审阅覆盖率、已审阅样本修复率和全样本修复率上下界。失败仍在总分母，未审阅不是“无需修复”，未计时不是 0 分钟。公式回退率仅限已识别且报告有效的公式节点；完整源结构丢失率与未报告降级仍为 unknown，不能把“报告未报错”写成“无丢失”。

## 导入人工审阅，不重跑

先在目标应用检查显示、搜索、可编辑性、公式/表格语义及差异页，再复制同一次运行的模板：

~~~bash
cp output/blind-v1-native-001/manual-review-template.json \
  output/blind-v1-native-001/manual-review.json
~~~

用编辑器逐例填写真实结论：status 改 reviewed；reviewer 填实际审阅者；repair_needed 用布尔值；minutes 填实际非负耗时，未计时保留 null；notes 记录问题与范围。**保留 inputs 中四个身份哈希**，不要填写尚未完成的审阅。该记录不会自动修改 DOCX。

~~~bash
uv run --locked python apps/latex2word/project_pipeline.py review \
  output/blind-v1-native-001 \
  --manual-review output/blind-v1-native-001/manual-review.json
~~~

review 不接受 out，只导入既有运行；不重编译、不重转换、不重导出，也不新增首次暴露。它重新核对产物与模板身份；文件改变或哈希不符则拒绝审阅，保留未知状态和错误。汇总随导入更新。普通 project 也适用，只需换运行根目录，其模板 ID 为 project。实现见 validate_review()/adjudicate()。

## 结果的适用范围

六种类只说明结构多样性，不是代表性抽样。官方短示例/模板与真实长论文、复杂数学、宏包组合或模板定制仍有明显差别；本机 TeX Live、字体、应用和引擎版本也不代表其他系统。不能据六例或单一应用推出通用“无需人工修复”“可靠上传服务”或总体成功率。

### 原生排版的检查范围

完整项目转换用[实测栏宽和字体](evaluated-layout.md)控制正文。图形段落使用 `keepNext` 跟随图注，子图组用 `cantSplit` 约束单行，图注自身用 `keepLines`，后续正文可以继续重排。超出整页的对象仍可能拆分。参见[图注回归](../../crates/tex2word-backend/tests/native_figure_layout.rs)、[原生表格列宽](native-table-layout.md)、[公式回读](native-math-readback.md)和[参考文献排版](native-bibliography.md)。

正文校准先用纯文字段落确定栏宽和字距。含行内公式的段落需要独立匹配原稿，且只调整普通文字，公式保留原生 OMML 和可增长行高。若默认字体的各字形行高一致、与 PDF 行距的两次测量吻合，且自然行高略大于原稿行距，公式段及相连小标题可使用 95% 以上的比例行距。报告在 `body.inline_auto_240ths` 记录比例（240 代表单倍行距），缺少证据时公式段继续使用最小行距。已有隐藏段落标记的行内小标题可继承相邻正文的实测行距。参考文献按页核对完整条目，先为新增换行和分页保留空间，再使用部分余量调整段距。

跨栏图和宽表之间没有正文时，流程会检查图框、图表注、表格宽度与横线、前后栏的文字。匹配成功后只移动已有的连续分节，保留组内顺序。可在 `conversion_input.native_layout.steps.wrap` 查到匹配页和移动边界。检查编辑效果时，用副本插入正文并实际导出，分别记录插入点前后的段落位置和对象数量。

正式验收应同时对照同一份 DOCX 的 WPS 导出、`acceptance-report.json` 的页面差异和 `metrics.json` 的语义对象统计。页数相等或图表数量相等都不能单独证明原稿级还原。
