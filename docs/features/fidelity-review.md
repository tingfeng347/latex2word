# 视觉差异审查

`tex2word review` 在本地比较两份 PDF 或两个页面图像目录，输出页数、逐页像素误差、变化像素占比和主要差异区域。检查 Word/WPS 版式时，先用目标应用将 DOCX 导出为 PDF。

```sh
tex2word review reference.pdf target-export.pdf --output review.json
tex2word review pdf-pages/ word-pages/ --output review.json
```

PDF 默认以 144 DPI 栅格化，可用 `--render-dpi` 指定 72 至 300 DPI。用 `--max-regions` 指定每页保留的差异区域数，默认 12。

需要矫正排版时，由用户当前会话的 Agent 读取报告、检查参考 PDF 和可编辑 DOCX、实施必要调整，再用 WPS 导出复验。操作步骤见[原生 DOCX 排版迭代 SOP](../../sop/README.md)。

`tex2word render` 可通过外部渲染器导出 PDF。命令模板按参数直接执行，支持 `{input}`、`{output}` 和 `{output_dir}`。外部渲染器应将 PDF 写到 `{output}`。
