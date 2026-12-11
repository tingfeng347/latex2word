# 索引和术语表的参考构建

完整项目的参考 PDF 必须包含实际要求的辅助构建产物。仅 TeX 引擎退出成功，不能证明索引或术语表已生成。相关实现位于 [project_pipeline.py](../scripts/project_pipeline.py) 的 `reference_index_jobs`、`compile_reference` 和 `reference_aux_state`，回归位于 [test_reference_indexes.py](../scripts/test_reference_indexes.py)。

## 当前支持

- 新构建目录中生成的非空 `.idx` 使用默认 MakeIndex 规则生成相应 `.ind`。
- 主文件 `.aux` 中声明的 glossaries 文件，由 `makeglossaries` 统一处理，包括普通术语、缩略语及自定义扩展名的符号表。要求样式文件由本次构建生成在参考构建目录内。
- 每遍 TeX 后检查输入哈希。辅助输入变化时重建，再运行 TeX；索引、术语表、目录及引用状态稳定后才认为参考构建收敛。上限为 8 遍，不足时明确失败。
- 工具缺失、非零退出、必需产物缺失，以及 MakeIndex 日志中存在拒收条目都会使参考阶段失败；不把部分索引包装为成功。

所有辅助产物保存在 `reference-build/`，不修改暂存项目或用户源码。`auxiliary-build.json` 及 reference 阶段结果中的 `auxiliary_outputs` 记录工具种类、输入文件、输出和转录日志的路径及 SHA-256；执行命令和进程日志也保留。

布局观察器复制这批辅助文件，包括自定义术语表扩展名，避免观察副本因漏读索引而与参考 PDF 不同。非干扰检查仍按页面、内容流、文字及资源执行，不放宽标准。辅助构建通过不代表布局采集或转换验收通过。

## 验证及边界

实际 TeX 回归检查索引排序后的条目、三类术语表内容进入 PDF、源项目哈希不变、观察副本不改变 PDF，以及工具缺失与拒收条目会明确失败。运行：

~~~sh
PYTHONPATH=scripts .venv-project-pipeline/bin/python -m unittest -v test_reference_indexes
~~~

依赖真实 `pdflatex`、`makeindex`、`makeglossaries` 和测试所用宏包；未安装的工具对应测试会跳过，不能计为通过。

当前不自动解释 `.latexmkrc`、任意 shell 命令、独立构建脚本、Bib2Gls 资源流程或自定义 MakeIndex 命令选项。普通 `.idx` 按默认规则处理；需要自定义排序、编码和样式的项目仍须另行实现构建契约，不能据此承诺通用支持。自定义 glossary 扩展名仅接受字母、数字、下划线和连字符。

索引引入的单双栏切换仍可能使现有代表性布局采集返回 `unavailable`；本轮默认 article 索引回归的 PDF 非干扰检查通过，但布局几何采集仍明确报告该边界。DOCX 中索引字段、术语表样式及位置列表的目标应用效果是独立验收项，不能用参考 PDF 构建成功替代。
