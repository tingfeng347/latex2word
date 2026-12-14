# 本地 LaTeX 项目上传工作台

工作台把 ZIP 上传、串行作业、转换、真实 WPS 导出、差异检查及下载放在同一个本地页面中。默认运行 native 模式；实际质量以该次流水线结果为准，生成 DOCX 不等于验收通过。

## 启动

在仓库根目录同步 Python 依赖、构建并启动工作台。

~~~bash
uv sync --locked --python 3.12
cargo build --locked -p tex2word-cli
uv run --locked python apps/latex2word/project_server.py --port 8765
~~~

然后打开 <http://127.0.0.1:8765>。可用参数：

~~~bash
uv run --locked python apps/latex2word/project_server.py \
  --port 8765 \
  --jobs-dir output/local-product/jobs \
  --converter target/debug/tex2word \
  --pdftoppm /absolute/path/to/pdftoppm \
  --timeout 180 \
  --job-timeout 1800 \
  --max-upload-mib 128
~~~

--timeout 传给各流水线进程；--job-timeout 为整个作业的时限。服务只接受 127.0.0.1 或 ::1，不支持公开监听。默认作业目录持久保存上传文件、状态、日志和运行产物，不会自动删除历史文件。启动要求的 TeX、Python 包、Poppler、WPS 和辅助功能权限见[流水线环境准备](project-pipeline.md#环境准备)。

## 使用

1. 选择或拖入完整项目 ZIP，保留项目内的目录关系。
2. 确认项目来自可信来源；程序会编译 TeX 并操作本机 WPS。
3. 通常可自动识别主文件和引擎。若 ZIP 中有多个主文件，在“主文件与编译选项”中填写相对路径，例如 paper/main.tex。
4. 点击“开始转换并检查”。队列按顺序运行，避免多份文档同时争用 WPS。
5. 检查结果，下载 DOCX、参考 PDF、WPS 导出 PDF、差异报告和诊断日志。产物在作业结束后开放下载，避免下载仍在写入的文件。

## 原生 DOCX 排版矫正

通过 Agent 转换时，使用 [latex2word skill](../../.agents/skills/latex2word/SKILL.md) 生成高保真版和原生版。用户要求矫正原生版时，把同版本参考 PDF、原生 DOCX 和 WPS 导出交给当前 Agent，按 [原生 DOCX 排版迭代 SOP](../../sop/README.md) 调整并复验。此流程使用当前 Agent 和本地工具，无需配置模型或密钥。

## 查看结果

WPS 导出的部分数学字符可能无法搜索。若能从 PDF 内嵌字体唯一确认这些字符，工作台另提供「可搜索 PDF」。副本只修复字符映射。差异检查和导出回执使用原始 WPS PDF。

六阶段进度优先读取流水线原子写入的 run/result/progress.json；旧流水线没有该文件时，只把日志推断显示为当前执行阶段，不把它当作正式通过。完成后以 result.json 为准。

页面明确区分流程状态与质量结论：

| 状态 | 含义 |
| --- | --- |
| 检查已完成 / 检查未通过 | 流程产出了正式结果，机器质量门槛未通过；保留可用产物和失败报告 |
| 机器检查通过，等待人类审阅 | machine_passed=true，但没有完成绑定本次产物的人类审阅，最终通过仍未知 |
| 本次验收通过 | 既有流水线正式结果 acceptance.passed=true；当前上传入口不会自行填写人类审阅 |
| 运行失败 / 已中断 | 进程没有完整结束或服务停止；原记录保留，重新上传创建新作业 |

实际人类修复率和耗时不由页面估计。可下载审阅模板，按[人类审阅导入流程](project-pipeline.md#导入人工审阅不重跑)记录真实结论；工作台会在轮询时读回更新后的正式结果。

## 持久化与本机约束

每份作业有独立随机 ID，保存在 jobs-dir/ID/：

~~~text
job.json        上传元数据与队列状态
upload.zip      原始上传文件
pipeline.log    流水线进程标准输出与错误
run/            project_pipeline.py 的原始输出
~~~

关闭服务时会停止当前子进程组并记录中断。重新启动时，遗留的 running 作业标为 interrupted，不会悄悄重新操作 WPS；尚未开始的 queued 作业继续排队。macOS/Linux 对同一作业目录加独占锁，防止重复启动工作台。

上传请求需要当前页面会话 token、同源请求和明确的可信来源确认。服务校验 Host、请求长度和选项；产物下载使用固定名称白名单，拒绝越界和符号链接。ZIP 的完整路径、类型、展开容量及主文件检查仍由真实流水线执行。上传默认上限 128 MiB，流水线的展开限制为 10,000 个条目和 512 MiB。

**这不是不可信 TeX 沙箱，也不是已部署的公网转换平台。** 不能通过反向代理暴露给陌生上传者；shell escape 关闭、ZIP 检查和本地请求校验不足以构成恶意 TeX 的强隔离。也不表示任意 LaTeX 项目已能可靠转换。产品目标及尚缺能力见[目标文档](../maintenance/product-goal.md)。

## 测试边界

~~~bash
uv run --locked python -m unittest discover -s apps/latex2word -p 'test_project_server.py' -v
~~~

HTTP 集成测试通过注入的子进程固定输出验证真实上传、队列、持久化、阶段状态、失败分支和精确下载；它不假装完成 TeX 转换或 WPS 验收。实际转换与 CUA 检查必须另用真实项目和目标应用执行。
