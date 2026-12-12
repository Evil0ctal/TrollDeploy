# TrollDeploy

[English](README.md) | [简体中文](README.zh-CN.md)

TrollRestore 的 Rust 原生后继项目，持续维护，支持批量安装。

> **状态：** 开发中。尚未打任何版本标签。发布版本将仅包含 CLI，桌面 GUI 不随发布提供。

## TrollDeploy 是什么

TrollDeploy 通过 USB 在受支持的 iOS/iPadOS 设备上安装 TrollStore helper。它复用上游 TrollRestore 项目的 sparse-restore 原语：通过备份恢复，用 helper 替换某个可移除系统 App 的容器。与 Python 原版不同，它可以在一次运行中从同一台工作站面向多台设备安装。

- 使用 Rust 编写。每个目标平台只有一个可执行文件，无需 Python 运行时、OpenSSL 或 libimobiledevice。
- 核心逻辑位于 `trolldeploy-core`，由 CLI（`trolldeploy`）和计划中的 GUI（`trolldeploy-gui`，目前仅为占位）共用。
- 面向工作坊、维修店和设备实验室。设备必须已完成配对（“信任此电脑”）。
- 仅处理 USB 连接的设备。通过 Wi-Fi 连接的设备会被跳过。

## 支持的设备

| 平台 | 支持的版本 |
|------|-----------|
| iOS / iPadOS 15.2 - 16.7 | 15.2 至 16.7 build 20H18 (RC) |
| iOS / iPadOS 17.0 | Build 21A326 / 21A327 / 21A329 / 21A331 |

其他版本（包括 iOS 14、15.0-15.1.1 以及 17.0.1 及更高版本）不受支持，会被报告为“不支持”。

主机要求：Windows 需要 Apple Mobile Device Service（随 iTunes 或 Apple Devices 应用提供）；Linux 需要 `usbmuxd` 守护进程；macOS 11 及以上无需额外组件。

## 安装

目前尚未打任何版本标签，因此没有预编译二进制文件。请从源码构建（Rust 1.85，由 `rust-toolchain.toml` 固定）：

```sh
cargo build --release -p trolldeploy-cli
```

可执行文件位于 `target/release/trolldeploy`。

发布流程已经就绪（`.github/workflows/release.yml`），将在第一个 `v*` 标签推送时运行。v0.1.0 发布后，适用于 `x86_64-pc-windows-msvc`、`x86_64-apple-darwin`、`aarch64-apple-darwin` 和 `x86_64-unknown-linux-gnu` 的预编译二进制文件及 SHA-256 校验值将附加到 GitHub Release。这些构建未经签名，首次运行时 macOS Gatekeeper 和 Windows SmartScreen 可能会给出警告。

## 使用方法

所有子命令都接受全局参数 `--json`，将日志和每台设备的事件以 NDJSON 输出（每行一个 JSON 对象，含 `schema_version` 字段）。

### `list`

```sh
trolldeploy list
```

列出 usbmuxd 已知的设备，显示 iOS 版本、支持判定和 UDID。

### `install`

```sh
trolldeploy install --all --concurrency 4
```

在一台或多台设备上安装。设备来源三选一：`--udid <UDID>`（可重复）、`--all`（所有 USB 设备）或 `--config <devices.toml>`。其他选项：`--app`、`--concurrency`（1-8，默认 4）、`--retry-failed`（默认 2）、`--reinstall`、`--no-reboot`、`--helper <路径>`（配合 `--helper-unverified` 可跳过 SHA-256 校验）。

默认使用的 helper 为固定版本的 TrollStore 2.1.1 `PersistenceHelper_Embedded`，并与编译时内置的 SHA-256 比对验证。

**预检探测与 `--reinstall`。** 恢复之前，工具会检查目标容器是否已经装有 helper。若已有，则跳过该设备并计为“跳过”，而非失败。若探测无法判断，则继续安装。`--reinstall` 会绕过探测并强制安装。

**目标 App。** 未指定 `--app` 时，工具按回退链选用设备上第一个可移除的 App：Tips、GarageBand、iMovie、Keynote、Numbers、Pages、Books、Podcasts、News、Stocks。指定 `--app <名称>` 时，只使用该 App，不再回退。

**敏感 App 黑名单。** 核心系统 App 永远不能作为安装载体，即使可移除、即使用 `--app` 显式指定也不行：Settings、Phone、Messages、Camera、Photos、Safari、Mail、AppStore、FindMy、Shortcuts、Files、Health、Wallet、Clock、Calendar、Weather、Maps、Music。指定其中任何一个属于配置错误（退出码 2），不会安装任何内容。

**退出码：** `0` 成功（含因已安装而跳过），`1` 部分失败，`2` 配置错误，`3` 所有设备均不受支持。

### `watch`

```sh
trolldeploy watch --allowlist-file trusted-udids.txt --max-concurrent 4
```

持续运行直到按下 Ctrl-C，每当有设备接入就进行安装。信任按设备判定：`--allowlist`（逗号分隔的 UDID）、`--allowlist-file`（每行一个 UDID，允许 `#` 注释）、`--trust-all`，否则弹出交互式提示。使用 `--json` 时无法交互，因此必须提供这三个信任选项之一。同样支持 `--app`、`--reinstall`、`--no-reboot`。

### `doctor`

```sh
trolldeploy doctor
```

检查运行环境和已连接设备（usbmuxd、配对状态、可用磁盘空间、helper 发布地址可达性、helper 缓存完整性），并输出带提示的通过/失败/跳过表格。使用 `--json` 可得到机器可读的输出。

### `completions`

```sh
trolldeploy completions --shell zsh > /usr/local/share/zsh/site-functions/_trolldeploy
```

Shell 补全：向标准输出打印补全脚本，支持 `bash`、`zsh`、`fish`、`elvish`、`powershell`。

## 配置

`install --config` 读取 TOML 格式的设备清单文件。未知字段会被拒绝，UDID 必须是 40 位十六进制且不重复，至少需要一台设备。命令行参数优先于 `[defaults]`。

```toml
[defaults]
app = "Tips"        # 可选；省略则使用回退链
concurrency = 4     # 1..=8
retry_failed = 2
reboot = true

[[devices]]
udid = "0123456789abcdef0123456789abcdef01234567"

[[devices]]
udid = "89abcdef0123456789abcdef0123456789abcdef"
app = "Stocks"      # 单设备覆盖
reboot = false
```

## 状态与贡献

阶段 0-2 已实现：单设备与批量安装、`watch`、`doctor`、预检探测、回退链、黑名单、设备清单配置和 NDJSON 输出。尚未完成：GUI 和首个正式版本标签（发布流程本身已就绪）。通过 Wi-Fi 连接的设备目前会被跳过，这是有意为之。

欢迎提交 Issue 和 Pull Request。提交前请运行：

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 致谢与许可

上游致谢见 [NOTICE](NOTICE)：JJTech（sparserestore 原语）、Nathan (verygenericname)（将其做成 TrollStore 安装器）、Mike (TheMasterOfMike) 和 Dhinak G（修复与打磨）。

MIT 许可，见 [LICENSE](LICENSE)。Copyright (c) 2026 Evil0ctal。
