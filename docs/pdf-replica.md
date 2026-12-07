# 按 PDF 坐标重建 Word

这条路线以已经发布的 PDF 为版式依据，将可解析文字按原坐标写成可见的原生 Word 文字，将非文字图形保留为局部图像。入口为 scripts/pdf_to_positioned_docx.py；它是独立的 Python 工具，不是 Rust CLI 的 positioned 模式，也不需要重新编译 LaTeX。

## 能力与代价

- 目标是固定页版式和可搜索文字，不是可自动重排的语义文档。改动文字后，其他文字框不会像普通段落那样自动流动；增删内容可能重叠或超出原框，需要手动重新排版。
- 公式由按坐标排列的可见字符和必要的单字形回退组成，**原生 OMML 数量为 0**，不能作为 Word 公式对象整体编辑。
- 表格文字与线条、底纹分别定位，**原生 Word 表格数量为 0**，没有原生单元格、行列编辑或表格排序能力。
- 正文、标题、代码及可映射数学字符保留为可见原生文字。无法映射的字符、特殊数学字体或不支持的旋转字符会按单字形回退，转换报告逐项记录；这些回退字形不能直接编辑为文字。
- 非文字 PDF 图形为局部栅格片段，默认 144 dpi；不恢复原生图表数据、矢量绘图结构、PDF 链接或 LaTeX 宏语义。没有用整页截图盖住页面，也没有放置隐藏文字来冒充可编辑内容。

若需要原生公式、表格与修改后自动重排，应使用常规 LaTeX → Word 路径。两条路线的区别及 DeTikZify 语义版限制见 [原生语义版记录](detikzify-semantic-layout.md)。

## 环境

本轮实际运行环境是 **CPython 3.12.14**，依赖版本记录在 scripts/requirements-pdf-replica.txt。本机另有 Python 3.15.2，但本记录不代表已在该版本验证。建议建立独立的 3.12 环境：

    python3.12 -m venv .venv-pdf-replica
    .venv-pdf-replica/bin/python -m pip install -r scripts/requirements-pdf-replica.txt

以上示例适用于 macOS/Linux shell；Windows 可使用该虚拟环境 Scripts 目录内的 python.exe。

清单中 13 个固定发行版已与本轮运行时逐项核对，并通过 pip 的 --dry-run --ignore-installed 依赖解析；这项检查没有安装或升级全局包，也不代表已经完成所有操作系统的端到端验证。本地解析证据为 tmp/final-acceptance/pdf-replica-dependency-resolution.json。

另需 Poppler 的 pdftoppm。重建脚本依次接受 --pdftoppm、TEX2WORD_PDFTOPPM 或 PATH；验收脚本接受 --pdftoppm、PDFTOPPM 或 PATH。缺少该工具会直接报错，不会自动下载。

### 字体

当前命令行默认 **--font-mode system**，使用本机 Times New Roman、Courier New、Arial 各自的常规、粗体、斜体和粗斜体字体文件，并根据源字宽调整文字。数学字符优先使用 BMP 映射；不适合系统字体的特殊字形会进入报告中的单字形回退。这仍是替代字体的度量映射，不能声称重建了原始字体程序。

脚本会搜索 --font-dir（可重复）、TEX2WORD_FONT_DIR 指定的目录，以及 macOS/Windows 的内置字体目录。Linux 或非标准安装位置应显式提供 --font-dir；脚本不会安装或注册系统字体。缺少所需字体文件时会列出缺失文件并停止。

可选的 --font-mode embedded 会使用 TeX Gyre TermesX、Termes Math、Cursor、Heros 的 OTF 文件。字体可从 --font-dir、TEX2WORD_FONT_DIR 或 kpsewhich 查找，但字体嵌入不保证每个 WPS/Word 渲染器都会采用。此次面向 WPS 的复现命令显式使用 system，不能用另一种字体模式的结果替代验收。

## 重建命令

最终交付文件整理到 output/detikzify-replica，下述命令使用该目录的正式文件名；中间图像保留在 tmp 下。

官方 DeTikZify 对照 PDF 为 arXiv 2405.15306v3，共 29 页；本地参考为 tmp/source-reference/arxiv-2405.15306v3.pdf，其 SHA-256 必须为：

    a342217524b16e7392c1d35fb87f7f27779980caa07b46d74f97fd44aa035209

可从 [arXiv 官方版本](https://arxiv.org/pdf/2405.15306v3) 取得参考文件，再校验 SHA-256；不能只凭版本号或页数跳过文件身份核对。

旧的 examples/detikzify/detikzify.pdf 含 MINTED 占位和未解析引用，不能替代官方参考。参考身份的核验过程见本地 tmp/source-reference/audit.md。

在仓库根目录运行：

    mkdir -p output/detikzify-replica
    SOURCE_DATE_EPOCH=315532800 .venv-pdf-replica/bin/python \
      scripts/pdf_to_positioned_docx.py \
      tmp/source-reference/arxiv-2405.15306v3.pdf \
      output/detikzify-replica/detikzify-replica.docx \
      --font-mode system \
      --rotation-mode native \
      --layout-profile wps-mac \
      --work-dir tmp/pdf-replica-build \
      --report output/detikzify-replica/conversion-report.json

SOURCE_DATE_EPOCH 固定打包时间，默认值也是 315532800。相同时间戳不保证跨字体版本、依赖版本或渲染器得到相同文件；转换报告记录源和输出 SHA、字体模式、页数、文字框及字形回退。

默认重建所有页面。--pages N 只处理前 N 页，用于快速样张，不能把样张的结果当作整篇验收。--offset 是显式的竖向坐标微调参数；本示例使用默认 0。--rotation-mode native 尝试系统字体下支持的四分之一转文字框；glyph 则将旋转文字逐字形回退。实际行为与回退数量应读取 conversion-report.json。

--layout-profile 默认是 portable，保持源 PDF 的锚点坐标。本轮面向 macOS 的 WPS 12.1.29697，显式选择 wps-mac：仅将字号不小于 8 pt 的原生旋转文字框向左移 1.5 pt、向下移 1.5 pt，补偿该目标渲染器观察到的位置偏差；更小的旋转标签不应用这项偏移。它是特定目标应用的兼容校准，不是跨平台通用修正，也不能据此声称 Word、Windows WPS 或其他版本通过。报告中的 layout_profile 与 native_rotation_calibration 会记录选择、参数及实际应用的文字框数量；任何位置诊断仍须由新 DOCX 的真实 WPS 导出验证。

## 用目标应用导出，再验收

1. 用 CUA 在最终目标版本的 WPS 或 Word 中打开生成的 DOCX，确认没有文件修复提示、缺字或重叠，检查总页数与代表性页面。
2. 实际选择原生文字做一次小修改，再撤销；搜索正文、公式附近和代码中的词语。记录哪些内容可编辑，哪些内容是报告所列单字形回退。
3. 从该目标应用导出 PDF，保存为 output/detikzify-replica/detikzify-replica-wps.pdf。保留原 DOCX；不能把 LibreOffice 或其他渲染器的导出冒称为 WPS 导出。
4. 对官方 PDF、同一个 DOCX 和目标应用导出的 PDF 运行验收脚本。

在仓库根目录执行：

    .venv-pdf-replica/bin/python scripts/verify_pdf_replica.py \
      tmp/source-reference/arxiv-2405.15306v3.pdf \
      output/detikzify-replica/detikzify-replica.docx \
      output/detikzify-replica/detikzify-replica-wps.pdf \
      --work-dir tmp/pdf-replica-verify \
      --report output/detikzify-replica/acceptance-report.json \
      --regions scripts/detikzify_replica_regions.json

脚本成功退出码为 0；未达到门槛时退出码为 1，并在报告中列出 failures。它只读取文件、渲染比较，不会自动打开桌面应用或产生 WPS 导出。

### 报告分项与总结果

验收报告的 `schema_version` 为 2，在 `checks` 下分别记录三个分项，各自包含 `passed` 和 `failures`：

| 分项 | 检查内容 |
| --- | --- |
| `visual_layout` | 页数、纸张及渲染尺寸、每页与平均 ink F1、关键区域及热图底纹 |
| `searchable_text` | 导出 PDF 的逐页字符覆盖率与精确率，以及 DOCX 全篇原生字符覆盖率与精确率 |
| `structure` | DOCX ZIP 完整性、可见 CID 字面量与整页图片回退 |

顶层 `passed` 仍要求三个分项全部通过，顶层 `failures` 合并全部失败项；任一分项失败，退出码仍为 1。报告分项只用于明确失败属于视觉、文字还是结构，没有自动豁免，也没有改变下列门槛。若视觉分项通过而文字分项失败，应同时披露这两个结果与具体失败项，不能称为严格整体验收通过。结构分项通过也不证明存在语义公式或原生表格。

### 默认验收门槛

| 项目 | 门槛或检查方式 |
| --- | --- |
| 页数与页面尺寸 | 页数相同；PDF 纸张宽、高绝对误差分别不超过 0.05 pt，渲染图像尺寸相同 |
| 比较分辨率与容差 | 144 dpi，1 pt 邻域容差（此分辨率为 2 px） |
| 每页 ink F1 | 不低于 0.90 |
| 全页算术平均 ink F1 | 不低于 0.95 |
| 关键区域 ink F1 | 默认不低于 0.95，可在区域 JSON 逐项明确指定 |
| 每页导出 PDF 文字 | 规范化字符计数覆盖率、精确率均不低于 0.995 |
| DOCX 原生文字 | 全篇规范化字符计数覆盖率、精确率均不低于 0.995 |
| 表 2 热图区域 | ink F1 不低于 0.95；彩色底纹误差 `chromatic_background_mean_absolute_error` 不超过 0.03，且有效样本不少于参考彩色像素的 20% |
| 结构防回退检查 | ZIP 正常、无可见 CID 字面量、无同时覆盖页宽与页高 95% 的图片 |

文字覆盖率和精确率使用 NFKC 规范化后的非空白字符计数，并排除私用/控制/格式字符。覆盖率检查缺失，精确率同时约束重复或多出的字符；二者都不是句序、语义或公式正确性的证明，也不能代替目标应用实际查找的 CUA 检查。ink F1 是带邻域容差的墨迹重合指标，不等于逐像素完全相同。可配置阈值、区域门槛和输入 SHA 写入 acceptance-report.json；调宽门槛后必须披露，不能沿用默认门槛的通过结论。

热图底纹检查选取参考图中 RGB 通道极差大于 20 的有色像素，并排除参考图和候选图双方深色墨迹（RGB 三通道最大值小于 100）及其 1 pt 邻域，再计算归一化 RGB 平均绝对误差。报告保留全区域原始误差 `mean_absolute_error`，该值也包含文字位置与字形轮廓差异；底纹门槛使用单独的 `chromatic_background_mean_absolute_error`。有效样本占参考彩色像素比例低于 20%、无有效样本或底纹误差超过 0.03 均失败，避免通过涂黑区域或清空样本得到通过结论。

这一检查将底纹颜色与文字轮廓分开测量，0.03 的颜色误差阈值没有调大。脚本的正负控测试验证：移动文字时底纹检查可以通过；删除底纹或把区域涂黑时必须失败。全区域原始 RGB 误差仍如实记录，字体和文字位置继续受 ink F1 与文字检查约束。这些诊断和测试不代表最终整篇 WPS 验收已经通过。

DeTikZify 的区域配置位于 scripts/detikzify_replica_regions.json。区域页码均针对官方 29 页参考；不能直接套用到其他 PDF。

| 参考页 | 关键区域 |
| --- | --- |
| 1 | 首页作者、旋转的 arXiv 水印 |
| 6 | 表 2 热图 |
| 8 | Human Sketches 与 SelfSim 的两个竖排标签 |
| 20 | 分段缩放公式、EMD、行内奖励公式 |
| 25 | 带缩放的旋转维度标签 |
| 27 | 表 10 图注 |
| 28 | 表 11 图注、微小旋转标签 Text 3 与 Text 4 |
| 29 | 四个代码面板 |

## 本轮最终验收记录

最终交付目录：output/detikzify-replica。

| 文件 | 用途 |
| --- | --- |
| [detikzify-replica.docx](../output/detikzify-replica/detikzify-replica.docx) | 固定布局 Word 产物 |
| [detikzify-replica-wps.pdf](../output/detikzify-replica/detikzify-replica-wps.pdf) | 真实 WPS 导出的 PDF |
| [conversion-report.json](../output/detikzify-replica/conversion-report.json) | 重建统计、SHA 与字形回退 |
| [environment.json](../output/detikzify-replica/environment.json) | 实际运行环境与依赖版本 |
| [reproducibility.json](../output/detikzify-replica/reproducibility.json) | 两份保留的 v10 构建结果与正式 DOCX 的字节一致性记录 |
| [acceptance-report.json](../output/detikzify-replica/acceptance-report.json) | 全篇视觉、文字及结构门槛结果 |
| [text-limitations.json](../output/detikzify-replica/text-limitations.json) | 绑定本轮文件 SHA 的逐页文字差异诊断，不豁免严格门槛 |
| [CUA.md](../output/detikzify-replica/CUA.md) | 实际打开、搜索、编辑与导出记录 |
| [SHA256SUMS](../output/detikzify-replica/SHA256SUMS) | 交付文件校验值 |

**状态：v10 已由真实 WPS 普通导出为 29 页 PDF。视觉布局分项与结构防回退分项通过；严格整体验收未通过（`passed: false`），因为导出 PDF 的 5 页可搜索文字覆盖率低于 0.995。没有放宽门槛或将文字失败项豁免。**

### 已确认的文件与操作

本轮目标环境为 macOS 15.8.3、WPS 12.1.29697，详见 environment.json。以下 SHA-256 已从实际交付文件重新计算：

| 文件 | 页数 | SHA-256 |
| --- | --- | --- |
| detikzify-replica.docx | WPS 状态栏显示总计 29 页 | 946d3a32b11f8696446ee3401f7d8a03791ea2eb8d38d82b1cb476851832dbe3 |
| detikzify-replica-wps.pdf | PDF 文件实测 29 页 | 075831a31f2c07a13e8d55bdcbe7460d552994fb581e7e266e916ea1c3c9394b |

CUA 已在正式 v10 DOCX 标题中实际编辑、撤销、关闭且不保存后重开，DOCX SHA 保持不变；末页代码 `border=3pt` 在 DOCX 中实际查找命中 1 处，界面显示 29/29 页。普通 PDF 导出成功，未选择扫描型输出，该次正式导出未出现受限字体警告。

最终 WPS 导出 PDF 的第 1、6、8、20、25、27、28、29 页已在本轮通过 GUI 检查，其中第 27、28 页另放大到 200%，Text 3、Text 4 的末位数字完整。PDF 中实际查找 `Creating high-quality` 得到 3 个结果（第 1 页 2 处、第 10 页 1 处），`border=3pt` 得到第 29 页 1 个结果。这些具体查询通过不证明整篇或所有旋转文字均可搜索。完整操作及所见以 [CUA.md](../output/detikzify-replica/CUA.md) 为依据。

WPS 打开 DOCX 时仍显示“缺失字体”警告，原因不确定，不能把本次没有受限字体导出弹窗写成字体问题已消除。PDF 正文查找过程中，一帧 AX 状态还出现过建议开启“乱码纠正”的提示，后续消失；本轮重点页未观察到与该提示对应的可见乱码，也没有执行自动纠正。该现象和应用警告均保留在 CUA.md。

转换报告记录了 3,747 个原生文字框、103 个单字形栅格回退实例（48 个单字形图片），其中旋转回退实例为 0；原生 OMML 与原生 Word 表格均为 0。`wps-mac` 校准应用于 3 个旋转框：首页水印 1 框、第 8 页标签 2 框。回退字形继续受本页前述编辑性限制。单独的源 Type1/CFF 转嵌入 TrueType 样张虽已完成 WPS 显示与普通 PDF 原生文字验证，但未接入本轮正式 DOCX，不能用该样张的结果覆盖正式文件的限制。

conversion-report.json 中的 `output_docx` 保留原始构建路径，`delivery` 另行记录正式交付路径、SHA 与同字节复制校验；构建来源和交付文件是同一个 DOCX 内容。`delivery` 是整理交付目录后补充的元数据，不表示重新构建或改写了 DOCX。

### 全篇量化结果

下列数值来自同一个 v10 DOCX 的真实 WPS 导出及正式 acceptance-report.json，比较分辨率为 144 dpi、邻域容差为 1 pt。

| 项目 | 本轮结果 | 判定 |
| --- | --- | --- |
| 页数、纸张尺寸与渲染尺寸 | 参考与导出均为 29 页，尺寸检查通过 | 通过 |
| 全页平均 ink F1 | 0.998734872 | 通过，门槛 0.95 |
| 最低单页 ink F1 | 第 3 页 0.996848518 | 通过，门槛 0.90 |
| 14 个关键区域 | 全部通过；最低为 SelfSim 竖排标签 0.973441119 | 通过，门槛均为 0.95 |
| 首页旋转水印 | 0.998513232 | 通过 |
| Human Sketches 竖排标签 | 0.998738966 | 通过 |
| 表 2 热图彩色底纹误差 | 0.012114364；有效样本占 46.9078% | 通过，误差不超过 0.03，样本不少于 20% |
| DOCX 全篇原生文字 | 91,910 个参考规范化字符中保留 91,852 个；缺 58、多 0；覆盖率 0.999368948，精确率 1 | 通过全篇文字门槛 |
| DOCX 结构防回退检查 | ZIP 正常、无可见 CID 字面量、无整页图片回退 | 通过 |
| 导出 PDF 逐页可搜索文字 | 第 1、8、25、27、28 页覆盖率不足 | 未通过 |
| 严格整体结果 | `passed: false`，脚本退出码 1 | 未通过 |

视觉布局通过表示在上述分辨率与容差、全部 29 页及 14 个重点区域上达到门槛，不表示逐像素、原字体程序或语义结构完全相同。

### 可搜索文字的已知限制

| 导出 PDF 页 | 参考字符 | 实际字符 | 缺失字符 | 覆盖率 |
| --- | ---: | ---: | ---: | ---: |
| 1 | 3,048 | 3,011 | 37 | 0.987860892 |
| 8 | 3,430 | 3,410 | 20 | 0.994169096 |
| 25 | 337 | 322 | 15 | 0.955489614 |
| 27 | 945 | 935 | 10 | 0.989417989 |
| 28 | 1,201 | 1,144 | 57 | 0.952539550 |

这五页的精确率均为 1，没有多出字符；其缺失字符多重集分别与转换报告列出的原生旋转文字及单字形回退字符多重集相等。原生旋转文字仍保留在 DOCX 中，但没有全部保留为本次 WPS 导出 PDF 的可搜索文字。这个计数对应关系是诊断证据，不证明重复字符的具体出现位置、阅读顺序或语义等价，也不会改变严格失败结论。

全篇共有 11 页存在非零字符差异，逐页缺失合计 174 个，多出合计 3 个；上表只列低于门槛的五页，其他差异未隐藏。第 20 页的计数包含 `≠` 缺 3 个、`=` 多 3 个，虽未触发该页 0.995 门槛，仍须披露。完整逐页计数、旋转/回退归因与输入文件 SHA 见 [text-limitations.json](../output/detikzify-replica/text-limitations.json)。字符计数差异不独自证明或排除可见字形错误；视觉指标与真实应用查找结果应分别阅读。
