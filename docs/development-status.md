# 开发状态与验证边界

更新日期：2026-12-07。当前分支可用于本地试转，完整项目的可靠交付目标仍未达成。

## 本轮改进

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

2026-12-07 本轮实际结果（Rust 1.100.0、Python 3.12.14）：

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

## 本地工作台当前版本

2026-12-07 已将 `http://127.0.0.1:8765` 的转换器更新到代码提交 `ec5b7d24d69db1ad6fa6a12ef7fc6b20fc1b95dc` 的发布版。刷新页面后可继续试转。固定二进制保存在 `output/local-product/repair-cycle-10/toolchain/tex2word-ec5b7d2-20261207`，SHA-256 为 `f87f91968205dc26ed3b13e51e4e3e1354b16ae0d63bb598b4c70bcf501537d3`。后续文档提交不改变该二进制的代码身份。

更新前确认没有运行中或排队任务；更新后首页和 jobs API 均返回 HTTP 200，4 份历史 `job.json` 的 SHA-256 逐一保持一致。旧固定二进制保留。具体命令、二进制哈希和任务记录哈希保存在上述诊断目录的 `workbench-upgrade.json`，实际转换记录见 `release-smoke.json`。这次检查覆盖服务启动和程序化转换；没有新建工作台转换任务或重新操作 WPS。

## 仍待完善

- 完整文档的浮动页、页首间距、表格宽度、数学字体和可搜索文字仍有实际差异。
- 严格 golden 仍存在失败，覆盖转换、解析、引用和逆向路径；失败需要按真实行为逐项审查。
- 当前 WPS 控件像素校验的适用外观范围有限，不能视为跨版本、跨主题兼容承诺。
- 需要继续以新的实际项目和真实 WPS／Word 编辑、保存、重开结果验证内容、可编辑性与整本版式。
