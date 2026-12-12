# TrollDeploy

[English](README.md) | [简体中文](README.zh-CN.md)

TrollDeploy is a high-performance TrollStore installer written entirely in Rust. It installs the TrollStore helper on iOS / iPadOS devices over USB, one device or a whole rack at a time.

## What TrollDeploy does

- **Batch install:** deploy the helper to many USB devices in one run, with bounded concurrency, retries and a pre-flight probe that skips devices that already have it.
- **Watch mode:** stay running and install on each device as it is plugged in, with a per-device trust policy.
- **Doctor:** check usbmuxd, pairing, disk space, helper download reachability and cache integrity before you start.
- **Uninstall guidance:** check devices and get step-by-step removal guidance for the helper.
- **Single binary:** no Python runtime, OpenSSL or libimobiledevice. Scriptable through an NDJSON event stream.

## Supported devices

TrollDeploy supports the same iOS / iPadOS builds that the opa334/TrollStore helper supports. See <https://github.com/opa334/TrollStore/blob/main/README.md> for the current compatibility list. At the time of writing, the window spans iOS 15.2 through 17.0 build 21A331.

Devices must be connected over USB and already paired ("Trust This Computer"). Host requirements: Windows needs Apple Mobile Device Service (from iTunes or the Apple Devices app); Linux needs the `usbmuxd` daemon; macOS needs nothing extra.

## Install

There is no tagged release yet, so build from source (Rust 1.88, pinned by `rust-toolchain.toml`):

```sh
cargo build --release -p trolldeploy-cli
```

The binary is `target/release/trolldeploy`. The release workflow runs automatically on every push to the `Release` branch and builds the platform binaries on GitHub Actions. Every push to `Release` also publishes a GitHub Release marked as a prerelease (tagged `v<version>-dev.<short-sha>`) with the binaries attached, while pushes of a `v*` tag create the stable (or, with a `-` suffix, prerelease) GitHub Release.

## Usage

Every subcommand accepts the global `--json` flag (see [JSON event stream](#json-event-stream)).

### `list`

```sh
trolldeploy list
```

Shows each USB device with its iOS version, support verdict and UDID.

### `install`

```sh
trolldeploy install --all --concurrency 4
```

Pick exactly one target source: `--udid <UDID>` (repeatable), `--all`, or `--config <devices.toml>`. Useful options: `--app <Name>`, `--concurrency` (1-8), `--retry-failed`, `--reinstall`, `--no-reboot`.

- Without `--app`, the first removable app found from a fallback chain (Tips, GarageBand, iMovie, Keynote, ...) is used. Core system apps (Settings, Phone, Safari, ...) are never used, even if named.
- Devices that already have the helper are skipped unless you pass `--reinstall`.
- Exit codes: `0` success, `1` partial failure, `2` configuration error, `3` every device unsupported.

With `--json`, each step is one line:

```sh
trolldeploy --json install --udid 0123456789abcdef0123456789abcdef01234567
```

### `watch`

```sh
trolldeploy watch --allowlist-file trusted-udids.txt --max-concurrent 4
```

Runs until Ctrl-C. Trust is per device: `--allowlist`, `--allowlist-file` (one UDID per line), `--trust-all`, or an interactive prompt. With `--json` one of the three flags is required.

### `doctor`

```sh
trolldeploy doctor
```

Prints a pass/fail/skip table with hints for fixing problems.

### `uninstall`

```sh
trolldeploy uninstall --udid 0123456789abcdef0123456789abcdef01234567
```

Checks the target devices and prints guidance for removing the helper.

### `completions`

```sh
trolldeploy completions --shell zsh > ~/.zfunc/_trolldeploy
```

Supports `bash`, `zsh`, `fish`, `elvish` and `powershell`.

## Configuration

`install --config` reads a TOML fleet file. Unknown fields are rejected and UDIDs must be unique 40-character hex strings. Command-line flags override `[defaults]`.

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

## JSON event stream

With `--json`, logs and per-device events are written as NDJSON: one JSON object per line, always starting with `"schema_version":1`. UDIDs are shortened to 7 characters, and a final `summary` event carries the batch totals.

```json
{"schema_version":1,"ts":"2026-01-01T12:00:00.000Z","udid":"0123456","event":"installed","elapsed_ms":41230}
```

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

`cargo run -p trolldeploy-core --example dump_system_apps` lists the system apps on an attached device, which is useful when tuning the fallback chain. Issues and pull requests are welcome.

## Credits

- [opa334/TrollStore](https://github.com/opa334/TrollStore): the installer whose persistence helper TrollDeploy deploys.
- [JJTech0130/TrollRestore](https://github.com/JJTech0130/TrollRestore): the original Python sparse-restore flow this project ports to Rust.
- Thanks to Nathan, Mike and Dhinak G for the sparse-restore research cited in TrollRestore. See [NOTICE](NOTICE) for details.

## License

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 Evil0ctal.
