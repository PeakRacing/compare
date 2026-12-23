# Compare

**简体中文** | [English](README.md)

[官网](https://peakracing.github.io/compare/) · [下载中心](https://peakracing.github.io/compare/#downloads) · [更新日志](https://github.com/PeakRacing/compare/releases)

[![CI](https://github.com/PeakRacing/compare/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/PeakRacing/compare/actions/workflows/ci.yml)
[![Bundle native desktop](https://github.com/PeakRacing/compare/actions/workflows/bundle.yml/badge.svg?branch=main)](https://github.com/PeakRacing/compare/actions/workflows/bundle.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.100.1-orange.svg?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Status](https://img.shields.io/badge/status-active-brightgreen.svg)](#项目状态)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey.svg)](#下载)

Compare 是一款使用 Rust 和 GPUI 构建的原生桌面文件比较与合并工具。桌面工作区与命令行工具共用同一套比较、编码、目录、归档和文件服务。

## 功能

- **文本比较与三方合并**：并排编辑文本，按「本地 / 结果 / 远端」处理三方合并。每栏可自动识别编码，也可手动选择 UTF-8、UTF-16、UTF-32、GB2312、EUC-CN、GBK、GB18030、Big5、Shift JIS、Windows-1252 等编码。默认忽略 LF、CRLF、CR 换行风格差异，也可切换为严格比较。
- **安全保存与差异操作**：保存时保留原编码、BOM 和换行风格。写盘前核对原始字节和目标文件，若文件已被外部修改或由其他标签保存，会保留草稿并提供恢复选项。差异段旁的箭头可在两侧之间复制改动，并支持撤销。
- **二进制、目录与归档**：以十六进制和 ASCII 视图比较二进制文件，支持按字节偏移导航。目录比较显示新增、修改、缺失、冲突和不可读状态，支持分页树和扁平列表。内置 ZIP/TAR 解包并限制条目数量和占用空间，外部 7-Zip 解包前先检查内容安全。
- **图片与版本库**：支持图片并排预览、缩放和像素差异。通过本机 Git、Mercurial、Subversion、Bazaar、Darcs 或 CVS 查看工作副本变更。
- **原生桌面体验**：首页支持拖放、文件选择、最近记录和三项输入自动识别。多标签保留草稿、滚动位置和撤销历史，提供中英文界面、系统 / 浅色 / 深色主题、查找替换和差异导航。

## 项目状态

项目处于活跃开发阶段。Windows x64 已完成 Release 构建、桌面自动化验收和性能测量。GitHub Actions 覆盖三平台的 Rust 测试与打包流程，各平台实际运行情况以 [Actions](https://github.com/PeakRacing/compare/actions) 当前结果为准。

- 性能预算与实测数据见 [性能报告](docs/perf.md)。
- 桌面端验收范围见 [验收记录](docs/native-parity.md)。

## 下载

在[官网下载中心](https://peakracing.github.io/compare/#downloads)选择安装版或便携版。通过验证的文件和 SHA-256 校验清单发布在 [GitHub Releases](https://github.com/PeakRacing/compare/releases)，无需登录即可下载。Windows x64 优先发布，其他平台通过验证后陆续开放。

| 平台 | 便携版 | 安装版 |
| --- | --- | --- |
| Windows x64 | `Compare.exe` | NSIS 安装程序（`.exe`） |
| Ubuntu 24.04 x64 | 包含可执行文件的 `.tar.gz`，需要兼容的系统库 | Debian 软件包（`.deb`） |
| macOS ARM64 | 包含 `Compare.app` 的 `.zip` | 安装包（`.pkg`） |

macOS 应用使用 ad-hoc 签名，安装包未公证。各平台构建与系统依赖见 [桌面端说明](apps/desktop/README.md)。

## 构建与运行

仓库通过 `rust-toolchain.toml` 固定 Rust 1.100.1。Windows 需要 MSVC C++ 构建工具和包含 `fxc.exe`、`rc.exe` 的 Windows SDK。在仓库根目录执行：

```powershell
$env:RUST_MIN_STACK = '33554432'
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml
.\apps\desktop\target\release\Compare.exe
```

运行核心测试和桌面测试：

```powershell
cargo test --locked --workspace
cargo test --locked --release --manifest-path apps/desktop/Cargo.toml
```

只构建命令行工具：

```powershell
cargo build --locked --release -p ccmp-headless
```

## 命令行

```text
ccmp diff <left> <right> [--algorithm histogram|myers] [--json]
          [--left-encoding LABEL] [--right-encoding LABEL] [--compare-eol] [--binary]
ccmp merge <base> <local> <remote> [-o OUTPUT] [--style merge|diff3|zdiff3]
           [--base-encoding LABEL] [--local-encoding LABEL] [--remote-encoding LABEL]
           [--favor local|remote] [--json]
```

`ccmp diff` 成功执行时返回退出码 0，即使文件存在差异。`ccmp merge` 仍有未解决冲突时返回退出码 1。运行时错误写入标准错误并返回退出码 1。使用 `--binary` 可按原始字节比较。

桌面程序同样接受相对路径、分组比较、栏名和自动合并参数。运行 `Compare.exe --help` 可查看启动选项，`Compare.exe --version` 可输出版本，二者在初始化窗口前直接退出。在 Windows PowerShell 中可用 `.\Compare.exe --help | Out-Host` 查看输出。

例如：

```powershell
.\Compare.exe left.txt right.txt
.\Compare.exe --auto-merge --output=merged.txt -- local.txt base.txt remote.txt
```

## 文档

- [桌面端构建、快捷键与工作区说明](apps/desktop/README.md)
- [功能覆盖](docs/parity.md)
- [架构说明](docs/architecture.md)
- [验收记录](docs/native-parity.md)
- [性能预算与实测数据](docs/perf.md)

## 许可证

本项目采用 [Apache License 2.0](LICENSE) 授权。

[简体中文](README.md) | [English](README.md)
