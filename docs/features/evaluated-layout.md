# 已求值布局的原生转换路径

本模块服务于“上传完整 LaTeX 项目后一键可靠转换”的产品目标。它解决静态主文件扫描无法执行 class、def、宏包和条件的问题；不把一次布局采集视为全篇保真证明。目标应用导出、PDF 差异门槛和独立审阅继续由原流水线承担。

## 执行接口

project_pipeline.py 的 native 路径自动传递 --resolved-layout JSON。[参考构建](../../apps/latex2word/pipeline/reference.py)直接编译原主文件，关闭 shell escape，按辅助文件的收敛情况最多运行 8 遍。探针在独立 reference-build/layout-probe 目录使用本次构建的辅助状态、相同 jobname、引擎和确定性日期环境，原项目与权威 PDF 保持不变。

探针记录 begin、标题后、外层段落、shipout、end 状态。普通正文候选必须在 document 环境、标题之外且不是 inner box。栏数来自实际 textwidth、columnwidth 和 columnsep 的等宽几何关系，不依赖模板名称或 if@twocolumn。普通正文的最常见几何模式作为当前输出模式，多模式保留快照并产生降级告警。正常字号与行距在分组内调用 normalsize 测量；段距和段首默认值来自初始 normal 状态。

REVTeX 按实际执行的正文栏宽判定栏数。探针保留标题字体采样，跳过结构化作者和日期字段的字体采样，避免破坏作者列表或给空日期添加括号。没有可用探针时，静态回退在 `revtex4`、`revtex4-1` 和 `revtex4-2` 中按源码顺序处理栏数选项。`reprint` 和 `twocolumn` 启用双栏，`onecolumn` 和 `galley` 恢复单栏。`preprint` 本身不切换栏数。标题和 `widetext` 宽公式区使用全宽连续节，后续正文恢复原栏数，自然重排。

非干扰检查比较每页页框、decoded content stream、提取文字以及递归字体/图像资源图。间接对象编号不参与身份，实际资源字节参与身份。任何不匹配均使本次元数据 unavailable，保留原因；不能把只保持原 PDF 文件哈希不变当作探针本身等价。

## 版本 1 元数据

- kind=tex-resolved-layout、schema_version=1、engine、capture。
- source 含 main_relative、原字节 main_sha256、实际本地 inputs，以及完整 project_files 集合与 SHA-256。集合忽略 .git，拒绝符号链接与非普通文件；新增 shadow class/package 也会使旧元数据失效。
- layout 使用 TeX scaled point 整数，含纸张、版心、奇偶页左边距、上下左右边距、栏数、栏距、normalsize 字号与基线、旁注尺寸和段落默认值。消费端换算为 Word twips / 半磅字号。
- snapshots、selection、layout_variations、limitations 及参考 PDF 身份保留采集依据。

Rust 文件转换入口验证版本、捕获点、主文件、实际依赖、完整文件集合、尺寸关系与范围。错误在输出前返回，不静默使用错误 sidecar。元数据及生成物需放在不可变项目树之外。在内存 convert_source 中使用此参数会被拒绝，因为该入口不能验证原始文件身份。

本次权威参考 BBL 若注入派生树，流水线先验证原布局 inventory 等于冻结原树，再仅允许书目记录中的 BBL 排除和注入。它另写 conversion-resolved-layout.json，保留原元数据身份、原树/派生树身份与实际依赖替换清单。源 TeX 或无关文件有变化不能重绑定。

## 输出与优先级

1. 显式 --columns 可指定单栏或多栏；库的旧 columns 大于 1 参数仍可覆盖。
2. 无显式栏数时采用已求值布局，否则保留前端静态检测。
3. reference DOCX 的显式页尺寸、边距和样式优先；缺失几何再由已求值布局、静态源码依次补充。
4. 合并后再次检查栏数、栏距与实际版心是否相容，拒绝不可用的栏宽。
5. 原生 writer 的 sectPr 栏距与内容可用宽度使用同一个值。标题、figure*、table* 以全宽输出，后续正文恢复栏宽；公式定位 tab、图片 extent 和表格网格均使用所在区域宽度。

没有已求值元数据时，流水线将 conversion_input.resolved_layout.status 标为 static-fallback 并记录原因；提供 sidecar 时必须从转换报告确认实际消费。新模块本身也列入受评工具漂移检查。

## 明确限制

- 只应用一个代表模式，未重建任意逐节几何、栏数或局部字体变化。
- 不从 TeX 内部字体名称猜测系统 Word 字体；字体家族、字体缺失和不同排版引擎仍可能改变字形与分页。
- 奇偶边距不等时当前应用捕获的奇数页边距，并报告镜像排版降级。
- 旁注尺寸只有测量元数据，未实现原生旁注位置。
- 正段首缩进暂不应用，因为当前 IR 不能区分 noindent 与标题后首段；会产生具体告警。零缩进仅作用于无显式对齐的顶层正文，避免污染标题和表格。
- 外部 TeX 运行时不是可移植的封闭容器；工具版本和输入依赖由评测记录，不代表对任意外部环境的证明。
- native 模式不以整页图片替代原生正文来获得通过。

实现与验证入口：
[采集与资源检查](../../apps/latex2word/resolved_layout.py)、
[流水线](../../apps/latex2word/project_pipeline.py)、
[派生输入与布局绑定](../../apps/latex2word/pipeline/native_input.py)、
[Rust 消费](../../crates/tex2word/src/resolved_layout.rs)、
[优先级与合并检查](../../crates/tex2word/src/pipeline.rs)、
[区域宽度回归](../../crates/tex2word-backend/tests/column_regions.rs)、
[零缩进范围回归](../../crates/tex2word-backend/tests/body_indent.rs)、
[CLI 回归](../../crates/tex2word-cli/tests/layout_options.rs)、
[真实 TeX 与反例测试](../../apps/latex2word/tests/test_resolved_layout.py)。

## 连续分栏与文末表题

当全宽标题含原生脚注，后续正文切到多栏时，排版器在每个含脚注的栏宽切换处设置 `w:footnotePr/w:pos="beneathText"`。在 WPS 中，页底脚注可能迫使下一节从新页开始。此设置允许正文紧跟标题区，代价是脚注可能显示在摘要下方。无脚注的节、最后一节和没有标题脚注的普通文章保留默认位置。请对照原稿检查脚注的落点和顺序。

正文以原生表格、下方表题和单独一个 `\clearpage` 结束时，最后一条分页指令保存在包裹表题的 `tex2word:page-break-after:clearpage` 内容控件内。在 WPS 中可避免空控件额外占用一行。回读时恢复表题与表格的关联，并保留 `\clearpage`。其他连续分页指令、表格单元格和正文中的分页沿用原处理方式。此处理没有模拟 TeX 的浮动队列。

REVTeX 4 系列在正文环境的 `\maketitle` 之前支持 `\altaffiliation`、`\email` 和 `\homepage`。它们会成为前一位作者的原生附注。合作者组名称作为单独的署名信息保留，现有元数据仍按作者、单位分组。预印本编号的可见性受选项影响，当前保留内容并报告警告。未覆盖类文件的全部署名排序、去重和脚注符号规则。
