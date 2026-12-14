<p align="center">
  <img src="assets/branding/latex2word.svg" width="144" height="144" alt="latex2word 项目图标">
</p>

<h1 align="center">latex2word</h1>

<p align="center">把完整的 LaTeX 项目转换为可编辑的 Word 文档，并用真实 WPS 导出核对版式和文字。</p>

<p align="center">
  <a href="docs/INSTALL.md">安装与启动</a> ·
  <a href="docs/features/local-product.md">工作台指南</a> ·
  <a href="docs/ARCHITECTURE.md">架构说明</a>
</p>

## 快速开始

需要矫正原生 Word 的布局时，让当前 Agent 按 [原生 DOCX 排版迭代 SOP](sop/README.md) 检查转换产物并用 WPS 复验。

### 转换单个 `.tex` 文件

在仓库根目录构建 Rust CLI，并将 `paper.tex` 替换为你的主文件。

```sh
cargo build --locked --release -p tex2word-cli
target/release/tex2word convert paper.tex -o paper.docx
```

### 转换完整项目 ZIP

按[安装指南](docs/INSTALL.md#本地上传工作台)准备 Python 环境、TeX、Poppler 和 WPS，使用上一步构建的转换器启动工作台。

```sh
uv run --locked python apps/latex2word/project_server.py \
  --port 8765 --converter target/release/tex2word
```

打开 <http://127.0.0.1:8765>，上传可信的项目 ZIP。打包时保留主文件、章节、图片和书目的相对路径。可以先将[完整示例](examples/complete-project)打包试跑。

### 用自然语言转换

仓库内的 [`latex2word` 技能](.agents/skills/latex2word/SKILL.md) 定义了选主文件、生成可编辑 DOCX、对照原版和检查交付的步骤。例如可以说「把这篇 LaTeX 论文转成可编辑 Word，尽量按我附的原版 PDF 排版，由你按 SOP 矫正后用 WPS 复验」。

## 相比上游的转换改进

latex2word 改进了 Rust 转换引擎的排版还原和可编辑性，尤其是带自定义样式、复杂公式和 TikZ 插图的项目。

| 改进 | 对转换结果的影响 |
| --- | --- |
| [版面与排版](docs/features/evaluated-layout.md) | 读取 TeX 实际计算的页面尺寸、页边距、分栏和行距。更好地保留[标题间距](crates/tex2word/tests/source_heading_spacing.rs)、[跨栏内容](crates/tex2word/tests/widetext_regions.rs)和[嵌套强调](crates/tex2word/tests/quotation_typography.rs)等排版细节。 |
| [原生公式与回读](docs/features/native-math-readback.md) | 改进关系符间距和数学字体，扩展公式数组、多参数分隔符、左上下标和无横线分数的支持。编辑 DOCX 后，受支持的结构可回读为 LaTeX。 |
| [可编辑 TikZ](crates/tex2word-backend/tests/tikz_native.rs) | 将受支持的路径和文字标签转换成 Word 原生绘图元素，可在 Word 中继续编辑。 |
| [完整项目构建](docs/features/reference-auxiliary-builds.md) | 参考编译会按项目需要运行书目、索引和术语表工具，并在辅助产物稳定后继续验收。 |

在 `sample2e` 实测中，WPS 导出的 PDF 经字符映射修复后，文本提取中的替换字符从 22 个降为 0，3 页在 144 dpi 渲染下逐像素一致。完整项目的分页和版式仍需逐篇验收。见[当前验证状态](docs/maintenance/development-status.md)。

## 高保真模式与原生模式

想尽量保留原版外观，选**高保真模式**；需要继续修改正文、表格和公式，选**原生模式**。

| 对比项 | 高保真模式 | 原生模式 |
| --- | --- | --- |
| 排版方式 | 按同版本 LaTeX PDF 的坐标重建文字和局部图形，优先保留分页与落点 | 从 LaTeX 结构生成 Word 段落、表格和公式，由 Word/WPS 排版 |
| 正文编辑 | 可编辑已映射文字；固定位置对象之间不自动重排 | 正文按普通段落编辑和重排 |
| 表格与公式 | 保留外观；不恢复原生数据表和 OfficeMath 公式对象 | 支持的表格和公式保留为原生对象 |
| 适合用途 | 以原版版式为主的交付、对照与少量文字修改 | 持续修订、协作写作和表格、公式编辑 |
| 使用说明 | [高保真生成与验收](docs/features/pdf-replica.md) | [原生转换](docs/features/cli.md) · [排版矫正 SOP](sop/README.md) |

### 同一篇 LaTeX 的实际效果

选用本页首个论文样本 **DeTikZify** 的同一份 [arXiv v3 源码](assets/comparison/detikzify/arxiv-2405.15306v3-source.tar.gz)和官方 PDF。两种 DOCX 均由 macOS WPS 12.1.29697 导出。原生版选用已有验证记录中完成首页、双表位置与底纹矫正的版本；**包含转换后的排版矫正，不代表默认转换效果**。

下面是从实际 PDF 重新生成的完整页面截图，统一为 115 DPI，点击可查看大图。

| 原版 LaTeX · 第 1 页 | 高保真模式 · 第 1 页 | 原生模式（已矫正）· 第 1 页 |
| --- | --- | --- |
| [![原版 LaTeX 首页](assets/comparison/detikzify/reference-page-1.png)](assets/comparison/detikzify/reference-page-1.png) | [![高保真模式的 WPS 导出首页](assets/comparison/detikzify/high-fidelity-page-1.png)](assets/comparison/detikzify/high-fidelity-page-1.png) | [![已矫正原生模式的 WPS 导出首页](assets/comparison/detikzify/native-refined-page-1.png)](assets/comparison/detikzify/native-refined-page-1.png) |

| 原版 LaTeX · 第 2 页 | 高保真模式 · 第 2 页 | 原生模式（已矫正）· 第 2 页 |
| --- | --- | --- |
| [![原版 LaTeX 的 Figure 1](assets/comparison/detikzify/reference-page-2.png)](assets/comparison/detikzify/reference-page-2.png) | [![高保真模式的 Figure 1](assets/comparison/detikzify/high-fidelity-page-2.png)](assets/comparison/detikzify/high-fidelity-page-2.png) | [![已矫正原生模式的 Figure 1](assets/comparison/detikzify/native-refined-page-2.png)](assets/comparison/detikzify/native-refined-page-2.png) |

| 本样本实测 | 原版 LaTeX | 高保真模式 | 原生模式（已矫正） |
| --- | ---: | ---: | ---: |
| 总页数 | 29 | 29 | 33 |
| 与原版同页的图表标题 | 16/16 | 16/16 | 5/16 |
| 原生数据表 / OfficeMath 公式 | — | 0 / 0 | 12 / 62 |

高保真版更接近原版分页与图表落点，但第 28 页的可搜索字符覆盖率仍低于验收门槛，**尚未通过整体验收**。原生版保留表格和公式对象，两个目标表已恢复位置与底纹，全文仍多 4 页，不能视为版式完全还原。编辑能力的表述基于 DOCX 结构检查，尚未在编辑器中逐项验证。

[下载高保真 DOCX](assets/comparison/detikzify/high-fidelity.docx) · [下载已矫正原生 DOCX](assets/comparison/detikzify/native-refined.docx) · [对比来源、验收报告与校验值](assets/comparison/detikzify/README.md#两种模式对比2026-12-11)

### 与上游默认转换对比

同一篇论文的上游 `rstex2word` 默认转换经 WPS 导出为 **99 页**，本仓库默认原生转换为 **33 页**。当前版清除了上游首页可见的模板命令残留，并恢复 Figure 1 图形；图内代码使用原始文本，省略语法高亮。上游与默认原生版的截图、DOCX 和复现步骤保留在[对比记录](assets/comparison/detikzify/README.md)。

## 功能概览

| 功能 | 可以做什么 |
| --- | --- |
| [原生 Word 转换](docs/features/cli.md) | 生成可编辑的段落、标题、表格、原生 OfficeMath 公式和字段，并输出转换报告。 |
| [完整项目工作台](docs/features/local-product.md) | 上传可信 ZIP，查看串行队列、阶段进度和诊断，下载 DOCX、PDF 与检查报告。 |
| [WPS 导出与验收](docs/features/project-pipeline.md) | 编译参考 PDF，由本机 WPS 导出候选 PDF，再检查版式、搜索文字和文档结构。 |
| [DOCX 回读](docs/features/native-math-readback.md) | 用 `to-latex` 读取 Word 编辑，保留支持的原生公式结构。 |
| [固定版式重建](docs/features/pdf-replica.md) | 从 PDF 坐标重建固定页面。公式和表格的语义编辑能力见对应指南。 |
| [视觉差异审查](docs/features/fidelity-review.md) | 在本地比较 PDF 或页面图像，输出像素差异和差异区域。 |

工作台会保留 LaTeX 参考 PDF、WPS 导出的 PDF 和差异报告。需要正式交付时，按[验收流程](docs/features/project-pipeline.md#产物与验收状态)检查实际文档的分页、文字搜索及公式和表格的可编辑性。

命令行可用 `tex2word review reference.pdf target-export.pdf` 做本地像素对比，见[视觉差异审查](docs/features/fidelity-review.md)。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| [`apps/latex2word/`](apps/latex2word) | 工作台入口、WPS 适配和验收工具 |
| [`apps/latex2word/pipeline/`](apps/latex2word/pipeline) | 项目快照、参考编译、原生转换输入和子进程管理 |
| [`apps/latex2word/tests/`](apps/latex2word/tests) | 工作台和转换流程的 Python 回归测试 |
| [`crates/`](crates) | Rust 转换引擎和 CLI |
| [`examples/`](examples) | 示例项目 |
| [`corpus/`](corpus) | 冻结验收语料及来源记录 |
| [`docs/`](docs) | 安装、架构、功能和维护文档 |
| [`tools/golden/`](tools/golden) | 回归基准生成工具 |

## 文档

- [安装与启动](docs/INSTALL.md) · [架构说明](docs/ARCHITECTURE.md) · [版本记录](docs/CHANGELOG.md)
- [布局采集](docs/features/evaluated-layout.md) · [索引和术语表构建](docs/features/reference-auxiliary-builds.md) · [WPS 导出适配器](docs/features/wps-renderer.md)
- [贡献指南](docs/maintenance/CONTRIBUTING.md) · [当前验证状态](docs/maintenance/development-status.md) · [冻结语料说明](docs/maintenance/blind-corpus.md)

## 致谢与许可证

本项目基于 [rstex2word](https://github.com/yfyang86/rstex2word) 二次开发。感谢原作者 Yifan Yang 和上游贡献者为 LaTeX 解析、Rust 转换引擎和回归基准打下的基础。

本项目以 [MIT](LICENSE) 许可发布。
