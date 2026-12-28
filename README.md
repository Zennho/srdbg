# SRDBG — 跨平台 Rust 串口调试助手

[![CI](https://github.com/Zennho/srdbg/actions/workflows/ci.yml/badge.svg)](https://github.com/Zennho/srdbg/actions/workflows/ci.yml)
[![Release](https://github.com/Zennho/srdbg/actions/workflows/release.yml/badge.svg)](https://github.com/Zennho/srdbg/actions/workflows/release.yml)

基于 `eframe` / `egui` 与 `serialport` 开发的轻量级跨平台串口调试助手，支持 **macOS / Windows / Linux**。

## 界面预览

### 深色主题
![深色主题预览](docs/preview_dark.png)

### 浅色主题
![浅色主题预览](docs/preview_light.png)

## 核心功能

- **串口管理**：自动扫描与热插拔检测可用串口，展示 USB VID/PID 及设备描述；支持常用预设与自定义波特率、数据位（5/6/7/8）、停止位（1/2）、校验位（None/Odd/Even）、流控制（None/Software/Hardware）。
- **控制信号**：实时控制 `DTR` / `RTS`，并定期采样显示 `CTS` / `DSR` 信号状态。
- **数据接收监视**：独立后台线程非阻塞读取；支持 `ASCII` / `HEX` 显示、毫秒级时间戳、收发方向着色（RX/TX/SYS）、发送回显、关键字过滤、暂停/继续显示、自动滚动、复制全部及导出 `.txt`/`.log` 文件。
- **数据发送**：支持 `ASCII` / `HEX` 发送（自动容错空格、逗号、`0x` 前缀）、追加换行符（None / LF / CR / CRLF）、定时循环发送、发送历史记录回填、`Ctrl/Cmd + Enter` 快捷键发送。
- **快捷指令**：右侧面板支持预设常用指令（如 AT 指令、HEX 帧），可新增、删除、回填编辑及一键发送。
- **跨平台体验**：自动探测并加载系统中文字体，支持深色/浅色主题切换，配置自动持久化保存。

## 构建与运行

```bash
# 运行调试版
cargo run

# 运行单元测试
cargo test

# 构建发布版
cargo build --release
```

### Linux 编译依赖提示

在 Linux 上编译 `eframe` / `serialport` / `rfd` 通常需要安装以下开发包：

```bash
sudo apt install libudev-dev pkg-config libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev
```

## 自动构建与发布

仓库已配置 GitHub Actions 工作流：
- **CI（`.github/workflows/ci.yml`）**：每次推送或提交 PR 到 `main` 时，自动在 Linux、macOS、Windows 上运行单元测试与 Release 编译。
- **Release（`.github/workflows/release.yml`）**：推送 `v*` 版本标签时，自动打包 **macOS (Apple Silicon & Intel)**、**Windows (x86_64)**、**Linux (x86_64)** 二进制压缩包与 `SHA256SUMS.txt` 并发布到 [GitHub Releases](https://github.com/Zennho/srdbg/releases)：

```bash
git tag v0.1.0
git push origin v0.1.0
```
