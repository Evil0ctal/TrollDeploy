# TrollDeploy

[English](README.md) | [简体中文](README.zh-CN.md)

A maintained, Rust-native successor to TrollRestore, with batch installation.

> **Status:** in development. Tagged releases ship the CLI only; the desktop GUI is not shipped.

## What is TrollDeploy

TrollDeploy installs the TrollStore helper on supported iOS/iPadOS devices over USB. It reuses the sparse-restore primitive from the upstream TrollRestore project: it replaces a removable system app's container with the helper through a backup restore. Unlike the Python original, it can target many devices from one workstation in a single run.

- Written in Rust. Each target ships as one binary, with no Python runtime, OpenSSL or libimobiledevice.
- The logic lives in `trolldeploy-core`, shared by the CLI (`trolldeploy`) and the planned GUI (`trolldeploy-gui`, a placeholder for now).
- Intended for workshops, repair shops and device labs. Devices must already be paired ("Trust This Computer").
- Only USB devices are handled. Wi-Fi-attached devices are skipped.

## Supported devices

| Platform | Supported versions |
|----------|--------------------|
| iOS / iPadOS 15.2 - 16.7 | 15.2 through 16.7 build 20H18 (RC) |
| iOS / iPadOS 17.0 | Builds 21A326 / 21A327 / 21A329 / 21A331 |

Other versions, including iOS 14, 15.0-15.1.1 and 17.0.1 or later, are not supported and are reported as unsupported.

Host requirements: Windows needs Apple Mobile Device Service (from iTunes or the Apple Devices app); Linux needs the `usbmuxd` daemon; macOS 11+ needs nothing extra.

## Install

Prebuilt binaries and SHA-256 sums are attached to each tagged release on the project's GitHub releases page. Archives are named `trolldeploy-vX.Y.Z-<target>.tar.gz` (`.zip` on Windows), for example `trolldeploy-v0.1.0-aarch64-apple-darwin.tar.gz`. Targets: `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-unknown-linux-gnu`.

Releases are unsigned in v1. On macOS, a browser download is quarantined by Gatekeeper; clear it after extracting:

```sh
tar -xzf trolldeploy-v0.1.0-aarch64-apple-darwin.tar.gz
xattr -dr com.apple.quarantine trolldeploy-v0.1.0-aarch64-apple-darwin/trolldeploy
```

On Windows, SmartScreen may warn about the unsigned `trolldeploy.exe`; choose "More info" then "Run anyway".

To build from source instead (Rust 1.85, pinned by `rust-toolchain.toml`):

```sh
cargo build --release
```

The binary is `target/release/trolldeploy`.

## Usage

All subcommands accept the global `--json` flag, which writes logs and per-device events as NDJSON (one JSON object per line, with a `schema_version` field).

### `list`

```sh
trolldeploy list
```

Lists devices known to usbmuxd with iOS version, support verdict and UDID.

### `install`

```sh
trolldeploy install --all --concurrency 4
```

Installs on one or more devices. Pick exactly one source: `--udid <UDID>` (repeatable), `--all` (every USB device), or `--config <devices.toml>`. Other options: `--app`, `--concurrency` (1-8, default 4), `--retry-failed` (default 2), `--reinstall`, `--no-reboot`, `--helper <path>` (with `--helper-unverified` to skip the SHA-256 check).

By default the helper binary is the pinned TrollStore 2.1.1 `PersistenceHelper_Embedded`, verified against a compiled-in SHA-256.

**Pre-flight probe and `--reinstall`.** Before restoring, the tool checks whether the target container already holds the helper. If it does, the device is skipped and counted as skipped, not failed. If the probe cannot tell, it proceeds with the install. `--reinstall` bypasses the probe and installs anyway.

**Target app.** Without `--app`, the tool walks a fallback chain and uses the first removable app present on the device: Tips, GarageBand, iMovie, Keynote, Numbers, Pages, Books, Podcasts, News, Stocks. With `--app <Name>`, exactly that app is used and there is no fallback.

**Sensitive-app blocklist.** Core system apps can never be the install vector, even when removable and even when named explicitly with `--app`: Settings, Phone, Messages, Camera, Photos, Safari, Mail, AppStore, FindMy, Shortcuts, Files, Health, Wallet, Clock, Calendar, Weather, Maps, Music. Naming one is a configuration error (exit 2) and nothing is installed.

**Exit codes:** `0` success (including already-installed skips), `1` partial failure, `2` configuration error, `3` every device unsupported.

### `watch`

```sh
trolldeploy watch --allowlist-file trusted-udids.txt --max-concurrent 4
```

Runs until Ctrl-C, installing on each device as it is plugged in. Trust is decided per device: `--allowlist` (comma-separated UDIDs), `--allowlist-file` (one UDID per line, `#` comments allowed), `--trust-all`, or otherwise an interactive prompt. With `--json` no prompt is possible, so one of the three trust options is required. Also accepts `--app`, `--reinstall`, `--no-reboot`.

### `doctor`

```sh
trolldeploy doctor
```

Checks the environment and attached devices (usbmuxd, pairing state, free disk space, reachability of the helper release URL, helper cache integrity) and prints a pass/fail/skip table with hints. Use `--json` for machine-readable output.

### `completions`

```sh
trolldeploy completions --shell zsh > /usr/local/share/zsh/site-functions/_trolldeploy
```

Shell completions: prints a completion script to stdout for `bash`, `zsh`, `fish`, `elvish` or `powershell`.

## Configuration

`install --config` reads a TOML fleet file. Unknown fields are rejected, UDIDs must be 40 hex characters and unique, and at least one device is required. Command-line flags override `[defaults]`.

```toml
[defaults]
app = "Tips"        # optional; omit to use the fallback chain
concurrency = 4     # 1..=8
retry_failed = 2
reboot = true

[[devices]]
udid = "0123456789abcdef0123456789abcdef01234567"

[[devices]]
udid = "89abcdef0123456789abcdef0123456789abcdef"
app = "Stocks"      # per-device override
reboot = false
```

## Status / contributing

Phases 0-2 are implemented: single and batch install, `watch`, `doctor`, the probe, the fallback chain, the blocklist, fleet config and NDJSON output. Not done yet: the GUI and the release workflow. Wi-Fi-attached devices are skipped; this is deliberate for now.

Issues and pull requests are welcome. Before submitting, run:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Attribution and license

See [NOTICE](NOTICE) for upstream credits: JJTech (sparserestore primitive), Nathan (verygenericname) who turned it into a TrollStore installer, and Mike (TheMasterOfMike) and Dhinak G for fixes and polish.

MIT; see [LICENSE](LICENSE). Copyright (c) 2026 Evil0ctal.
