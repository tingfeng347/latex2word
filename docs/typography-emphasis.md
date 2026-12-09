# 布局样例的字体与强调格式修复

本轮针对 `corpus/blind-v1/projects/article-sample2e/sample2e.tex` 的实际输出。修复了强调格式丢失和嵌套强调方向错误，字体家族匹配与整篇排版仍未解决。没有更改默认正文字体、严格验收门槛或 golden 比较规则。

## 已修复的行为

原解析器将 `em` 环境视为未知透明容器，丢失外层斜体，并将 `\emph` 与显式 `\textit` 都映射成固定斜体。因此参考稿中的整段斜体和正体 `additional`，在旧 WPS PDF 里正好相反。

现在在解析当前形状上下文中解析 `\emph`、`\em` 与 `em` 环境，将切换结果表达为绝对的 `italic` / `upright` IR 样式。环境与普通分组共用段落流，不强制增加段落；状态能够进入嵌套列表，并在结束时恢复。`\textit` 保持显式斜体，`\textup`、局部 `\upshape` 和 `\normalfont` 恢复正体。这里没有实现完整 NFSS 字体系统或任意宏包对强调命令的重定义。

Word 后端将正体写成可编辑原生 run 的 `w:i w:val="0"`，读取器保留这个显式关闭值。LaTeX 输出在已处于斜体的上下文中使用 `\textit` 保持固定斜体，并使用 `\textup` 保持正体，避免重复 `\emph` 将固定斜体反转。

8 个[前端回归](../crates/tex2word-frontend/tests/emphasis_scope.rs)及 3 个[往返回归](../crates/tex2word/tests/emphasis_roundtrip.rs)通过。后者包括原生 OOXML run 属性、带清单与直接原生读取的 LaTeX 往返，以及程序化修改 Word 正体 run 文本后的 reconcile。程序化编辑没有冒充 WPS 人工编辑／保存。

## 实际字体与比较

使用冻结的同一原始源码、同一 `resolved-layout.json`、参考 PDF、WPS 12.1.29697 及严格验证器。参考源码 SHA-256 为 `f135855f870c31f1101001bdb75b11e94a23c2605f7ab5dffa1299d53b1977cc`。参考 PDF 是 3 页 A4，使用 CMR、CMTI、CMBX 等 Computer Modern 字体；布局版的 DOCX 默认 Calibri，实际 WPS PDF 使用 Helvetica Neue 系列。布局采集仍未将 TeX 的字体家族映射为可用的 Word 字体。

修复后 WPS PDF 的 `long`、`segment` 使用 HelveticaNeue-Italic，`additional` 使用 HelveticaNeue 正体；参考稿的 `additional` 使用 CMR10。原生字体资源与局部截图证明强调方向修正，不能证明字体外观一致。

整篇仍为 3 页，5 个原生 OMML 公式，0 图片／原始 LaTeX 公式回退。平均 ink F1 从 `0.287065045462` 变为 `0.286959111826`，未改善整篇指标；原生文本覆盖率 `0.990758891067`、精确率 `0.994938132733`，都低于 `0.995` 门槛。严格整篇验收仍失败，分页、字体、引号等字符差异和 PAGE 证明边界仍存在。

此前 STIX 候选没有通过严格验收；Times New Roman 候选把 3 页压成 2 页。Latin Modern 候选的 PDF 实际为苹方，不能把它作为该字体的有效试验。本轮显式 NewComputerModern10 实验也是苹方替换：四种 TeX Live 本地字体临时复制到用户字体目录后，CoreText 可解析家族名，但 WPS PDF 并未使用它。具体原因不确定。四份临时副本在核对 SHA-256 后已清理，没有改变转换器默认映射，也没有要求退出用户的 WPS。

## 可复查的本机证据

生成物保留在仓库本地 `output/ab-real-article-sample2e-20261208/emphasis-fix/`，不随 Git 分发：

- `layout-emphasis-final.docx`：最终源码生成的可编辑样例。
- `layout-emphasis-final-wps.pdf`、`final-wps-receipt.json`：真实 WPS 导出及输入绑定、全页范围、高清、工作副本关闭回执。
- `final-acceptance.json` 与 `final-verify/`：未调整门槛的整篇验证报告和完整参考／候选页面。
- `emphasis-comparison.png`：参考、修复前、修复后的局部对比；`font-evidence.json`：实际字体与字词资源记录。
- `newcm-font-probe.json`、`newcm-wps-receipt.json`：没有生效的候选字体与清理记录。
- `validation-summary.json`：源码、二进制、验证器、输入输出哈希及本轮检查汇总。

WPS 的第一次导出因浅色控件不匹配深色模板而停止；修复是加入实际采集并核对完整可见标签的浅色模板，保留逐像素相同要求。支持边界与测试见 [WPS 适配器文档](wps-renderer.md)。该导出流程修复与字体排版是否通过是两个独立结果。

## 检查范围

本轮 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` 通过。Python 的 5 项高清控件、43 项适配器控制和 42 项项目流水线测试通过。流水线溯源现在同时冻结浅色与深色模板及其元数据；替换任一新模板后不能继续声明原冻结工具身份。

普通 Rust workspace（排除 goldens）为 1,161 项通过、0 失败、23 项忽略。严格 golden 全套仍是 23 项通过、6 项失败，涉及 convert、functions、parse、reverse、reverse_all 五个目标。convert 为 133/496、functions 为 138/13,022、parse 为 114/671、DOCX 回读为 6/37、LaTeX 逆向为 3/45、reverse_all 为 179/496（560 个阶段差异／错误）。functions 比较数不同于历史文档的 87 行；另从修改前的 `b370d1b` 归档到临时目录复测，仍为 138 行，证明这项差异并非本轮强调修复引入。没有修改 golden 期望或比较规则。最终源码哈希、日志汇总保存在本机 `validation-summary.json`。

样例使用本轮 `target/debug/tex2word`，未重建发布二进制、重启工作台或推送远程。对比 PDF 是观察修复效果的样张，不能作为完整可用的排版交付。
