# 布局样例的字体与强调格式修复

针对 `corpus/blind-v1/projects/article-sample2e/sample2e.tex` 的实际输出，已修复强调格式丢失、嵌套强调方向错误及引用／诗行被默认样式强制设为斜体的问题。2026-12-09 的实际 WPS 样张已使用 CMU Serif，字体外观更接近参考稿，但公式缺字、标题间距与分页仍未通过整篇验收。没有更改产品默认正文字体、严格验收门槛或 golden 比较规则。

## 已修复的行为

原解析器将 `em` 环境视为未知透明容器，丢失外层斜体，并将 `\emph` 与显式 `\textit` 都映射成固定斜体。因此参考稿中的整段斜体和正体 `additional`，在旧 WPS PDF 里正好相反。

现在在解析当前形状上下文中解析 `\emph`、`\em` 与 `em` 环境，将切换结果表达为绝对的 `italic` / `upright` IR 样式。环境与普通分组共用段落流，不强制增加段落；状态能够进入嵌套列表，并在结束时恢复。`\textit` 保持显式斜体，`\textup`、局部 `\upshape` 和 `\normalfont` 恢复正体。这里没有实现完整 NFSS 字体系统或任意宏包对强调命令的重定义。

Word 后端将正体写成可编辑原生 run 的 `w:i w:val="0"`，读取器保留这个显式关闭值。LaTeX 输出在已处于斜体的上下文中使用 `\textit` 保持固定斜体，并使用 `\textup` 保持正体，避免重复 `\emph` 将固定斜体反转。

8 个[前端回归](../crates/tex2word-frontend/tests/emphasis_scope.rs)及 3 个[往返回归](../crates/tex2word/tests/emphasis_roundtrip.rs)通过。后者包括原生 OOXML run 属性、带清单与直接原生读取的 LaTeX 往返，以及程序化修改 Word 正体 run 文本后的 reconcile。程序化编辑没有冒充 WPS 人工编辑／保存。

## 2026-12-08 实际字体与比较

使用冻结的同一原始源码、同一 `resolved-layout.json`、参考 PDF、WPS 12.1.29697 及严格验证器。参考源码 SHA-256 为 `f135855f870c31f1101001bdb75b11e94a23c2605f7ab5dffa1299d53b1977cc`。参考 PDF 是 3 页 A4，使用 CMR、CMTI、CMBX 等 Computer Modern 字体；布局版的 DOCX 默认 Calibri，实际 WPS PDF 使用 Helvetica Neue 系列。布局采集仍未将 TeX 的字体家族映射为可用的 Word 字体。

修复后 WPS PDF 的 `long`、`segment` 使用 HelveticaNeue-Italic，`additional` 使用 HelveticaNeue 正体；参考稿的 `additional` 使用 CMR10。原生字体资源与局部截图证明强调方向修正，不能证明字体外观一致。

整篇仍为 3 页，5 个原生 OMML 公式，0 图片／原始 LaTeX 公式回退。平均 ink F1 从 `0.287065045462` 变为 `0.286959111826`，未改善整篇指标；原生文本覆盖率 `0.990758891067`、精确率 `0.994938132733`，都低于 `0.995` 门槛。严格整篇验收仍失败，分页、字体、引号等字符差异和 PAGE 证明边界仍存在。

此前 STIX 候选没有通过严格验收；Times New Roman 候选把 3 页压成 2 页。Latin Modern 候选的 PDF 实际为苹方，不能把它作为该字体的有效试验。本轮显式 NewComputerModern10 实验也是苹方替换：四种 TeX Live 本地字体临时复制到用户字体目录后，CoreText 可解析家族名，但 WPS PDF 并未使用它。具体原因不确定。四份临时副本在核对 SHA-256 后已清理，没有改变转换器默认映射，也没有要求退出用户的 WPS。

## 前轮可复查的本机证据

生成物保留在仓库本地 `output/ab-real-article-sample2e-20261208/emphasis-fix/`，不随 Git 分发：

- `layout-emphasis-final.docx`：最终源码生成的可编辑样例。
- `layout-emphasis-final-wps.pdf`、`final-wps-receipt.json`：真实 WPS 导出及输入绑定、全页范围、高清、工作副本关闭回执。
- `final-acceptance.json` 与 `final-verify/`：未调整门槛的整篇验证报告和完整参考／候选页面。
- `emphasis-comparison.png`：参考、修复前、修复后的局部对比；`font-evidence.json`：实际字体与字词资源记录。
- `newcm-font-probe.json`、`newcm-wps-receipt.json`：没有生效的候选字体与清理记录。
- `validation-summary.json`：源码、二进制、验证器、输入输出哈希及本轮检查汇总。

WPS 的第一次导出因浅色控件不匹配深色模板而停止；修复是加入实际采集并核对完整可见标签的浅色模板，保留逐像素相同要求。支持边界与测试见 [WPS 适配器文档](wps-renderer.md)。该导出流程修复与字体排版是否通过是两个独立结果。

## 前轮检查范围

本轮 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` 通过。Python 的 5 项高清控件、43 项适配器控制和 42 项项目流水线测试通过。流水线溯源现在同时冻结浅色与深色模板及其元数据；替换任一新模板后不能继续声明原冻结工具身份。

普通 Rust workspace（排除 goldens）为 1,161 项通过、0 失败、23 项忽略。严格 golden 全套仍是 23 项通过、6 项失败，涉及 convert、functions、parse、reverse、reverse_all 五个目标。convert 为 133/496、functions 为 138/13,022、parse 为 114/671、DOCX 回读为 6/37、LaTeX 逆向为 3/45、reverse_all 为 179/496（560 个阶段差异／错误）。functions 比较数不同于历史文档的 87 行；另从修改前的 `b370d1b` 归档到临时目录复测，仍为 138 行，证明这项差异并非本轮强调修复引入。没有修改 golden 期望或比较规则。最终源码哈希、日志汇总保存在本机 `validation-summary.json`。

样例使用本轮 `target/debug/tex2word`，未重建发布二进制、重启工作台或推送远程。对比 PDF 是观察修复效果的样张，不能作为完整可用的排版交付。

## 2026-12-09 字体加载与引用样式

本机先用同一四字形 DOCX 比较 WPS 进程的实际 PDF 字体资源。安装 CMU 字体后，旧进程仍使用苹方；通过 `--fresh-instance` 新建的实例使用 CMUSerif-Roman、Bold、Italic 和 BoldItalic。仅使用家族名 `CMU Serif` 时四种字形能正确切换，完整名和 PostScript 名在本次探针中锁定 Roman。这是本机的观察结果，不能据此推断所有 WPS 版本，也不能将此前 NewComputerModern／Latin Modern 失败的原因判定为相同。适配器的进程绑定、清理边界见 [WPS 文档](wps-renderer.md)。

四个 CMU 字体副本 `cmunrm.otf`、`cmunbx.otf`、`cmunti.otf`、`cmunbi.otf` 保留在 `~/Library/Fonts/`，来源是本机 TeX Live 2026 的 `fonts/opentype/public/cm-unicode/`。复制前后哈希见 `font-copy-manifest.json`，会话注册操作另见 `session-*.json`。本轮没有卸载它们；样张通过显式 `--main-font 'CMU Serif'` 使用字体，产品默认值未改变，也没有实现 TeX 字体家族的自动映射。

此前共享 `Quote` 样式的 `w:i` 让 `quote`、`quotation`、`verse` 的普通正文全部变成斜体。现在只在实际使用 `Caption`／`Quote` 的生成文档中去除对应默认样式的斜体；未使用的模板字节不变，`--reference-doc` 的样式归用户模板所有。显式强调、外层强调与局部正体覆盖由原生 run 保留。新增的 3 项[引用样式回归](../crates/tex2word/tests/quotation_typography.rs)覆盖这些行为，和既有强调往返及生成样式测试一起通过。

最终代码生成 `layout-cmu-scoped-final.docx`，再由 WPS 12.1.29697 的新建实例真实导出普通高清 PDF，共 3 页。回执绑定输入与输出哈希，确认输入未变、UUID 工作副本已关闭、本轮实例正常退出。原有 WPS 进程保留。验证器按默认门槛重新渲染并比较最新 PDF 的全部三页，未使用中间版本代替最终输入。

| 样张 | 平均 ink F1 | 结果 |
| --- | --- | --- |
| 前轮 Helvetica Neue | 0.286959111826 | 整篇失败 |
| CMU Serif、引用修复前 | 0.353896968389 | 整篇失败 |
| 最终 CMU Serif、引用修复后 | 0.352711056422 | 整篇失败 |

字体更换改善了本次整篇指标；引用修复没有进一步改善该指标。最终逐页 ink F1 为 0.374396、0.346534、0.337202，均低于 0.90；平均值低于 0.95。原生 XML 文本覆盖率为 0.990758891067、精确率为 0.994938132733，均低于 0.995。这仅测量 XML 字符存在，不证明可见性或阅读顺序。

逐页检查仍见标题位置与段落间距、断行和分页、LaTeX 标志、引号差异。第二、三页的公式存在实际缺字，PDF 数学字体资源为 DejaVuMathTeXGyre；正文使用 CMUSerif-Roman／Bold／Italic。5 个原生 OMML、0 图片公式、0 原始 LaTeX 回退只证明输出形式，不能证明数学内容显示正确。PAGE 验证器也明确不支持本例脚注引用的证明范围，未扣除相关字符以放宽结果。

## 2026-12-09 最终验证与证据

最终 scoped 实现的检查结果如下；严格 golden 单列，不计作功能测试通过：

| 检查 | 结果 |
| --- | --- |
| 普通 Rust workspace，排除 goldens | 1,164 通过、0 失败、23 忽略 |
| 格式、diff 空白检查、严格 Clippy | 通过 |
| WPS 控制／流水线／高清控件测试 | 57／42／5 通过 |
| 严格 golden 测试函数 | 23 通过、6 失败，涉及 5 个目标 |
| 严格 convert | 148/496 差异；前轮为 133/496 |
| 严格 functions／parse | 138/13,022；114/671 差异 |
| 严格 DOCX 读取／LaTeX 逆向 | 6/37；3/45 差异 |
| 严格 reverse_all | 191/496 例，575 个阶段差异／错误 |

与前轮 `diagnostics/typography-emphasis/goldens.log` 逐 case 对照，convert 新增 15 个失败 case，全部首先报告 `word/styles.xml` 差异，涵盖使用 Quote 的引用、题辞与框环境等。未修改 golden 期望、归一化规则、白名单或门槛。逐项差异保存在 `quotation-golden-delta.json`；不能将功能测试通过写成原仓库行为一致性通过。

本机证据目录为 `output/font-resolution-20261209/`，不随 Git 分发：

- `layout-cmu-scoped-final.docx`、`layout-cmu-scoped-final-wps.pdf`、`layout-cmu-scoped-final-wps-receipt.json`：最终输入、真实导出和回执。DOCX SHA-256 为 `f5ff5f6b526920d01e292b1558f7b39142d85742e6a60bd8023e0ba8980581e3`，PDF 为 `84d0f652fb755952c074cdcf017d98bf50c31423e47660f0cff801ee8b9820cd`。
- `scoped-final-acceptance.json`、`scoped-final-verify/`：最新三页的严格报告及渲染。
- `scoped-final-comparison.png` 及 `scoped-final-comparison-page-{1,2,3}.png`：从左到右为直接 LaTeX 参考、前轮 Helvetica Neue 二开样张、最终 CMU Serif 二开样张。中列不是原仓库转换结果。
- `scoped-final-font-evidence.json`、`family-fresh-owned-fonts.json`、`font-copy-manifest.json`：最终 PDF 字体资源、四字形探针与保留安装记录。
- `workspace-final-tests.log`、`clippy-final.log`、`strict-final-goldens.log`、`quotation-green.log`、`validation-summary.json`：检查结果、源码／二进制与输入输出哈希。

样张仍使用调试构建，没有更新发布二进制、重启工作台或推送远程。2026-12-09 检查运行中工作台启动参数，其转换器路径为 `output/local-product/repair-cycle-10/toolchain/tex2word-b370d1b-20261208`，不包含本轮修复。
