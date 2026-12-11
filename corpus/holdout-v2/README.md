# Holdout v2：冻结项目输入

冻结时间：2026-11-28T10:07:01.828478Z。机器清单为 `manifest.json`；三个项目共 42 个文件、2,678,458 字节。主文件、图片、书目、所选专用类/样式以及来源和许可证据均按本机 TeX Live 2026 安装文件的原字节复制，没有修改、转码或重新生成。

固定选择顺序为 acmart 的 sample-sigconf、REVTeX 的 apssamp、Tufte 的 sample-handout、moderncv。前三种在本机均可用，所以选中前三种；没有编译或转换后再挑样本。旧 blind-v1 六例已经暴露，只能作为回归集。

| 项目 | 主文件 | 文件数 | 字节数 | 随附旧 PDF 页数 |
| --- | --- | ---: | ---: | ---: |
| acmart-sigconf | sample-sigconf.tex | 11 | 1,210,144 | 6 |
| revtex-apssamp | apssamp.tex | 18 | 1,288,585 | 7 |
| tufte-handout | sample-handout.tex | 13 | 179,729 | 5 |

页数只来自安装目录中已有 PDF 的 pdfinfo 元数据，用于静态控制样本规模。没有在冻结前运行 TeX、BibTeX、转换器或 WPS，也没有把旧 PDF 复制为本轮参考真值。所有 reference_pdf 均为 null；后续统一运行器应从隔离副本生成参考 PDF。

## 冻结身份

manifest.json SHA-256：

    d43593010bc9149bfef6d4f35f79096a93feddff1a7fb0af92bed9d790454860

项目树 SHA-256：

    acmart-sigconf  925746ff8a3bd7827d4054bb93cd2cc816a89fc09f945db233c6696356792820
    revtex-apssamp  f5981a16553df31ae50937996687a08643cf70b447dbfc8d85e10814d1d7da74
    tufte-handout  663fd2ac8d82780a45e89a630c6ccf71ddce9c9e68227a9027f6430e224b1764

树哈希遵循现有 apps/latex2word/project_pipeline.py 的路径升序规则：对每项拼接 UTF-8(path)、0x00、ASCII(file SHA-256)、0x0A，再做 SHA-256。现有 validate_manifest、snapshot 和显式主文件识别均已通过只读核验；每个副本都与 manifest 所列 installed_path 逐字节相等。selection-verification.json 保留了核验结果与旧 manifest、ledger 的保护哈希。没有调用 batch。

## 必须保留的限制

- 这里的“新”只表示选择和冻结阶段没有参与本轮编译、转换或调试。选择者已经静态阅读源码与依赖；公开示例的模型或人员历史可见性未知，绝对历史未见声明为 false。
- 来源是本机安装快照。没有下载上游包比对，因此不声称本机文件已经被证明与远端原始发布字节一致；版本号、revision 和许可信息也只代表本机 tlpdb。
- 本机 REVTeX 四张 EPS 仅 193/196/194/194 字节，是 Test Figure 等占位 PostScript。照现有字节保留，不能当作已验证的上游原图。原作者给出 latex → bibtex → latex × 2；本 runner 允许的 pdflatex 路径可能另需 epstopdf/Ghostscript，尚未编译验证。
- Tufte 安装包只含 README.txt 第 87–101 行的 Apache-2.0 声明和 URL，没有独立完整 Apache-2.0 文本；已复制原声明并在 manifest 显式记缺失，没有自行补写。附带 plainnat.bst 的原 LPPL 许可头及 LPPL 文本另行保留。
- 图片和书目没有都附独立许可头；manifest 逐例区分包级许可证据，未独立验证上游资产权利链。
- 专用类和项目资产已固定；普通系统宏包、传递依赖、字体与外部命令仍依赖执行环境。静态 kpsewhich 解析不能证明完整编译成功、参考页数一致或转换保真。

首次统一运行前应先冻结转换器与运行工具，再以此 manifest 交给 batch。输入项目树不得写入 aux、log、bbl、PDF 或转换产物；首次实际转换由现有 exposure-ledger.json 追加记录，不能回写此清单。该目录创建过程没有修改旧 corpus、首轮产物或暴露账本，也没有 commit。
