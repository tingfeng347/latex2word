# DeTikZify 转换对比

样本是 Jonas Belouadi、Simone Paolo Ponzetto 和 Steffen Eger 的 NeurIPS 2024 论文 [DeTikZify: Synthesizing Graphics Programs for Scientific Figures and Sketches with TikZ](https://arxiv.org/abs/2405.15306v3)。论文标注 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。归档保留上游源码及随附素材的原始文件和声明。论文致谢中的 [OpenMoji](https://openmoji.org/) 图标适用 [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)。

## 对比设置

- 输入是[未改动的 arXiv v3 整篇 LaTeX 源码](arxiv-2405.15306v3-source.tar.gz)，包含章节、正式书目、TikZ、插图和附录。入口为 `detikzify.tex`，源码归档 SHA-256 为 `e0c46b9be680f61948a6a66e01122742c1b78a94e443aa2809bcf4f85edc8928`。
- 上游用 [rstex2word a99e34b](https://github.com/yfyang86/rstex2word/commit/a99e34b808f5fb3767783e277f5cbb6555c6414b) 的 release 构建，当前版用 `6a46138` 加本仓库修复的 debug 构建。两版从同一展开目录运行默认 `convert`，使用相同日期环境。
- 两份 DOCX 分别通过同一台 macOS 上的 WPS 12.1.29697 以高清、普通 PDF、全页范围导出。对照是 [arXiv 官方 PDF](https://arxiv.org/pdf/2405.15306v3)。截图取自对应 PDF，未修饰文档内容。
- 本次是该样本的对照检查，记录了可见差异和缺图修复。页数仅用于比较分页，完整版式仍有差异。

## 观察结果

| 检查项 | 官方参考 | [上游 DOCX](rstex2word.docx) | [当前 DOCX](latex2word.docx) |
| --- | --- | --- | --- |
| 页数 | 29 | 99 | 33 |
| 标题与作者区 | [第 1 页](reference-page-1.png) | [第 1 页](rstex2word-page-1.png)可见模板命令 | [第 1 页](latex2word-page-1.png)清除该处命令残留 |
| Figure 1 | [第 2 页页首](reference-page-2.png)有图和图注 | [第 2 页](rstex2word-page-2.png)只有图注 | [第 2 页](latex2word-page-2.png)保留图和图注，图位低于参考 |

当前版的 Figure 1 使用组合图片承载图形。旧版 minted 冻结缓存无法被本机 TeX 使用时，转换器以原始代码文本重试组合图，并在转换报告中记录语法高亮的降级。两份 DOCX 和截图可用 [SHA256SUMS](SHA256SUMS) 校验。

## 复现

在仓库根目录展开归档，再进入展开后的目录。将 `TEX2WORD_BIN` 设为对应版本二进制的绝对路径，每个版本分别执行，使用不同输出名。

```sh
export SOURCE_DATE_EPOCH=315532800 FORCE_SOURCE_DATE=1 TZ=UTC
"$TEX2WORD_BIN" convert detikzify.tex -o /absolute/path/result.docx --report /absolute/path/result.json
```

回到仓库根目录后，用 [WPS 适配器](../../../docs/features/wps-renderer.md) 导出，再用同一分辨率渲染对应页面。

```sh
.venv-project-pipeline/bin/python apps/latex2word/export_wps_pdf.py \
  /absolute/path/result.docx /absolute/path/result.pdf --timeout 150
pdftoppm -r 115 -f 1 -l 1 -png /absolute/path/result.pdf /absolute/path/page
```
