# WPS 原生 PDF 导出适配器

`scripts/export_wps_pdf.py` 将 DOCX 交给本机 WPS 的“文件 → 输出为PDF”生成普通 PDF，成功后写入指定输出路径和绑定本次输入、输出的 JSON 回执。它不调用 LibreOffice、Word、图片拼接或其他 renderer，也不接受目录里已有的 PDF 作为本次结果。

## 新安装字体与独立实例

新增可选 `--fresh-instance`。2026-12-09 的本机实验中，同一 CMU Serif 四字形 DOCX 在原有 WPS 进程被替换为苹方，在安装字体后启动的新进程中使用了 CMUSerif-Roman、Bold、Italic、BoldItalic。会话注册或补全 fontTable 都没有使旧进程生效；这只证明本机该次字体加载差异，不能推断所有字体或 WPS 版本。

```sh
python3 scripts/export_wps_pdf.py input.docx output.pdf \
  --fresh-instance --timeout 120 --report renderer.json
```

该模式在同一条 `open -n -a APP UUID.docx` 中启动进程并传入工作副本，避免后续 `open -a` 将文档送回旧实例。只有新增 PID 唯一、bundle、应用路径、可执行文件匹配时才继续；回执保存原有 PID、选中 PID 与启动身份。文档关闭后，仅在本轮实例的 AX 根只剩菜单栏时，重新核对启动身份并请求正常退出，等待 PID 消失。外层发布还要求清理证据绑定同一新增 PID；额外窗口、模态窗、拒绝退出或超时均使本次运行失败。没有强杀进程。

初始化失败时若不能确认进程所有权或窗口状态，记录 `instance_cleanup.status=not-attempted` 并保留现场；不会把未清理声明为成功。默认模式继续复用已有 WPS，不请求退出。该选项不负责安装字体，也不保证所选字体有字形覆盖或排版通过。

57 项导出控制、42 项流水线和 5 项品质控件测试通过。正式脚本实际导出了 `output/font-resolution-20261209/layout-cmu-wps.pdf`：3 页、普通 PDF、高清、输入哈希不变、UUID 文档关闭、本轮 PID 正常退出，原有进程保留。整篇严格平均 ink F1 为 0.353896968389，仍失败；原生字体与完整页面见该目录的 `full-font-evidence.json`、`cmu-acceptance.json`、`cmu-verify/`。

## 本轮浅色外观核验

article-sample2e 的强调修复复测遇到了真实的浅色 WPS 控件：完整可见标签是“高清品质（文件体积大）”，但与此前深色模板不同，第一次正式导出因此拒绝发布 PDF，并关闭了自己的 UUID 副本。现在加入这次原生窗口采集的浅色完整控件，保留深色模板；两者都绑定 WPS 12.1.29697、2 倍像素尺度和 SHA-256，仍要求整张控件 RGB 逐像素相同。其他版本、部分标签或单像素变化继续失败。没有切换用户的系统主题。

新模板的原始采集路径与哈希见 [浅色模板元数据](../scripts/assets/wps-quality/high-12.1.29697-light-2x.json)。5 项控件测试和 43 项导出适配器控制测试通过；随后同一强调样例完成真实 WPS 普通 PDF、高清、1–3 页导出，输入哈希不变、UUID 副本关闭。该样例的严格整篇视觉验收仍失败，不能把导出成功视为排版通过。样例、局部字体资源核对与指标见 [强调修复记录](typography-emphasis.md)。

## 2026-12-06 的支持边界

本机 WPS 12.1.29697 目前不能完成严格自动导出。单文档预览的“多文件输出”打开添加文件框，并非切换到列表；范围组只报告文档总页数，不提供所选起止页，预览导航的 `1` 和 `/4` 也不能证明输出范围。046 原生浮层取证进一步找到真正入口：“效果预览设置 → 显示为列表”。该设置菜单是独立顶层窗口，主窗 AX／截图会漏掉它；菜单项的 AX 标签为空，但有原生 frame，实际 CUA 选择后单文档即可出现真实起止页字段，无需添加第二份文档。worker 仍只接受实际列表；未切换的预览明确失败并尝试安全关闭所属导出窗及 UUID 工作副本。

品质也存在已证实的辅助功能缺口：画面显示“标准品质”时，popup 的 AXTitle 仍可为“高清品质”。仅匹配标题或收到 AXPress 成功回执都不能证明已选高清。046 已经通过真实 CUA 选择并捕获主窗可见的完整高清标签，但枚举及主动读取 AXValue、AXSelected、AXSelectedChildren、AXMenuItemMarkChar 仍无有效选中值。worker 要求控件实际 AXValue 精确为高清，因此仍会失败，不发布 PDF。控制测试中的显式 AXValue 正例只隔离验证其他边界，不代表此 WPS 版本已提供该值。离线 Vision 对精确 AX 控件裁剪的完整高清标签给出 confidence=0.5；该视觉探针尚未接入产品成功路径。

上述 UI 诊断不是恢复自动支持或新的交付通过。此前成功回执也不能替代当前候选的真实 WPS 导出。证据见 [046 独立浮层、列表与高清取证](../diagnostics/wps-floating-menu-046/observations.md)、[旧标准品质反例](../diagnostics/wps-single-preview-range/preview-quality-mismatch.png) 和 [045 控制测试](../diagnostics/repair-045-validation/wps-quality-selection-green.log)。047 新正式项目运行已经到达真实列表，随后在品质选中值核验处失败；未发布 PDF，输入 SHA256 不变、UUID 副本已关闭，见 [047 原生回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-047/result/renderer-report.json)。后续 worker 在列表选中核验后记录独立 `verify-pdf-settings` 阶段，避免把品质失败误标为等待列表；[43 项回归](../diagnostics/wps-failure-stage-047-green.log)通过。

048、049又各用新目录、新UUID从完整输入项目运行正式流水线，均在`verify-pdf-settings`因相同的高清选中值不可核验而失败；`owned_document_closed=true`、输入DOCX哈希不变，没有发布`target-export.pdf`。049约12.191秒完成失败清理。两次实际回执仍为失败，不用手动诊断PDF覆盖：[048](../output/local-product/repair-cycle-10/tikz-paper-native-wps-048/result/renderer-report.json)、[049](../output/local-product/repair-cycle-10/tikz-paper-native-wps-049/result/renderer-report.json)。048真实手动导出的完整4页严格视觉均值仍为0.4447315093，未达到门槛；见[独立诊断严格报告](../diagnostics/wps-current-048/strict-summary.json)。

049另有两份独立CUA诊断导出，均实际审阅普通PDF、高清及完整范围，并在导出后关闭对应测试文档；最终窗口菜单仅列首页，GUI已释放。[操作员与关闭回执](../diagnostics/wps-native-text-049/gui-export-audit.json)明确不属于正式自动流水线。完整4页严格平均F1仍为0.4447315093，视觉及第1页可搜索文字失败；一页命名空间专项F1为0.1583820461，视觉失败。两组全部参考／候选PNG与048分别逐字节相同，不能用049属性结构补修声称WPS像素改善，也未恢复自动支持。[完整项目严格结果](../diagnostics/wps-current-049/strict-summary.json)、[专项严格结果](../diagnostics/wps-native-text-049/strict-summary.json)、[049交付总门槛仍为false](../diagnostics/repair-049-native-text-attributes/delivery-validation.json)。

050正式完整项目使用新目录和UUID，仍在`verify-pdf-settings`因无法取得可验证的高清选中值而失败，verify跳过，没有`target-export.pdf`；约11.923秒完成失败清理，本次工作副本已关闭，源DOCX哈希不变。该回执没有保存本轮popup的原始AXValue，不能把049的原始空值快照写作050实测快照，也没有因此恢复自动支持。[050正式失败与关闭回执](../output/local-product/repair-cycle-10/tikz-paper-native-wps-050/result/renderer-report.json)。

050另做一次仅在`settings.xml`指定STIX Two Math的受控诊断：真实WPS普通PDF、高清、1–4页导出完成后立即关闭测试文档。实际PDF仍使用DejaVuMathTeXGyre，没有STIX字体资源，三个公式字形的ToUnicode仍为FFFD；原严格验证exit1，平均F1仍为0.4447315093，8张参考／候选PNG与049分别同字节。该实验只证明本输入的settings-only选择未生效，没有测试到STIX实际渲染，也不支持更换产品默认字体或绕过搜索文字失败。[操作员及关闭回执](../diagnostics/wps-math-font-050/gui-export-audit.json)、[实际字体与严格后验分析](../diagnostics/wps-math-font-050/post-export-analysis.md)。

本次已用真实 WPS 运行一次单预览失败路径：在范围不可核验时停止，没有发布 PDF，输入 DOCX SHA256 前后相同，所属 UUID 导出窗与工作副本均关闭，回执记录 `failed-export-cleaned-up`；全过程约 17.6 秒。这验证了失败清理，不代表导出成功。见 [原生失败路径回执](../diagnostics/current-native-045/fail-closed-probe.json)。更新后的 43 项控制测试通过，见 [完整日志](../diagnostics/repair-045-validation/wps-all-controls.log)。

## 已验证的环境

2026-11-28 在 macOS 15.8.3、WPS 12.1.29697 build 29697 的中文界面验证。应用 bundle 为 `com.kingsoft.wpsoffice.mac`，默认路径为 `/Applications/wpsoffice.app`。这些值来自本机应用 `Contents/Info.plist` 与实际运行回执。其他版本、英文界面、Windows 和 Linux 的兼容性未验证；此适配器只支持 macOS，并在控件不匹配时失败。

需要图形登录会话、已安装的 WPS、Python 3，以及 `pypdf`。仓库 PDF 工具依赖清单 `scripts/requirements-pdf-replica.txt` 包含 `pypdf`。本次使用 Codex workspace dependencies 提供的 Python；普通系统 `python3` 在此机器上没有安装 `pypdf`，会在打开 WPS 之前明确失败。运行终端或其宿主还需要已有的 macOS 辅助功能权限。适配器只检查权限，不自行申请或修改权限。

WPS 必须没有等待处理的现有弹窗，PDF 输出设置应为“高清品质（文件体积大）”，输出位置应为本地目录，完成提示应处于启用状态。脚本会验证并必要时切回普通“PDF”，拒绝“扫描型 PDF”。不识别的对话框、质量设置或控件不会被盲点。执行期间不要操作 WPS；多个适配器进程会通过本机文件锁互斥，但该锁不能阻止真实用户的同时操作。

## 调用

```sh
python3 scripts/export_wps_pdf.py input.docx output.pdf \
  --timeout 120 \
  --report renderer.json
```

`INPUT.docx OUTPUT.pdf` 是必需的位置参数。`--timeout` 是整个适配器的秒数上限，默认 120，最小 5；`--report` 默认使用 `OUTPUT.pdf.wps.json`。`--application` 可指定同一 bundle 的其他安装路径。输出必须使用尚不存在的新路径；拒绝覆盖已有文件。

与 CLI renderer seam 对接：

```sh
tex2word render \
  --command 'python3 scripts/export_wps_pdf.py {input} {output} --timeout 120 --report renderer.json' \
  input.docx output.pdf
```

CLI 会将 `{output}` 替换成它自己的唯一暂存 PDF 路径。适配器按收到的精确路径写入；回执的 `output.path` 也记录收到的路径。若上层随后更名发布，应由上层另外记录最终路径并核对同一 PDF SHA256。批量任务必须为每个 case 指定不同的 `--report`，不可共用同名回执。

## 执行和校验边界

1. 验证 DOCX 包、记录输入 SHA256，创建 UUID 命名的独立工作副本。只打开副本，避免复用 WPS 已经打开的同名缓存。
2. 通过 macOS ApplicationServices / CoreFoundation 的辅助功能接口定位“文件 → 输出为PDF”。不使用屏幕坐标、键鼠坐标录制或 System Events Apple Events。
3. 仅接受可读的真实导出列表。按副本的完整唯一文件名定位导出行，明确取消其他行的选中状态，再回读确认仅导出该行。验证普通 PDF 为 1、扫描型为 0、实际选中的高清 AXValue，以及该行的输出起止字段为 `[1, WPS 显示的总页数]`。不可读的单预览明确失败。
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

## 本次连续验收

2026-11-28 完成四轮连续原生导出，期间没有手工替换 PDF 或手工完成对话框：

| 输入 | 输出 | 页数 | 秒数 | 回执 |
| --- | --- | ---: | ---: | --- |
| 新 Alpha 项目，原生公式和表格 | `alpha-final.pdf` | 1 | 10.453 | `alpha-final-renderer.json` |
| 新 Beta 项目，不同正文 | `beta-final.pdf` | 1 | 10.501 | `beta-final-renderer.json` |
| 多文件、BibTeX、公式和表格 smoke | `smoke-wps.pdf` | 1 | 10.465 | `smoke-renderer.json` |
| 自然分页 Beta，40 段 | `beta-multipage-wps.pdf` | 4 | 11.079 | `beta-multipage-renderer.json` |

输出和回执均位于 `output/wps-adapter-acceptance/`；四份回执均为 `passed`，源 SHA256 未变，普通 PDF 为 1、扫描型为 0，导出范围与实际 PDF 页数一致，并确认本次导出弹窗关闭。前两个 Beta 段落之间原有 `\newpage` 未在转换 DOCX 中形成分页，因此该输出如实记录为 1 页；独立的 40 段样例自然形成 4 页，未修改适配器来迁就页数。

Codex computer-use 审阅已在 WPS 中打开工作 DOCX，查找 `Beta paragraph 40` 得到一项并看到状态栏 `4/4`；打开最终 `beta-multipage-wps.pdf`，同样找到一项、结果标记第 4 页，跳到 `4/4` 后看见末两段完整。第一次 Alpha 普通 PDF 的手工路径探查也通过唯一正文 token 查找，并看到公式及表格。该审阅由 Codex CUA 执行，不是真实人类或实际人工修稿；未单独计时，`minutes=null`。

这只证明原生 WPS 导出和文件绑定流程有效，不证明 PDF 与 LaTeX 参考的整体版式或文本保真度已经通过。已观察到 WPS DOCX 状态栏提示“缺失字体”，原因不确定；`pypdf` 提取 Alpha/smoke 数学符号时存在替换字形，而已查看的 Alpha 公式视觉可读。严格保真度必须由上层独立指标与 CUA 逐项评审，不得由本适配器的 `passed` 代替。

## 不操作 GUI 的回归测试

```sh
python3 -m unittest discover -s scripts -p test_export_wps_pdf.py -v
```

控制测试覆盖旧输出拒绝、非 PDF 拒绝、PDF 新鲜度、WPS/其他 renderer 的元数据、页数不符、DOCX 包错误、报告与源路径冲突、Qt 平铺导出行的文件名/范围绑定、重复控件歧义、worker 超时后的失败回执，以及只关闭本次 UUID 窗口、保留其他文档、拒绝身份歧义/未知弹窗、仅对明确绑定的 UUID 保存提示选择“不保存”。测试不会打开或操作 WPS；真实连续导出证据以上述回执和 Codex CUA 记录为准。
