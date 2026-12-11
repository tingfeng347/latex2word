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

## 两种模式对比（2026-12-11）

README 的模式对比继续使用同一份 DeTikZify arXiv v3 源码及官方参考 PDF。高保真版采用 2026-12-11 的 WPS 导出；原生版采用同日第三轮双表矫正产物，包含此前的首页调整。它是已矫正的交付候选，不是默认转换结果，也未证明是所有候选中的最优解。

| 项目 | 高保真版 | 已矫正原生版 |
| --- | --- | --- |
| DOCX | [下载](high-fidelity.docx) | [下载](native-refined.docx) |
| 页数（原版 29 页） | 29 | 33 |
| 与原版同页的图表标题 | 16/16 | 5/16 |
| 语义数据表 / OMML 公式 | 0 / 0 | 12 / 62 |
| 主要限制 | 文字按坐标排布；第 28 页可搜索字符覆盖率低于 99.5% 门槛 | 全文多 4 页，其他图表仍有落页和样式偏差 |
| 验证证据 | [验收报告](high-fidelity-acceptance.json) · [WPS 回执](high-fidelity-wps.json) | [结构、图表与底纹核对](native-refined-audit.json) · [WPS 回执](native-refined-wps.json) |

高保真 DOCX 中的 22 个单格表用于旋转文字定位，不是论文数据表。原生版 84 个目标表格单元格的底色采样与参考 RGB 一致；图表标题累计落页绝对误差为 46 页次。原生编辑能力基于包内结构检查，尚未在编辑器中逐项验证。高保真版的视觉与结构分项通过，搜索文字分项失败，因此整体验收未通过。

截图完整保留每页内容，不裁切、不美化。新版文件名为 `high-fidelity-page-{1,2}.png` 与 `native-refined-page-{1,2}.png`；`latex2word-page-{1,2}.png` 保留默认原生转换的旧对比，以免混淆矫正前后效果。

[截图与文件来源](two-mode-provenance.json)记录输入 PDF 哈希、实际页数、DOCX 哈希、对象数量及截图哈希。回执和报告保留生成时的本地路径；离开原机器后可用其中哈希与本目录文件核对。

重新生成截图时，对来源记录中的每份 PDF 执行：

```sh
pdftoppm -r 115 -f 1 -l 1 -singlefile -png input.pdf mode-page-1
pdftoppm -r 115 -f 2 -l 2 -singlefile -png input.pdf mode-page-2
```
