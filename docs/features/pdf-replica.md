# 按 PDF 坐标重建 Word

这条路线以已经发布的 PDF 为版式依据，将可解析文字按原坐标写成可见的原生 Word 文字，将非文字图形保留为局部图像。入口为 apps/latex2word/pdf_to_positioned_docx.py；它是独立的 Python 工具，不是 Rust CLI 的 positioned 模式，也不需要重新编译 LaTeX。

## 能力与代价

- 目标是固定页版式和可搜索文字，不是可自动重排的语义文档。改动文字后，其他文字框不会像普通段落那样自动流动；增删内容可能重叠或超出原框，需要手动重新排版。
- 公式由按坐标排列的可见字符和必要的单字形回退组成，**原生 OMML 数量为 0**，不能作为 Word 公式对象整体编辑。
- 表格文字与线条、底纹分别定位，**语义数据表数量为 0**，没有原生数据单元格、行列编辑或表格排序能力。WPS 旋转文字可能使用单格表定位，不属于论文数据表。
- 正文、标题、代码及可映射数学字符保留为可见原生文字。无法映射的字符、特殊数学字体或不支持的旋转字符会按单字形回退，转换报告逐项记录；这些回退字形不能直接编辑为文字。
- 非文字 PDF 图形为局部栅格片段，默认 144 dpi；不恢复原生图表数据、矢量绘图结构、PDF 链接或 LaTeX 宏语义。没有用整页截图盖住页面，也没有放置隐藏文字来冒充可编辑内容。

若需要原生公式、表格与修改后自动重排，应使用常规 LaTeX → Word 路径。原生流程的使用方式见[完整项目转换与验收流程](project-pipeline.md)。

## 环境

在仓库根目录创建 Python 3.12 虚拟环境并安装[依赖清单](../../apps/latex2word/requirements-pdf-replica.txt)。

    python3.12 -m venv .venv-pdf-replica
    .venv-pdf-replica/bin/python -m pip install -r apps/latex2word/requirements-pdf-replica.txt

另需 Poppler 的 pdftoppm。重建脚本依次接受 --pdftoppm、TEX2WORD_PDFTOPPM 或 PATH；验收脚本接受 --pdftoppm、PDFTOPPM 或 PATH。缺少该工具会直接报错，不会自动下载。

### 字体

当前命令行默认 **--font-mode system**，使用本机 Times New Roman、Courier New、Arial 各自的常规、粗体、斜体和粗斜体字体文件，并根据源字宽调整文字。数学字符优先使用 BMP 映射；不适合系统字体的特殊字形会进入报告中的单字形回退。这仍是替代字体的度量映射，不能声称重建了原始字体程序。

脚本会搜索 --font-dir（可重复）、TEX2WORD_FONT_DIR 指定的目录，以及 macOS/Windows 的内置字体目录。Linux 或非标准安装位置应显式提供 --font-dir；脚本不会安装或注册系统字体。缺少所需字体文件时会列出缺失文件并停止。

可选的 --font-mode embedded 会使用 TeX Gyre TermesX、Termes Math、Cursor、Heros 的 OTF 文件。字体可从 --font-dir、TEX2WORD_FONT_DIR 或 kpsewhich 查找，但字体嵌入不保证每个 WPS/Word 渲染器都会采用。

## 重建命令

把待重建的 PDF 放到 `input.pdf`，在仓库根目录执行。

    mkdir -p output/pdf-replica
    .venv-pdf-replica/bin/python apps/latex2word/pdf_to_positioned_docx.py \
      input.pdf output/pdf-replica/converted.docx \
      --report output/pdf-replica/conversion-report.json

SOURCE_DATE_EPOCH 固定打包时间，默认值也是 315532800。相同时间戳不保证跨字体版本、依赖版本或渲染器得到相同文件；转换报告记录源和输出 SHA、字体模式、页数、文字框及字形回退。

默认重建所有页面。--pages N 只处理前 N 页，用于快速样张，不能把样张的结果当作整篇验收。--offset 是显式的竖向坐标微调参数；本示例使用默认 0。--rotation-mode native 尝试系统字体下支持的四分之一转文字框；glyph 则将旋转文字逐字形回退。实际行为与回退数量应读取 conversion-report.json。

--layout-profile 默认是 portable，保持源 PDF 的锚点坐标，并使用 DrawingML 旋转文字框。可为 macOS WPS 12.1.29697 显式选择 wps-mac：用按页定位的单格表和文字方向保留四分之一转文字，按源字符基线计算位置。它是特定目标应用的兼容校准，不是跨平台通用修正，也不能据此声称 Word、Windows WPS 或其他版本通过。报告中的 layout_profile 与 native_rotation_calibration.applied_frames 会记录选择及实际使用 WPS 定位的对象数量；任何位置诊断仍须由新 DOCX 的真实 WPS 导出验证。

## 用目标应用导出，再验收

1. 用 CUA 在最终目标版本的 WPS 或 Word 中打开生成的 DOCX，确认没有文件修复提示、缺字或重叠，检查总页数与代表性页面。
2. 实际选择原生文字做一次小修改，再撤销；搜索正文、公式附近和代码中的词语。记录哪些内容可编辑，哪些内容是报告所列单字形回退。
3. 从该目标应用导出 PDF，保存为 `output/pdf-replica/target-export.pdf`。保留原 DOCX；不能把 LibreOffice 或其他渲染器的导出冒称为 WPS 导出。
4. 对输入 PDF、同一个 DOCX 和目标应用导出的 PDF 运行验收脚本。

在仓库根目录执行：

    .venv-pdf-replica/bin/python apps/latex2word/verify_pdf_replica.py \
      input.pdf \
      output/pdf-replica/converted.docx \
      output/pdf-replica/target-export.pdf \
      --work-dir tmp/pdf-replica-verify \
      --report output/pdf-replica/acceptance-report.json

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
| 有色底纹检查（配置区域时） | ink F1 不低于 0.95；彩色底纹误差 `chromatic_background_mean_absolute_error` 不超过 0.03，且有效样本不少于参考彩色像素的 20% |
| 结构防回退检查 | ZIP 正常、无可见 CID 字面量、无同时覆盖页宽与页高 95% 的图片 |

文字覆盖率和精确率使用 NFKC 规范化后的非空白字符计数，并排除私用/控制/格式字符。覆盖率检查缺失，精确率同时约束重复或多出的字符；二者都不是句序、语义或公式正确性的证明，也不能代替目标应用实际查找的 CUA 检查。ink F1 是带邻域容差的墨迹重合指标，不等于逐像素完全相同。可配置阈值、区域门槛和输入 SHA 写入 acceptance-report.json；调宽门槛后必须披露，不能沿用默认门槛的通过结论。

热图底纹检查选取参考图中 RGB 通道极差大于 20 的有色像素，并排除参考图和候选图双方深色墨迹（RGB 三通道最大值小于 100）及其 1 pt 邻域，再计算归一化 RGB 平均绝对误差。报告保留全区域原始误差 `mean_absolute_error`，该值也包含文字位置与字形轮廓差异；底纹门槛使用单独的 `chromatic_background_mean_absolute_error`。有效样本占参考彩色像素比例低于 20%、无有效样本或底纹误差超过 0.03 均失败，避免通过涂黑区域或清空样本得到通过结论。

可用 `--regions` 指定针对当前输入 PDF 的关键区域。仓库的 [DeTikZify 区域配置](../../apps/latex2word/detikzify_replica_regions.json)只适用于其对应的参考文档。
