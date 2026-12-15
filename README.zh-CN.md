# TrollDeploy

[English](README.md) | [简体中文](README.zh-CN.md)

TrollDeploy 是一款完全使用 Rust 重写的高性能 TrollStore 安装器，通过 USB 为 iOS / iPadOS 设备安装 TrollStore helper，既能单台操作，也能整批部署。

## 功能

- **批量安装：** 一次为多台 USB 设备部署 helper，支持并发上限、失败重试，并会预先探测，自动跳过已安装的设备。
- **监听模式：** 常驻运行，设备一插入就自动安装，并可按设备设置信任策略。
- **环境诊断（doctor）：** 开始之前检查 usbmuxd、配对状态、磁盘空间、helper 下载可达性及缓存完整性。
- **卸载指引：** 检查设备并给出移除 helper 的分步指引。
- **带 Doctor 与设置的图形界面：** 桌面窗口（`trolldeploy-gui`）提供设备列表、安装/重装/卸载、一键 Doctor 面板和设置弹窗。
- **进度与日志：** 批量安装在 TTY 下显示 indicatif 进度条；全局 `-v`/`-q`/`--log-file` 参数控制日志输出。
- **单一可执行文件：** 不依赖 Python、OpenSSL 或 libimobiledevice，并提供便于脚本处理的 NDJSON 事件流。

## 支持的设备

TrollDeploy 支持的 iOS / iPadOS 版本与 opa334/TrollStore helper 一致，最新兼容列表请见 <https://github.com/opa334/TrollStore/blob/main/README.md>。截至目前，支持范围为 iOS 15.2 至 17.0（build 21A331）。

设备必须通过 USB 连接，并已完成配对（点击“信任此电脑”）。主机要求：Windows 需要 Apple Mobile Device Service（随 iTunes 或 Apple Devices 应用安装）；Linux 需要 `usbmuxd` 守护进程；macOS 无需额外组件。

## 安装

任选其一：

- **crates.io**（发布后）：`cargo install trolldeploy-cli` 会安装 `trolldeploy` 可执行文件；GUI 为 `cargo install trolldeploy-gui`。
- **Release 二进制：** 从 GitHub Releases 下载对应系统的压缩包，并用 `.sha256` 校验文件核对。
- **Homebrew / Scoop：** 见下文。
- **从源码构建**（Rust 1.88，由 `rust-toolchain.toml` 固定）：`cargo build --release -p trolldeploy-cli`，产物为 `target/release/trolldeploy`。

macOS 图形界面：Release 提供 `TrollDeploy GUI.app`（标准 `.app` 包），在 Finder 中双击即可打开窗口，不再启动终端。二进制未签名：若被 Gatekeeper 拦截，请执行 `xattr -dr com.apple.quarantine "TrollDeploy GUI.app"`；Windows SmartScreen 也可能给出警告。

### Homebrew tap 与 Scoop bucket（MVP）

每个稳定版 Release 的说明末尾会追加一个折叠的“For maintainers”部分（由 `release.yml` 中 `release` 任务调用 `scripts/gen-tap-snippets.sh` 生成），包含可直接粘贴的 Homebrew formula 和 Scoop manifest，其中的 URL 与 SHA256 均为真实值。这是 MVP：目前不会自动推送，创建仓库后需手动粘贴。

- Homebrew：创建 `Evil0ctal/homebrew-trolldeploy`，将 formula 提交为 `Formula/trolldeploy.rb`，用户执行 `brew tap Evil0ctal/trolldeploy && brew install trolldeploy`。
- Scoop：创建 bucket 仓库（如 `Evil0ctal/scoop-bucket`），将 manifest 提交为 `bucket/trolldeploy.json`，用户执行 `scoop bucket add trolldeploy https://github.com/Evil0ctal/scoop-bucket && scoop install trolldeploy`。manifest 含 `checkver`/`autoupdate`，bucket 的 Excavator 工作流可自动升级。

`dist/` 下的文件仅为起步模板，一旦有了真实 Release，其中的版本号和哈希就会过期。

## 使用方法

所有子命令都支持全局参数 `--json`（见 [JSON 事件流](#json-事件流)）。

全局日志参数（所有子命令）：`-v` / `-vv` / `-vvv` 依次提高详细程度（info、debug、trace）；`-q` / `--quiet` 仅输出错误（与 `-v` 互斥）；`--log-file <路径>` 同时将日志追加写入文件。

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
- 在 TTY 中批量运行会显示 indicatif 进度条（每台设备一条，外加总进度）；使用 `--json` 或非 TTY 时仍为逐行输出。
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

## 配置全新设备（监管 / supervise）

`trolldeploy provision` 通过 USB 为全新或刚恢复出厂的 iOS 设备（尚未激活，仍停留在“你好”设置助理界面）完成初始配置：激活设备、将其置于监管状态、加入你指定的 Wi-Fi、推迟 iOS 软件更新，并安装 TrollStore helper，尽量减少人工操作。

整个流程分为两个阶段，设备上需要点按且仅需点按一次。它不是零点按，也不是完全无需人工干预。

1. **阶段 A：** 运行下面的命令。它会激活并监管设备，推送 Wi-Fi 与推迟更新描述文件，设置语言和时间，然后重启设备。

   ```sh
   trolldeploy provision <udid> --wifi-ssid <SSID> --i-understand-supervise-banner
   ```

2. **在设备上点按一次：** 在 Wi-Fi 界面点按一次“下一步”/“继续”，设备随后进入主屏幕。
3. **阶段 B：** 运行下面的命令。它会安装 helper，并校验安装是否成功。

   ```sh
   trolldeploy provision --resume <udid>
   ```

Wi-Fi 密码从系统钥匙串读取，或通过 `--wifi-password-file <路径>` 提供。使用 `--no-wifi` 可跳过 Wi-Fi 描述文件。`--defer-updates-days <N>` 设置推迟天数（默认 90；设为 `0` 则不推送推迟描述文件）。

**图形界面：** 打开 Provision 面板，选择设备和 Wi-Fi 网络，勾选同意复选框并点击 Provision；在设备上点按一次之后，再点击 Continue。

**配置前请务必阅读：**

- 监管会在“设置”中留下永久性的“由你的组织监管”横幅。该横幅只能通过抹掉设备（恢复出厂设置）移除，而抹掉设备也会一并清除 helper。不存在原地“取消监管”的方式。
- 这是本地监管（类似 Apple Configurator），不是 MDM 或 ABM 注册。
- “推迟更新”只是将 iOS 软件更新推迟最多 90 天，并不会禁用自动更新，也不会更改任何更新开关。
- 它不会把自动锁定设为“永不”。
- 仅适用于全新、未激活的设备。预检会拒绝任何已完成设置或已被监管的设备，且绝不会为了继续而抹掉设备。
- 必须明确同意横幅提示：需传入 `--i-understand-supervise-banner`（图形界面提供同意复选框）。
- 支持范围：iOS 15.2 至 17.0.x，与 TrollStore helper 的支持范围相同；不支持 iOS 18 及更高版本。
- 已在运行 iOS 15.8.x 的真机上验证。范围内的其他版本预计可用，但尚未经过验证，详见[支持的设备](#支持的设备)。

## 真机冒烟测试（自托管 runner）

`.github/workflows/real-device-smoke.yml` 是仅可手动触发（`workflow_dispatch`）的模板，会构建 CLI，并对真实 iPhone 依次执行安装、再次安装（应全部跳过）和卸载指引。它需要一台 Mac 上的自托管 runner，且至少连接一台已配对、已解锁的 iPhone（USB）。注意：它会为所有已连接设备安装 helper。

1. 在仓库中打开 Settings、Actions、Runners、New self-hosted runner，选择 macOS，按页面给出的下载与 `./config.sh --url ... --token ...` 命令操作。
2. `config.sh` 询问标签时添加 `trolldeploy-rig`（工作流目标为 `[self-hosted, macos, trolldeploy-rig]`）。使用 GitHub CLI 可获取令牌：`gh api -X POST repos/<owner>/<repo>/actions/runners/registration-token --jq .token`。
3. 执行 `./svc.sh install && ./svc.sh start` 安装为服务，使其在登录会话中运行并能访问 usbmuxd。
4. 确保已安装 Rust，在 iPhone 上信任这台 Mac 并保持解锁，然后在 Actions 页面运行该工作流。

仅在你信任的私有仓库上使用自托管 runner；fork 可能在你的 Mac 上执行代码。

## 签名（可选）

预编译二进制**未签名**。在 macOS 上，下载后需运行一次 `xattr -dr com.apple.quarantine <二进制或 app>`，否则会被 Gatekeeper 拦截。在 Windows 上，SmartScreen 会弹出警告，点击“更多信息”再“仍要运行”即可。

如果希望签名后让最终用户开箱即用，有两条路径：

- **macOS Developer ID**（$99/年）：在 Apple Developer 门户生成证书，向仓库添加 `APPLE_SIGNING_IDENTITY`、`APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID` 四个 secrets，然后在 `release.yml` 中使用纯 Rust 的 `rcodesign` 签名并公证。TODO：暂无对应 PR。
- **Windows Authenticode**（EV 证书，DigiCert 或 Sectigo，$300+/年）：在发布工作流中用 `signtool.exe` 对 `.exe` 签名。

是否签名可由维护者日后决定；v1 有意以未签名形式发布。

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

`trolldeploy-gui` 是面向更习惯窗口操作的桌面图形界面：左侧展示已连接的 USB 设备，可查看详情，并对所选设备运行 **Install / 安装**、**Reinstall / 强制重装** 或 **Uninstall / 卸载**，带实时事件日志和状态行。设备列表每 2 秒自动刷新。

- **Doctor 面板：** 一键运行与 `trolldeploy doctor` 相同的检查（usbmuxd、配对、磁盘空间、下载可达性、缓存），无需打开终端。
- **设置弹窗：** 安装载体应用、并发、默认强制重装、完成后重启；持久化到 `<config-dir>/trolldeploy/gui.toml`。

```sh
cargo run -p trolldeploy-gui
```

macOS 的 Release 构建由 `scripts/package-macos-app.sh` 打包为 `TrollDeploy GUI.app`（含 Info.plist、图标和 `CFBundleExecutable`）。Linux 构建时需要 GTK/X11/xkbcommon 等开发包，清单见 `.github/workflows/release.yml`。

## JSON 事件流

使用 `--json` 时，日志和每台设备的事件以 NDJSON 输出：每行一个 JSON 对象，且首字段始终为 `"schema_version":1`。UDID 会缩短为 7 位，最后的 `summary` 事件给出整批统计。

```json
{"schema_version":1,"ts":"2026-01-01T12:00:00.000Z","udid":"0123456","event":"installed","elapsed_ms":41230}
```

## 维护者配置要求

发布由 [release-please](https://github.com/googleapis/release-please) 自动化：向 `Release` 分支合并约定式提交（`feat:`、`fix:`、`BREAKING CHANGE`）后，会生成 `chore(release)` PR 来提升版本号并更新 `CHANGELOG.md`；合并该 PR 即创建标签和 GitHub Release，`release.yml` 随后构建 4x2 矩阵（4 个目标平台的 CLI + GUI）并附加产物。

| 密钥 / 资源 | 用途 | 配置方法 |
| --- | --- | --- |
| `RELEASE_PLEASE_TOKEN`（**必需**） | release-please 发布 PR，并触发 `release.yml` | 需 `Contents: RW` + `Pull requests: RW` 的 PAT；`gh secret set RELEASE_PLEASE_TOKEN`。缺少时无法创建发布 PR，GITHUB_TOKEN 创建的标签也不会触发工作流。 |
| `CRATES_IO_TOKEN` | `crates` 任务在稳定版 `v*` 标签上依次发布 `trolldeploy-core`、`trolldeploy-cli`、`trolldeploy-gui` | 用 GitHub 登录 crates.io 并验证邮箱，在 https://crates.io/me 生成含 `publish-new` 与 `publish-update` 权限的 token；`gh secret set CRATES_IO_TOKEN`。 |
| 自托管 runner | 真机冒烟测试 | 见[真机冒烟测试](#真机冒烟测试自托管-runner)。 |

说明：构建使用 `cargo build --locked`；请确认每个发布 PR 的差异中包含 `Cargo.lock`（备用方案：`cargo update -w`）。产物使用 `<os>-<arch>` 后缀命名，例如 `trolldeploy-0.1.0-linux-x86_64.tar.gz`、`trolldeploy-gui-0.1.0-macos-aarch64.tar.gz`、`trolldeploy-0.1.0-windows-x86_64.zip`，均附带 `.sha256`。下载链接格式：`https://github.com/Evil0ctal/TrollDeploy/releases/download/v<version>/trolldeploy-<version>-<os>-<arch>.<tar.gz|zip>`。依赖目标三元组的工具（如 cargo-binstall）需要覆盖 `pkg-url`。Release 说明为中英双语。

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
