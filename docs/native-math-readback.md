# 原生公式回读与验证边界

2026-12-08 更新。继续修复 DOCX → LaTeX 路径中的公式内容丢失。2026-12-07 的回读与辅助构建改动只有程序化回归；随后 `2867a44` 的八项公式样本已进行真实 WPS 导出和专项显示检查，但原生另存未完成，严格版式与搜索文字检查仍失败。不能据此宣布完整项目或整本版式验收通过。

## 已覆盖的行为

| 结构或操作 | 回读行为 | 回归来源 |
| --- | --- | --- |
| `m:func` | 保留函数名、参数、上下限和嵌套分式；合并拆开的名字 run；内置函数输出对应命令，自定义名字输出 `operatorname` | [reader 单元测试](../crates/tex2word-math/src/omml_reader.rs)、[DOCX 回读测试](../crates/tex2word/tests/native_math_roundtrip.rs) |
| 显式 `scr=roman` | 与省略 script 的默认含义一致，不把正体符号误读成默认斜体 | 同上 |
| `nor`、`degHide` | 分别识别 `0/false`、`1/true`、省略元素和省略属性值 | 同上 |
| 一个显示段落内多个 `oMath` | 按顺序读取全部有效片段；包含新增或移入内容，排除删除或移出内容；保留源公式标签 | [DOCX reader](../crates/tex2word-frontend/src/docx_reader.rs)、DOCX 回读测试 |
| `m:d` 多个基参数 | 保留全部参数与分隔符；省略 `sepChr` 与存在但省略 `val` 的含义分开处理 | reader 单元测试 |
| `m:eqArr` | 保留全部行、文本中的对齐控制、run 边界对齐点和嵌套数学结构；分别输出 `gathered` 或 `aligned` | [原生 OMML 测试](../crates/tex2word-math/tests/native_omml.rs)、DOCX 回读测试 |
| `m:bar` | 区分默认／顶部横线和底部横线；`underline` 可再转换为原生横线对象 | 原生 OMML 测试、DOCX 回读测试 |
| `m:box` | 普通分组保留内容，operator emulator 使用 `mathop`；不误写成可见边框 | 同上 |
| `m:f` 分数类型 | 普通 `bar` 保留为 `\frac`；`noBar` 保留为无横线堆叠并回读为零厚度 `\genfrac`；`lin`、`skw` 等当前 AST 无法表达的类型明确拒绝 | [分数类型回归](../crates/tex2word-math/tests/fraction_types.rs)、DOCX 回读测试 |
| `mathsf`、`mathtt` | 保存 sans-serif／monospace 原生数学字体，递归到分式和上下标；保留显式内层字体及函数边界 | [数学字体回归](../crates/tex2word-math/tests/math_alphabets.rs) |
| 旧版 nary `lim` | 与当前 `limLow` 的回读拼写保持一致，未编辑时保留源公式；实际变量编辑继续回读 | DOCX 回读测试 |
| `prescript`／`m:sPre` | 依 mathtools 参数顺序保留左上标、左下标和基内容，LaTeX 导出补入 `mathtools` | [独立原生属性断言](../crates/tex2word-math/tests/native_math_properties.rs)、DOCX 回读测试 |
| `m:phant` | `show` 缺省为可见；保留隐藏内容及独立的宽、高、深开关，输出 `phantom`、`hphantom`、`vphantom`、`smash[t/b]` 或相应嵌套 | [尺寸与可见性回归](../crates/tex2word-math/tests/math_box_extents.rs)、DOCX 回读测试 |
| 嵌套公式的宏包 | 标题、作者、日期、机构、关键词、表格单元格／图注、算法、列表术语及块级脚注均参与依赖扫描 | [宏包依赖回归](../crates/tex2word-latex/tests/feature_dependencies.rs) |
| 不支持的内容节点 | 返回包含 namespace 和节点名称的错误；带清单、无清单、行内和显示公式都不再输出空公式或复活旧公式 | reader 单元测试、DOCX 回读测试 |

`m:box` 与 `m:borderBox` 是不同对象；`m:func` 的名字与参数也是独立内容。本实现不通过无条件展开所有未知 XML 来凑出非空结果。已知属性节点和不承载公式内容的书签／修订标记单独处理；数学修订内的有效新增内容继续递归读取。

明确选择 `--no-reconcile` 仍表示读取清单中的原始源文档；它不是读取用户编辑后 DOCX 的路径。默认回读会应用上述错误保护，相关代码见 [roundtrip](../crates/tex2word/src/roundtrip.rs)。

## 仍有边界

这些回归覆盖内容、数学结构与部分样式，不证明任意 OfficeMath 属性均已完整支持。数组的精确行距／垂直定位、分组框的全部布局属性、多个显示片段之间的人工换行与段落对齐，以及数学字体的应用兼容性仍需继续验证。新增读取能力不能抵消既有严格 golden 差异和完整项目版式失败。

透明 phantom 的 `transp=true` 和可见零宽对象仍不能完整表示，回读明确失败，避免静默改变间距或复活清单中的旧公式。非法 `smash` 选项同样拒绝。

分数类型也按同一边界处理：OMML 规范中 `m:fPr/m:type` 省略或缺省值是普通横线分数，`noBar` 是无横线堆叠；当前 AST 没有可靠的线性或斜分数模型，所以 `lin`、`skw` 和未知值会报错，不把它们静默变成 `\frac`。

上述 DOCX 编辑测试通过修改实际转换包中的原生 XML 模拟编辑，不冒充 Word 或 WPS 保存。已有真实 WPS 保存语料继续参与回归，来源见 [fixture 清单](../crates/tex2word/tests/fixtures/roundtrip/README.md)。

## `2867a44` 的实际验证

固定发布版完成 23 个 CLI 用例：18 个原生公式编辑回读用例和 1 个嵌套内容用例实际通过 `pdflatex`；4 个不支持属性负例明确失败，已有输出文件保持不变。有／无转换清单两条路径均覆盖。

WPS 12.1.29697 将独立八公式样本导出为普通、高清、全范围 PDF。专项检查确认 14 在 6 上方、可见内容未隐藏、隐藏内容未绘制、三种 `smash` 分式未裁切；这些结论不证明各尺寸开关在任意排版下完全等价。严格整页比较仍失败，mean ink F1 为 0.027173184936；PDF 搜索层的数学字母 C 被提取成 1 个 U+FFFD。原生另存面板的文件夹导航无法可靠确认，探测已取消并关闭 UUID 副本，因此没有保存、重开或保存后回读通过的结论。

本机证据位于 `diagnostics/math-native-properties-2026-12-07/` 的 `release-smoke-summary.json`、`wps-real-001/summary.json`、`formula-checks.json`、`pdf-search.json`、`save-receipt.json` 和 `gui-released.json`；大型运行产物不入库。验证数量、固定二进制身份及严格 golden 差异见[开发状态](development-status.md)。

## 规范来源

Microsoft Open XML SDK 文档中引用的 ISO/IEC 29500 定义，核对日期为 2026-12-07；后续公式属性专项沿用该日期的核对记录：

- [Function Apply Object](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.mathfunction?view=openxml-3.0.1)：`func` 包含 `fName` 和 `e`，名字可带 limit。
- [Script](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.script?view=openxml-3.0.1)：缺省 script 为 roman。
- [Normal Text](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.normaltext?view=openxml-3.0.1)、[Hide Degree](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.hidedegree?view=openxml-3.0.1)：`CT_OnOff` 的元素与属性默认值。
- [Delimiter](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.delimiter?view=openxml-3.0.1)、[Separator Character](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.separatorchar?view=openxml-3.0.1)：多基参数与分隔符的不同默认值。
- [Equation Array](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.equationarray?view=openxml-3.0.1)、[Alignment](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.alignment?view=openxml-3.0.1)：行与对齐控制的表示。
- [Bar Properties](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.barproperties?view=openxml-3.0.1)、[Box](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.box?view=openxml-3.0.1)：横线默认位于顶部，普通 box 用于分组。
- [Show Phantom](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.showphantom?view=openxml-3.0.1)、[Phantom Properties](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.phantomproperties?view=openxml-3.0.1)：可见性与尺寸开关分别处理，省略 `show` 时可见。
- [Zero Ascent](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.zeroascent?view=openxml-3.0.1)、[Zero Descent](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.zerodescent?view=openxml-3.0.1)、[Zero Width](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.zerowidth?view=openxml-3.0.1)、[Transparent](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.math.transparent?view=openxml-3.0.1)：独立尺寸及透明间距语义。

左标顺序另核对了本机 TeX Live 2026 的 `texmf-dist/tex/latex/mathtools/mathtools.sty` 中 `\prescript` 定义：第一个参数为上标、第二个为下标。独立 XML 结构断言能发现 parser 与 reader 同时反转、普通往返测试却通过的错误。

本轮执行日志位于本机 `diagnostics/native-math-readback-2026-12-07/`。最终检查结果汇入[开发状态](development-status.md)，历史结果保持原来的代码与产物身份。
