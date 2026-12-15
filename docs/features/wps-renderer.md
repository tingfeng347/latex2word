# WPS 原生 PDF 导出适配器

`apps/latex2word/export_wps_pdf.py` 将 DOCX 交给本机 WPS 的“文件 → 输出为PDF”生成普通 PDF，成功后写入指定输出路径和绑定本次输入、输出的 JSON 回执。它不调用 LibreOffice、Word、图片拼接或其他 renderer，也不接受目录里已有的 PDF 作为本次结果。

## 新安装字体与独立实例

可用 `--fresh-instance` 启动独立的 WPS 实例，让 WPS 在启动时重新加载字体。适配器核对新增进程的身份，在本次工作副本关闭、确认该实例没有文档窗口后请求正常退出。安装字体需在启动前完成。

## 已验证的环境

已在 macOS 15.8.3、WPS 12.1.29697 build 29697 的中文界面验证。应用 bundle 为 `com.kingsoft.wpsoffice.mac`，默认路径为 `/Applications/wpsoffice.app`。这些值来自本机应用 `Contents/Info.plist` 与实际运行回执。其他版本、英文界面、Windows 和 Linux 的兼容性未验证；此适配器只支持 macOS，并在控件不匹配时失败。

需要图形登录会话、已安装的 WPS、Python 3.12 或更高版本以及 `pypdf`。在仓库根目录运行 `uv sync --locked --python 3.12`，按[项目清单](../../pyproject.toml)和[锁定版本](../../uv.lock)安装依赖。运行终端或其宿主还需要已有的 macOS 辅助功能权限。适配器只检查权限，不自行申请或修改权限。

WPS 必须没有等待处理的现有弹窗，PDF 输出设置应为“高清品质（文件体积大）”，输出位置应为本地目录，完成提示应处于启用状态。脚本会验证并必要时切回普通“PDF”，拒绝“扫描型 PDF”。不识别的对话框、质量设置或控件不会被盲点。执行期间不要操作 WPS；多个适配器进程会通过本机文件锁互斥，但该锁不能阻止真实用户的同时操作。

导出列表上有时会短暂出现名为 `KToolTipWidget` 的 Qt 提示窗。适配器每隔 0.25 秒重新读取一次辅助功能树，最多重读三次。若提示窗仍在，适配器会保留该弹窗的阻塞状态。这个处理不会关闭或跳过其他对话框。

## 调用

```sh
uv run --locked python apps/latex2word/export_wps_pdf.py input.docx output.pdf \
  --timeout 120 \
  --report renderer.json
```

`INPUT.docx OUTPUT.pdf` 是必需的位置参数。`--timeout` 是整个适配器的秒数上限，默认 120，最小 5；`--report` 默认使用 `OUTPUT.pdf.wps.json`。`--application` 可指定同一 bundle 的其他安装路径。输出必须使用尚不存在的新路径；拒绝覆盖已有文件。

与 CLI renderer seam 对接：

```sh
tex2word render \
  --command 'uv run --locked python apps/latex2word/export_wps_pdf.py {input} {output} --timeout 120 --report renderer.json' \
  input.docx output.pdf
```

CLI 会将 `{output}` 替换成它自己的唯一暂存 PDF 路径。适配器按收到的精确路径写入；回执的 `output.path` 也记录收到的路径。若上层随后更名发布，应由上层另外记录最终路径并核对同一 PDF SHA256。批量任务必须为每个 case 指定不同的 `--report`，不可共用同名回执。

## 执行和校验边界

1. 验证 DOCX 包、记录输入 SHA256，创建 UUID 命名的独立工作副本。只打开副本，避免复用 WPS 已经打开的同名缓存。
2. 通过 macOS ApplicationServices / CoreFoundation 的辅助功能接口定位“文件 → 输出为PDF”。不使用屏幕坐标、键鼠坐标录制或 System Events Apple Events。
3. 仅接受可读的真实导出列表。按副本的完整唯一文件名定位导出行，明确取消其他行的选中状态，再回读确认仅导出该行。验证普通 PDF 为 1、扫描型为 0、通过 AXValue 或已验证的原生控件截图确认高清品质，以及该行的输出起止字段为 `[1, WPS 显示的总页数]`。如果当前是单文档预览，可在 WPS 的“效果预览设置”中选择“显示为列表”，再用新输出路径重试。控件图像验证限于已收录的 WPS 版本、外观和像素倍率，模板见[适配器资源](../../apps/latex2word/assets/wps-quality)。
4. 读取对话框里完整的实际输出目录，等待 UUID 同名 PDF。不能只相信“源文件夹”字样：实测该标签下仍可能保留上次的目录。
5. 只有看到“成功输出 1 个 PDF 文档”才继续。先关闭本次创建的完成提示和底层导出窗，再按完整 UUID 文件名定位本次工作副本窗口；仅当恰有一个同名窗口且它自身恰有一个关闭按钮时才关闭它，并等待该窗口消失。其他文档和原有 WPS 进程保持不动。若关闭时出现保存提示，只有提示明确包含本次 UUID 文件名、且唯一包含“保存”和“不保存”按钮时才选择“不保存”。未知或身份不明的弹窗会原样保留，worker 以失败状态写入 `working_copy_cleanup`，不会继续操作。不会执行保存、另存或保存全部；只有显式使用 `--fresh-instance` 时才请求正常退出本次新建且已确认无窗口的实例，不强杀 WPS。
6. 等待文件稳定，检查 `%PDF-`、创建新鲜度、非加密、页数与 WPS 范围一致、Creator 或 Producer 标识 WPS，并核对源文件和工作副本 SHA256 未变。实测 WPS 的 Creator 是 `WPS 文字`，Producer 是 macOS Quartz，因此不能只要求 Producer 包含 WPS。
7. 完成上述 UI 清理后才继续校验 PDF，并仅把校验通过的原生 PDF 字节复制到新输出文件，校验最终 SHA256，然后写 `status=passed`。若 PDF 已由 WPS 生成但 UUID 工作副本无法安全关闭，回执会记录原生导出成功和清理失败；该次适配器运行返回失败，不发布 PDF。

原生导出使用 UUID 文件名，因而不会覆盖已有 PDF。工作副本、请求、阶段记录和原生 PDF 保留作恢复证据，位置都可由回执追踪。它们不是需要发布的额外交付件。适配器会在成功导出后及时关闭自己打开的 UUID 工作副本，但不会清理其文件或用户目录。

每个 `open` / `pgrep` 子进程有独立超时，辅助功能调用设置 1 秒消息超时，UI worker 有父进程硬超时，父进程另设总时限。worker 为失败／超时后的安全清理预留最多 10 秒：仅取消以精确文件名及输出名绑定的本次预览，或身份明确且无外来选中行的列表，再关闭自己的 UUID 工作副本；未知模态窗或外来选中行会阻止清理。父进程硬超时仅终止自己的 worker，不终止 WPS。控件缺失、已有模态窗、错误页数、旧 PDF、其他 renderer 的 PDF、输入变化或工作副本清理失败均返回非零，保留 `status=failed`、原始 `failure_stage` 和 `failure_error`。若清理未完成，先查看回执 `ui_evidence.stage`、`ui_evidence.working_copy_cleanup` 和 `recovery`，只处理明确列出的 UUID 工作副本，再用新输出路径重试；脚本不会代为关闭来源不明的对话框或其他文档。

## 回执

成功的关键字段形状如下；摘要值由实际文件计算，不能用示例替代：

```json
{
  "schema_version": 1,
  "status": "passed",
  "success": true,
  "method": "native-ui-export",
  "application": {
    "bundle_id": "com.kingsoft.wpsoffice.mac",
    "version": "12.1.29697",
    "build": "29697",
    "path": "/Applications/wpsoffice.app"
  },
  "input": {
    "path": "/absolute/input.docx",
    "sha256": "<computed>",
    "sha256_after": "<computed>",
    "unchanged": true
  },
  "output": {
    "path": "/absolute/output.pdf",
    "sha256": "<computed>",
    "pages": 4,
    "bytes": 43720,
    "creator": "WPS 文字",
    "producer": "<actual metadata>"
  },
  "working_copy": {
    "path": "/temporary/tex2word-wps-<uuid>.docx",
    "sha256": "<computed>"
  },
  "ui_evidence": {
    "stage": "native-success",
    "success": true,
    "native_export_success": true,
    "selected_files": ["tex2word-wps-<uuid>.docx"],
    "expected_pages": 4,
    "normal_pdf": 1,
    "scanned_pdf": 0,
    "quality": "high",
    "page_range": [1, 4],
    "native_output": "/actual/export/directory/tex2word-wps-<uuid>.pdf",
    "success_message": "成功输出 1 个 PDF 文档",
    "owned_dialogs_closed": true,
    "owned_document_closed": true
  },
  "working_copy_cleanup": {
    "status": "closed",
    "window_title": "tex2word-wps-<uuid>.docx",
    "save_prompt_dismissed": false
  },
  "stage": "complete",
  "started_at": "<UTC ISO timestamp>",
  "finished_at": "<UTC ISO timestamp>",
  "elapsed_seconds": 11.079
}
```

失败回执仍包含 schema、method、输入/输出路径、时间和可用的 UI 阶段，但 `status=failed`、`success=false`，并有 `error` 和恢复说明。失败回执不能作为导出成功的证据。

## 不操作 GUI 的回归测试

```sh
uv run --locked python -m unittest discover -s apps/latex2word -p 'test_export_wps_pdf.py' -v
```

控制测试覆盖旧输出拒绝、非 PDF 拒绝、PDF 新鲜度、WPS/其他 renderer 的元数据、页数不符、DOCX 包错误、报告与源路径冲突、Qt 平铺导出行的文件名/范围绑定、重复控件歧义、worker 超时后的失败回执，以及只关闭本次 UUID 窗口、保留其他文档、拒绝身份歧义/未知弹窗、仅对明确绑定的 UUID 保存提示选择“不保存”。测试不会打开或操作 WPS；最近一次真实流程结果见[开发状态](../maintenance/development-status.md)。

## 验证编辑后重排

在仓库根目录执行以下命令。把 `src` 指向已有原生转换结果，确保原文档的 WPS 回执与 `converted.docx`、`target-export.pdf` 相符。编辑副本使用新目录，原件保持不变。两次导出要使用相同的应用、字体和输出设置。

```sh
src=output/example/result
probe=$(mktemp -d)
app=apps/latex2word
uv run --locked python "$app/native_reflow.py" prepare \
  "$src/converted.docx" "$probe/edited.docx" > "$probe/prepare.json"
uv run --locked python "$app/export_wps_pdf.py" \
  "$probe/edited.docx" "$probe/edited.pdf" --report "$probe/renderer-report.json" --timeout 210
uv run --locked python "$app/native_reflow.py" compare \
  "$src/converted.docx" "$probe/edited.docx" "$src/target-export.pdf" "$probe/edited.pdf" \
  > "$probe/comparison.json"
```

`prepare` 在可定位的正文段尾追加一个文本运行，拒绝覆盖已有文件。`compare` 核对两个 DOCX 解包后各部件是否只有预期编辑，再检查导出 PDF 中的插入标记、前后两段的规范化文字、上游位置和下游移动。下游需移到后页、同页下移至少 12 磅，或在有对应分节几何证据的情况下移到右栏。总页数可以不变。证据不足时 `compare` 返回 1，详细原因保存在 JSON 中。

这项局部检查适用于从左到右的正文。它允许跨页时夹入页眉、页脚等文字，不能证明整篇文档、每个公式或所有图表在任意编辑后都能正确重排。命令不会自行认证渲染器，仍需核对两份 WPS 导出回执。

### 核对重排测试中的 LaTeX 回写

使用同一版本的转换器分别回写两份 DOCX。`original.tex` 是未编辑 DOCX 的回写结果，需与项目的原始源文件分开存放。

```sh
converter=target/release/tex2word
"$converter" to-latex "$src/converted.docx" -o "$probe/original.tex"
"$converter" to-latex "$probe/edited.docx" -o "$probe/edited.tex"
uv run --locked python "$app/native_reflow.py" readback \
  "$src/converted.docx" "$probe/edited.docx" "$probe/original.tex" "$probe/edited.tex" \
  > "$probe/readback.json"
```

`readback` 先验证两个 DOCX 之间只有 `prepare` 产生的改动，再检查回写结果。完整新增文本和每个标记都应恰好出现一次，移除新增文本后，两份 TeX 文件必须逐字节一致。检查失败返回 1。这个检查可以发现命令成功却遗漏编辑的情况。它不判断新增文字在 LaTeX 中的位置，也不证明任意修改或源代码格式都能还原。
