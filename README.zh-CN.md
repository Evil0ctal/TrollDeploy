# TrollDeploy

[English](README.md) | [简体中文](README.zh-CN.md)

TrollDeploy 是一款完全使用 Rust 重写的高性能 TrollStore 安装器，通过 USB 为 iOS / iPadOS 设备安装 TrollStore helper，既能单台操作，也能整批部署。

## 功能

- **批量安装：** 一次为多台 USB 设备部署 helper，支持并发上限、失败重试，并会预先探测，自动跳过已安装的设备。
- **监听模式：** 常驻运行，设备一插入就自动安装，并可按设备设置信任策略。
- **环境诊断（doctor）：** 开始之前检查 usbmuxd、配对状态、磁盘空间、helper 下载可达性及缓存完整性。
- **卸载指引：** 检查设备并给出移除 helper 的分步指引。
- **单一可执行文件：** 不依赖 Python、OpenSSL 或 libimobiledevice，并提供便于脚本处理的 NDJSON 事件流。

## 支持的设备

TrollDeploy 支持的 iOS / iPadOS 版本与 opa334/TrollStore helper 一致，最新兼容列表请见 <https://github.com/opa334/TrollStore/blob/main/README.md>。截至目前，支持范围为 iOS 15.2 至 17.0（build 21A331）。

设备必须通过 USB 连接，并已完成配对（点击“信任此电脑”）。主机要求：Windows 需要 Apple Mobile Device Service（随 iTunes 或 Apple Devices 应用安装）；Linux 需要 `usbmuxd` 守护进程；macOS 无需额外组件。

## 安装

目前尚未发布正式版本，请从源码构建（Rust 1.88，由 `rust-toolchain.toml` 固定）：

```sh
cargo build --release -p trolldeploy-cli
```

生成的可执行文件位于 `target/release/trolldeploy`。

发布流程由 [release-please](https://github.com/googleapis/release-please) 自动化：

1. 向 `Release` 分支提交 PR，使用约定式提交（`feat:`、`fix:`、`BREAKING CHANGE`）。
2. 合并后，release-please 会打开一个 `chore(release)` PR，自动提升版本号并更新 `CHANGELOG.md`。
3. 审阅并合并该发布 PR。
4. release-please 创建 git 标签以及带有自动生成说明的 GitHub Release。
5. `release.yml` 构建 4x2 矩阵（4 个目标平台的 CLI + GUI），并将产物附加到该 Release。

配置（**必需**）：创建仓库密钥 `RELEASE_PLEASE_TOKEN`（PAT，需 `Contents: RW` + `Pull requests: RW`）。缺少它时，release-please 无法创建发布 PR，且 `release.yml` 不会在 release-please 创建的标签上触发（GITHUB_TOKEN 产生的事件不会触发工作流）。

发布到 crates.io（配置）：`release.yml` 中的 `crates` 任务会在每个非预发布的 `v*` 标签上依次发布 `trolldeploy-core`、`trolldeploy-cli`、`trolldeploy-gui`。
1. 创建 crates.io 账号（使用 GitHub 登录）并验证邮箱。
2. 在 https://crates.io/me 生成 API token，勾选 `publish-new` 与 `publish-update` 权限。
3. 将其添加为仓库密钥 `CRATES_IO_TOKEN`（`gh secret set CRATES_IO_TOKEN`）。

注意：构建使用 `cargo build --locked`。release-please 通过 `extra-files` 同步 `Cargo.lock` 中三个工作区 crate 的版本号；请确认每个发布 PR 的差异中包含 `Cargo.lock`（备用方案：`cargo update -w`）。
发布产物使用简短的 `<os>-<arch>` 后缀命名，而非 Rust 目标三元组，例如 `trolldeploy-0.1.0-linux-x86_64.tar.gz`、`trolldeploy-gui-0.1.0-macos-aarch64.tar.gz`、`trolldeploy-0.1.0-windows-x86_64.zip`（均附带 `.sha256` 校验文件）。下载链接格式：`https://github.com/Evil0ctal/TrollDeploy/releases/download/v<version>/trolldeploy-<version>-<os>-<arch>.<tar.gz|zip>`。依赖目标三元组的工具（如 cargo-binstall）需要覆盖 `pkg-url`。Release 说明为中英双语：分类标题附带中文，并在开头加入下载与解压提示。


## 使用方法

所有子命令都支持全局参数 `--json`（见 [JSON 事件流](#json-事件流)）。

### `list`

```sh
trolldeploy list
```

列出每台 USB 设备的 iOS 版本、是否受支持以及 UDID。

### `install`

```sh
trolldeploy install --all --concurrency 4
```

目标来源三选一：`--udid <UDID>`（可重复）、`--all` 或 `--config <devices.toml>`。常用选项：`--app <名称>`、`--concurrency`（1-8）、`--retry-failed`、`--reinstall`、`--no-reboot`。

- 未指定 `--app` 时，会按备选链（Tips、GarageBand、iMovie、Keynote 等）选用设备上第一个可卸载的应用。设置、电话、Safari 等核心系统应用即使被显式指定也不会被使用。
- 已安装 helper 的设备会被跳过，除非加上 `--reinstall`。
- 退出码：`0` 成功，`1` 部分失败，`2` 配置错误，`3` 所有设备均不受支持。

加上 `--json` 后，每一步输出一行事件：

```sh
trolldeploy --json install --udid 0123456789abcdef0123456789abcdef01234567
```

### `watch`

```sh
trolldeploy watch --allowlist-file trusted-udids.txt --max-concurrent 4
```

持续运行直到按下 Ctrl-C。信任按设备判定：`--allowlist`、`--allowlist-file`（每行一个 UDID）、`--trust-all`，或交互式确认。使用 `--json` 时无法交互，必须指定前三者之一。

### `doctor`

```sh
trolldeploy doctor
```

输出通过 / 失败 / 跳过的检查表，并附带修复提示。

### `uninstall`

```sh
trolldeploy uninstall --udid 0123456789abcdef0123456789abcdef01234567
```

检查目标设备，并给出移除 helper 的指引。

### `completions`

```sh
trolldeploy completions --shell zsh > ~/.zfunc/_trolldeploy
```

支持 `bash`、`zsh`、`fish`、`elvish` 和 `powershell`。

## 配置

`install --config` 读取 TOML 设备清单。未知字段会被拒绝，UDID 必须是互不重复的 40 位十六进制字符串。命令行参数会覆盖 `[defaults]`。

```toml
[defaults]
app = "Tips"        # 可选；省略则使用备选链
concurrency = 4     # 1..=8
retry_failed = 2
reboot = true

[[devices]]
udid = "0123456789abcdef0123456789abcdef01234567"

[[devices]]
udid = "89abcdef0123456789abcdef0123456789abcdef"
app = "Stocks"      # 针对单台设备的覆盖
reboot = false
```

## 图形界面

TrollDeploy 同时提供桌面图形界面（`trolldeploy-gui`）：左侧展示已连接的 USB 设备，右侧查看详情并对所选设备运行 **Install / 安装**、**Reinstall / 强制重装** 或 **Uninstall / 卸载**，带实时事件日志和状态行。设备列表每 2 秒自动刷新；首选项（安装载体应用、并发、默认强制重装、完成后重启）保存在设置弹窗中，并持久化到 `<config-dir>/trolldeploy/gui.toml`。

```sh
cargo run -p trolldeploy-gui
```

macOS 下通过 Finder 双击启动需要 `.app` 包（直接双击 Mach-O 会打开终端）。Linux 构建时需要 GTK/X11/xkbcommon 等开发包，具体清单见 `.github/workflows/release.yml`。

## JSON 事件流

使用 `--json` 时，日志和每台设备的事件以 NDJSON 输出：每行一个 JSON 对象，且首字段始终为 `"schema_version":1`。UDID 会缩短为 7 位，最后的 `summary` 事件给出整批统计。

```json
{"schema_version":1,"ts":"2026-01-01T12:00:00.000Z","udid":"0123456","event":"installed","elapsed_ms":41230}
```

## 开发

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

`cargo run -p trolldeploy-core --example dump_system_apps` 会列出已连接设备上的系统应用，调整备选链时很有用。欢迎提交 Issue 和 Pull Request。

## 致谢

- [opa334/TrollStore](https://github.com/opa334/TrollStore)：TrollDeploy 所部署的 persistence helper 来自该安装器。
- [JJTech0130/TrollRestore](https://github.com/JJTech0130/TrollRestore)：本项目移植为 Rust 的原始 Python sparse-restore 流程。
- 感谢 Nathan、Mike 和 Dhinak G 在 TrollRestore 中引用的 sparse-restore 研究成果，详见 [NOTICE](NOTICE)。

## 许可证

MIT，见 [LICENSE](LICENSE)。版权所有 (c) 2026 Evil0ctal。
