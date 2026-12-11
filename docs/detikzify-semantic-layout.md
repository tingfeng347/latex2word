# DeTikZify 原生语义版：代码面板修复与验收边界

记录日期：2026-11-28。本文记录 LaTeX → 原生 Word 路径的本轮改动；不将结构校验通过等同于官方 PDF 视觉复刻通过。

## 参考身份

视觉对照必须使用官方 arXiv 2405.15306v3 PDF。此次本地参考为 tmp/source-reference/arxiv-2405.15306v3.pdf，共 29 页，SHA-256：

    a342217524b16e7392c1d35fb87f7f27779980caa07b46d74f97fd44aa035209

官方第 29 页含完整的 2×2 代码面板。examples/detikzify/detikzify.pdf 是之前本机编译的中间产物，其中有 7 个 MINTED 占位与 21 个 ??，不能作为验收基准。参考身份与稳定编译实验见本地 tmp/source-reference/audit.md。

## 实现内容

- 仅对源中明确存在单个 tcbraster[raster columns=N]、且 figure 内容全部为代码块的情况生成固定宽 Word 表格，按源顺序逐行填入面板。支持的列数为 2–16；普通代码序列、混合内容或不明确的栅格声明继续使用已有路径。
- 表格总宽、列网格与各单元格宽度一致；末行不足时补齐合法空单元格。单元格内代码仍是原生 SourceCode 段落，逐行保持文字和缩进，不把代码渲染成图片。
- 保留源声明的代码与标题字号、行距，以及高亮行、底部标题选项。字号应用到段落标记和嵌套超链接/字段的文字运行，保留原目标与强调格式。
- 仅对该代码栅格的行写入 cantSplit，并用前面各行的 keepNext 绑定后续行，反映源 figure/raster 的整体排版语义。普通表格不受影响。
- 前端仅在主源码或本地样式文件中存在真实 usepackage/RequirePackage 的 newtxtt 声明，且能解析明确的代码字号时，透传 fontfamily={newtxtt}。注释、相近包名、只有标题字号或未知代码字号均不会启用映射。
- 此条件下将代码局部映射为 Courier New，并以 OOXML w:w=87 调整字宽。原 newtxtt 的等宽 advance 为 0.525 em，Courier New 实测约为 0.600098 em；计入 TeX point/Word point 后约为 87.16%，OOXML 使用整数百分比 87。保留源 6 pt 字号与 7 pt 行距，没有为凑页数缩小字号。字形设计仍可能不同，这是度量替代，不是原字体的等价嵌入；转换报告会记录此信息。没有注册或安装系统字体。

字体依据分别保存在 tmp/final-acceptance/source-code-font-metrics.json（官方 PDF 第 29 页字形 advance/size）与 coretext-font-metrics.json（本机 CoreText 实际解析与 6 pt 字宽）。本机 Consolas 实际解析为 Helvetica；仅指定缺失字体名不能保证等宽代码排版。

对应实现和回归测试：

- crates/tex2word-backend/src/document.rs：code_raster、style_code_panel 与 code_raster_tests。
- crates/tex2word-frontend/src/input_listings.rs：静态文件清单的排版元数据透传。
- crates/tex2word-frontend/tests/input_listings.rs：字体条件、文字保真与字号解析回归。

## 可重复检查

在仓库根目录，使用包含 Rust、TeX 引擎与 Poppler 的环境：

    cargo build -p tex2word-cli
    target/debug/tex2word convert examples/detikzify/detikzify.tex \
      -o examples/detikzify/detikzify-layout-v8.docx \
      --report examples/detikzify/detikzify-layout-v8-report.json
    python3 scripts/verify_detikzify_conversion.py \
      examples/detikzify/detikzify-layout-v8.docx \
      examples/detikzify/detikzify-layout-v8-report.json
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings

2026-11-28 的 v8 产物 SHA-256 为 b3806e4c2de200214f550057fc187ba27e664fb2418228bed013ecbd09053603。本地产物校验记录为 tmp/final-acceptance/v8-verification.json：

| 检查 | 结果 |
| --- | ---: |
| 原生 OMML / 图片公式 / 原始公式回退 | 62 / 0 / 0 |
| 原生表格 / 缺失预期表格 | 12 / 0 |
| 代码面板 / 原生代码行 | 4 / 128 |
| 源代码逐行精确匹配 | 通过 |
| 缺图 / 错误 / 校验失败 | 0 / 0 / 0 |
| 转换警告 | 3 |

tmp/final-acceptance/v8-code-layout.json 记录输出 XML：两列各 3960 twips；两行均有 cantSplit；第一行 65 个段落有 keepNext，第二行没有；128 个代码段全部为 6 pt、7 pt 行距、Courier New、87% 字宽。

全工作区测试日志 tmp/final-acceptance/workspace-test.log 的本轮结果为 314 通过、0 失败、0 忽略，包含 PDFium BGRx/BGRA alpha 处理回归。全工作区所有 targets 的 clippy -D warnings 已通过，日志为同目录 workspace-clippy.log。

## WPS CUA 结果

2026-11-28 的实际打开检查确认 v8 在 WPS 中共 33 页，第 33 页完整显示 2×2 代码面板与图注，修复前的代码跨页问题已消除。验收代理在标题内输入测试文字并逐字撤销恢复，随后关闭且不保存，确认原生文字可以编辑。此次只证明末页布局与可编辑性，不证明整篇与官方 29 页视觉相同。

CUA 文字记录见本地 tmp/cua/native-v8-cua-notes.md；截图保留在 CUA 工具历史中，未声称存在另存的 PNG 文件。

WPS 仍有缺字体提示。输出 XML 中，128 个代码段均已显式使用 Courier New；其他内容及样式仍声明 Consolas 与 Segoe UI Symbol，参见 tmp/final-acceptance/v8-declared-fonts.json。没有把全局缺字体提示推断为代码字体映射失败，也没有擅自全局更换字体。

## 仍然存在的限制

- v8 的代码行号、面板边框与底部标题右对齐尚未完全实现；源语法高亮的全部颜色和字重也没有完全还原。
- 表 2 的渐变单元格依赖 collectcell/列处理器与 pgfmath 等源宏执行，原生语义路径尚未泛化支持，不以论文特例硬编码颜色。
- 原生 Word 是流式排版。v8 已在 WPS 保持代码 2×2 同页，但整篇仍为 33 页，与官方 29 页不同；结构校验或其他渲染器的分页不能替代实际打开与逐页差异检查。
- 即使末页落在同一页，仍不能据此声称整篇已与官方 29 页 PDF 视觉一致。完整复刻应独立检查页数、正文、图表、公式、缺字、重叠与各页差异，并明确区分原生语义版与按 PDF 坐标重建的视觉版。
