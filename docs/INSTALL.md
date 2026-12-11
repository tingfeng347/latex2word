# 安装与启动

在仓库根目录运行下列命令。工作区最低 Rust 版本为 1.82，以 [Cargo.toml](../Cargo.toml) 为准。

## Rust CLI

```sh
cargo build --locked --release -p tex2word-cli
target/release/tex2word --help
```

二次开发的转换能力以本仓库构建的二进制为准。参见 [CLI 与库用法](features/cli.md)。

## 本地上传工作台

使用 uv 管理 Python 3.12 及[锁定依赖](../uv.lock)。

```sh
uv sync --locked --python 3.12
uv run --locked python apps/latex2word/project_server.py \
  --port 8765 --converter target/release/tex2word
```

打开 <http://127.0.0.1:8765>，上传保留目录结构的可信项目 ZIP。完整参考编译需要源项目所用的 TeX 引擎、宏包和字体。对照检查需要 Poppler 的 `pdftoppm`。默认目标导出需要 macOS、WPS 和运行终端所需的辅助功能权限。

- 上传参数和产物下载见[工作台指南](features/local-product.md)。
- 编译、Poppler 与额外依赖见[流水线环境准备](features/project-pipeline.md#环境准备)。
- 导出配置与故障回执见 [WPS 适配器](features/wps-renderer.md)。
