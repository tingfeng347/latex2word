# 开发状态与验证边界

更新日期：2026-12-09。当前分支可用于本地试转，完整项目的可靠交付目标仍未达成。

## 布局样例的强调与字体

article-sample2e 的 `em` 环境和嵌套强调已修复；WPS 实际 PDF 现为外层斜体、内层 `additional` 正体。引用和诗行由共享 Quote 样式引入的默认斜体也已修复，保留显式强调与用户 reference-doc 样式。新增 8 项解析、3 项强调往返及 3 项引用样式测试通过，正文保持原生可编辑。具体行为、实际字体与证据见[字体与强调记录](typography-emphasis.md)。

最终样张显式使用 CMU Serif，并通过新建 WPS 实例加载已安装字体。实际 PDF 正文资源为 CMUSerif-Roman／Bold／Italic，平均 ink F1 从前轮 Helvetica Neue 的 0.286959 变为 0.352711，但整篇仍失败。引用修复前的 CMU 候选为 0.353897，不能把引用修复称为整篇指标提升。最终仍为 3 页，公式有实际缺字、数学资源为 DejaVuMathTeXGyre；5 个原生 OMML 不等于显示正确。标题间距、断行、分页和引号也存在差异。

WPS 适配器支持可选 `--fresh-instance`，绑定本次新增 PID、路径及启动身份，关闭工作副本后仅正常退出本次已确认无窗口的实例，保留用户原有进程。支持实际采集的浅色／深色高清控件模板，仍按完整控件精确像素校验。CMU 的 4 个字体副本保留在用户字体目录，未修改产品默认字体或自动映射。此前 NewComputerModern／Latin Modern 候选失败的原因仍不确定。

本轮最终普通 Rust workspace 为 1,164 通过、0 失败、23 忽略，格式与严格 Clippy 通过。严格 golden 仍为 23 通过、6 失败：convert 148/496（前轮 133/496，新增 15 例均首先报告 styles.xml 差异）、functions 138/13,022、parse 114/671、DOCX 读取 6/37、LaTeX 逆向 3/45、reverse_all 191/496（575 个阶段差异／错误）。未更改比较规则或期望。最新 PDF、全三页对照、回执及日志在本机 `output/font-resolution-20261209/`。样张使用调试构建，没有发布、重启工作台或推送远程。

## 公式引用语义修复

当前源码已修复普通 \ref 与 \eqref 指向公式时的混淆。兼容 IR 中两者都使用 ref_kind="equation"；普通 \ref 的裸编号标记只存在于内存状态，DOCX 清单另存可选的 ref_rendering.equation_bare_indices，因此从带清单 DOCX 回转 LaTeX 时可恢复原命令。该差异无法由单独的 Python 兼容 IR JSON 表示；只导出再导入该 JSON 时会丢失普通 \ref 的渲染区别。

crossref_target_ownership 的 3 项测试通过，覆盖公开 IR、DOCX 裸编号／括号显示，以及带清单 DOCX 的普通和 reconcile 回转；严格 crossref golden 也通过。该轮 convert 为 133/496；2026-12-09 引用样式修复后的最新严格结果见上一节。验证没有更改 golden 或其比较规则。

## 本轮原生公式与完整项目构建

原生公式回读现在保留函数名和参数、多个显示片段、delimiter 的全部参数、公式数组、上下横线和普通分组框；不支持的内容节点明确报错，不再静默丢失或复活清单中的旧公式。显式 roman 默认值、布尔属性和旧版 nary `lim` 兼容性也已修复。`mathsf`、`mathtt` 正向生成对应的原生数学字体，递归保留分式／下标中的字母，同时保持函数边界。实现和回归索引见[原生公式回读](native-math-readback.md)。

完整项目参考构建新增默认 MakeIndex 索引和已声明的 glossaries 术语表调度，包括缩略语和自定义符号表。辅助输入变化后重新构建，最多 8 遍 TeX 检查收敛，记录输入、输出和日志哈希。缺少工具、产物缺失或索引条目被拒收都会明确失败。实际 PDF 条目、排序、原项目不变和布局副本非干扰均有回归；支持范围见[辅助构建](reference-auxiliary-builds.md)。

这些改动没有把新的 WPS GUI 编辑、保存、重开结果混入程序化回归。随后固定发布版 `2867a44` 做了八项原生公式专项导出：目标显示行为通过，但严格整页比较失败，且原生另存未完成；默认 article 索引参考 PDF 已包含条目，但单双栏切换仍使代表性布局几何采集返回 `unavailable`。

## 前轮图注与提交整理

修复 DOCX 图注读取中的内容丢失：此前读取器先拼接顶层纯文本，再截取编号后的文字，会遗漏公式和加粗等内联对象。现在只剥离编号前缀和边缘空白，保留图注内部的公式、样式、文字与冒号；支持带格式或拆成多个 run 的前缀。图和表共用此修复。

没有转换清单的原生图形恢复也复用 LaTeX writer 的内联序列化，保留图注公式及格式，并按图注内容补入需要的宏包。两个原生图形回读测试已先失败、后通过；另有图／表、纯公式图注及带格式前缀的集成测试。这些是程序化 OOXML 回归，不冒充本轮重新进行过 WPS GUI 编辑。

回读测试所需的小型 DOCX 已移入 [fixtures/roundtrip](../crates/tex2word/tests/fixtures/roundtrip/README.md)，附原始来源与 SHA-256。Cargo 编译不再依赖本机 diagnostics 目录中的临时文件。既有的冻结项目语料单独入库；虚拟环境、转换输出和大型诊断记录保留在本地。

## 历史 WPS 结果的纠正

第十轮主记录原先只写到 050，因此不能把其中的高清选择失败当作最新状态。2026-12-06 的冻结 051 已通过默认 WPS 适配器完成正式普通 PDF、高清、全范围导出；采用绑定 WPS 12.1.29697、深色主题和 2 倍像素尺度的完整控件精确像素校验。其他外观仍拒绝推断。

该次正式输出为 4 页，严格视觉与可搜索文字验收失败，平均 ink F1 为 0.464492172330，转换报告仍有 7 条 warning。这说明导出流程已跑通，不能据此宣布转换质量通过。历史依据为本地 diagnostics/repair-051-validation/formal-pipeline-audit.md 及 output/local-product/repair-cycle-10/tikz-paper-native-wps-051/result/ 下的结果和回执；这些大型生成证据不随 Git 分发。

真实 WPS 保存样本曾移除转换器的 manifest。其正文、公式及原生图形回读现由已保存样本和对应回归覆盖，测试样本来源见上述 fixture 清单。新增图注修复尚未经过新一轮实际 WPS 保存／重开验证。

## 验证命令

在仓库根目录执行：

~~~sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
CARGO_INCREMENTAL=0 cargo test --workspace --exclude tex2word-goldens
CARGO_INCREMENTAL=0 cargo test -p tex2word-goldens --no-fail-fast
python -m unittest discover -s scripts -p 'test_*.py'
~~~

Python 命令需要 [项目依赖](../scripts/requirements-pdf-replica.txt)。涉及真实 TeX 的测试需要对应系统工具；被忽略的测试不计作通过。严格 golden 单列报告，未更新 fixture、归一化规则、白名单或验收门槛来消除差异。

2026-12-07 前轮提交整理时的实际结果（Rust 1.100.0、Python 3.12.14）：

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过，0 警告 |
| 普通 Rust workspace 测试，排除 goldens | 1,095 通过、0 失败、23 忽略 |
| Python `unittest` 全套 | 256 通过、0 失败 |
| 严格 golden 全套 | 22 通过、7 失败，涉及 6 个测试目标 |
| 仅暂存文件导出的 conversion 提交 | `cargo check --workspace --all-targets` 通过 |
| 仅暂存文件导出的 native roundtrip 提交和最终代码 | 全目标编译检查均通过 |
| `cargo build --release -p tex2word-cli` | 通过 |
| 发布版实际转换及移除 manifest 后的回读 | 通过，原生图形、图注公式与加粗保留 |

严格 golden 的失败分布如下。这里的数字是各 harness 报告的 case／row 数，不能与上表的 Rust 测试函数数量混加；crossref 遇首个差异停止，未给出全部差异数。

| 测试目标 | 差异 |
| --- | --- |
| [convert](../crates/tex2word-goldens/tests/convert.rs) | 496 例中 133 例 |
| [crossref](../crates/tex2word-goldens/tests/crossref.rs) | 首个差异为 `equation` 与 `equation_bare` 引用类型 |
| [functions](../crates/tex2word-goldens/tests/functions.rs) | 13,022 行中 75 行 |
| [parse](../crates/tex2word-goldens/tests/parse.rs) | 671 例中 114 例 |
| [reverse](../crates/tex2word-goldens/tests/reverse.rs) | DOCX 读取 37 例中 5 例；LaTeX 逆向 45 例中 2 例 |
| [reverse_all](../crates/tex2word-goldens/tests/reverse_all.rs) | 496 例中 175 例，合计 520 个阶段差异／错误 |

逆向的两例分别涉及旧 manifest 的双栏声明，以及旧 OMML 的 `lim` 形式被当前生成器规范化。完整旧行为一致性仍未恢复；新增功能的测试通过也不能抵消上述失败。

本机完整日志保存在 `diagnostics/commit-split-2026-12-07/`，包括普通测试、Python、严格 golden、Clippy、格式检查、暂存文件编译检查和发布版冒烟测试。日志与运行产物不入库；回归输入和测试源代码已入库，便于重新执行验证。提交顺序与依赖说明见[提交整理记录](commit-split-2026-12-07.md)。

### 2026-12-07/08 本轮最终验证

本机证据目录为 `diagnostics/math-native-properties-2026-12-07/`，与上面的历史结果分开保存。该轮 WPS、CLI 冒烟和工作台使用冻结发布版 `2867a44`，固定二进制 SHA-256 为 `4b2b4fad7b9b7fb3ddbe9281fab9273198860ed39b57f60d8f88d779d999d177`；当前源代码随后又加入 `572601c` 的分数类型修复，未重新发布工作台或重跑整套严格验证。

| 检查 | 结果 | 本机证据 |
| --- | --- | --- |
| 格式与严格 Clippy | 通过，0 警告 | `fmt.log`、`clippy.log` |
| 普通 Rust workspace，排除 goldens | 1,141 通过、0 失败、23 忽略 | `workspace.log` |
| Python 全套 | 261 通过、0 失败 | `python-suite.log` |
| 严格 golden | 22 通过、7 失败，仍涉及 6 个测试目标 | `strict-goldens.log` |
| 发布版构建 | 通过 | `release.log` |
| 固定发布版 DOCX 实际编辑回读 | 18 个原生公式案例和 1 个嵌套内容案例实际通过 `pdflatex`；4 个不支持属性负例明确失败且输出未覆盖 | `release-smoke-summary.json`、`release-smoke/` |
| 前轮实际索引及三类术语表参考构建 | 2 例收敛、PDF 含预期条目、源项目不变、布局副本非干扰通过；索引几何采集仍 unavailable；本轮未重复 | `diagnostics/native-math-readback-2026-12-07/reference-smoke/` |

严格 golden 的 convert 仍为 133/496、parse 为 114/671、reverse_all 为 179/496（560 个阶段差异／错误）；crossref 仍停在原来的 equation 引用类型差异。functions 为 87/13,022，DOCX 读取为 6/37，LaTeX 逆向为 3/45。新增的 40 个失败阶段已用新旧发布二进制逐项对照：正向 DOCX 各 ZIP part 一致，LaTeX 只增加必要的 `hyperref`、`natbib`、`amsmath` 或 `amssymb` 行，没有删除或正文变化；仍按严格结果记录为失败，没有更新 fixture、白名单、归一化规则或门槛。

前轮 `2aa5163` 的冒烟记录保留在 `diagnostics/native-math-readback-2026-12-07/`：曾因复用 ZipInfo 中断，随后又纠正了手填提交标签；其有效结果为 `release-binary-002.json` 校验的 `release-smoke-004`。本轮 `2867a44` 的最终身份由 `release-binary.json` 校验，最终结果为本轮目录内的 `release-smoke-summary.json`。这些是程序化 XML 编辑和实际 TeX 编译，不冒充 WPS 保存或整本验收。

## WPS 原生公式专项

WPS 12.1.29697 的专项导出为 1 页普通高清 PDF，8 个公式的显示检查通过：prescript 的 14 在 6 上方；visible、hidden、hphantom、vphantom 以及三种 `smash` 的可见性和分式未裁切检查通过。该专项不是完整项目验收。严格比较失败，mean ink F1 为 `0.027173184935651944`；PDF 搜索层检出 1 个 U+FFFD，数学字母 C 未可靠保留为可搜索 C。原生另存面板导航未能确认，已取消，没有 saved.docx、重开、to-latex 或保存后回读证据。详见 `diagnostics/math-native-properties-2026-12-07/wps-real-001/summary.json` 与 `report.md`。

## 本地工作台当前版本

2026-12-09 的只读检查发现，正在运行的工作台进程使用 `output/local-product/repair-cycle-10/toolchain/tex2word-b370d1b-20261208`。本轮没有重启它，其版本不包含随后提交的强调、WPS 实例和引用样式修复。运行参数与该文件的哈希保存在 `output/font-resolution-20261209/validation-summary.json`；不能将本轮调试样张的结果等同于工作台行为。

以下为 2026-12-07/08 的历史升级记录：当时将 `http://127.0.0.1:8765` 更新到转换器代码 `2867a447ba1fa6d01fa2fdf9f3a53d1d66eb52ac` 的固定发布版。固定二进制为 `output/local-product/repair-cycle-10/toolchain/tex2word-2867a44-20261207`，SHA-256 为 `4b2b4fad7b9b7fb3ddbe9281fab9273198860ed39b57f60d8f88d779d999d177`。

更新前确认 4 份历史任务均 completed，没有运行中或排队任务；更新后首页和 jobs API 均返回 HTTP 200，历史 `job.json` 的 SHA-256 逐一保持一致。旧固定二进制保留。命令、二进制哈希和任务哈希保存在本轮诊断目录的 `workbench-upgrade.json`。升级检查没有新建工作台转换任务；WPS 专项单独记录于上一节。前轮 `ec5b7d2` 的升级记录继续保存在 `diagnostics/commit-split-2026-12-07/workbench-upgrade.json`。

## 仍待完善

- 完整文档的浮动页、页首间距、表格宽度、数学字体和可搜索文字仍有实际差异。
- 严格 golden 仍存在失败，覆盖转换、解析和逆向路径；公式引用专项已通过，其他差异需要按真实行为逐项审查。
- 当前 WPS 控件像素校验的适用外观范围有限，不能视为跨版本、跨主题兼容承诺。
- 需要继续以新的实际项目和真实 WPS／Word 编辑、保存、重开结果验证内容、可编辑性与整本版式。
