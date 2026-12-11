---
name: latex2word
description: Convert a LaTeX paper or project (.tex, directory, or ZIP) into editable Word with latex2word, using the original TeX PDF as the layout reference. Use for requests such as 把这篇 LaTeX 论文转成 Word, 保留公式和链接, or 照着原版 PDF 转成可编辑 DOCX. Use the PDF with the LaTeX source. PDF-only transcription is outside this workflow.
---

# LaTeX 转 Word

从本技能所在仓库根目录运行 `latex2word`。按用户指定的文件名和位置交付可编辑 DOCX，默认以同一份 LaTeX 的 PDF 为版式参照。

编写或审阅本技能时，仅检查说明与引用。用户发起实际转换时，再执行以下流程。

## 确认输入

- 识别用户给的 ZIP、目录或主 `.tex`。主文件包含 `\documentclass` 并进入文档正文。LaTeX 依赖章节、宏包、图片或书目时，传入完整目录或 ZIP，保持相对路径。单个自包含的 `.tex` 先原样复制到一个临时项目目录。入口有歧义时再询问。
- 有用户给的原版 PDF 时，用 `--reference-pdf`。只有源码时，由流水线编译参考 PDF。不要用别的论文或不同版本的 PDF 对照。
- 使用现有本机转换器。缺少构建、Python、TeX 或 WPS 时，按[安装指南](../../../docs/INSTALL.md)定位实际缺项。项目输出目录必须是新目录，且位于输入项目之外。

## 先生成两种模式

在同一个新运行目录中使用同版本参考 PDF，分别保留原生版与高保真版的 DOCX、导出 PDF 和报告。

1. 原生版使用正常项目入口。用户指定主文件时加 `--main`，提供同版本 PDF 时加 `--reference-pdf`。首次生成后保留转换和渲染的基线。

   ```sh
   uv run --locked python apps/latex2word/project_pipeline.py project "$project" \
     --out "$run_directory/native" --converter target/release/tex2word
   ```

   查阅 `native/result/result.json` 的 `stages.reference.result.pdf.path`，用该路径作为两版共同的参考 PDF。退出码为 1 时检查报告和产物，区分质量门槛未通过与转换失败。

2. 用同一参考 PDF 生成高保真 DOCX。按[高保真生成与验收](../../../docs/features/pdf-replica.md)执行 `pdf_to_positioned_docx.py`、目标应用导出和比对。把高保真产物放在独立目录。

## 让用户选择

两版生成后，给出两份可打开的 DOCX 或预览，以及实测页数和关键差异。询问用户选择高保真还是原生模式，并等待选择。用户已经明确选择时直接进入对应分支。

- **高保真模式**优先贴近原版坐标和分页。正文按位置排布，编辑后整篇重排有限。交付高保真版和报告。
- **原生模式**保留正文连续选择与重排，以及原生表格和公式。选定后单独问用户「要对原生版进行排版矫正吗？」并等待答复。用户已明确说明是否矫正时，直接按该选择执行。
  - **进行矫正**：当前 Agent 读取[原生 DOCX 排版矫正 SOP](../../../sop/README.md)，根据每轮 WPS 实测直接调整，交付验收最好的原生版和差异报告。
  - **直接交付**：提供已生成的原生版和现有验收报告。

如受本机工具限制只能产出部分文件，说明缺失的模式或验证环节。保留参考 PDF、验收回执和独立候选供复验。
