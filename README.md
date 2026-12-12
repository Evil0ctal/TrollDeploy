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

The binary is `target/release/trolldeploy`.

Releases are automated with [release-please](https://github.com/googleapis/release-please):

1. Open a PR to `Release` using conventional commits (`feat:`, `fix:`, `BREAKING CHANGE`).
2. On merge, release-please opens a `chore(release)` PR that bumps the version and updates `CHANGELOG.md`.
3. Review and merge that release PR.
4. release-please creates the git tag and a GitHub Release with generated notes.
5. `release.yml` builds the 4x2 matrix (CLI + GUI for 4 targets) and attaches the artifacts to that Release.

Setup (**required**): create a `RELEASE_PLEASE_TOKEN` repository secret (PAT with `Contents: RW` + `Pull requests: RW`). Without it, release-please cannot open the release PR, and `release.yml` will not trigger on release-please-created tags (GITHUB_TOKEN events do not start workflows).

Publishing to crates.io (setup): the `crates` job in `release.yml` publishes `trolldeploy-core`, `trolldeploy-cli` and `trolldeploy-gui` (in that order) on each non-prerelease `v*` tag.
1. Create a crates.io account (log in with GitHub) and verify your email.
2. Generate an API token at https://crates.io/me with the `publish-new` and `publish-update` scopes.
3. Add it as the repository secret `CRATES_IO_TOKEN` (`gh secret set CRATES_IO_TOKEN`).

Note: builds use `cargo build --locked`. release-please bumps the three workspace crate versions in `Cargo.lock` via `extra-files`; check that `Cargo.lock` is in the diff of each release PR (fallback: `cargo update -w`).
Release asset names use a short `<os>-<arch>` suffix instead of the Rust target triple, e.g. `trolldeploy-0.1.0-linux-x86_64.tar.gz`, `trolldeploy-gui-0.1.0-macos-aarch64.tar.gz`, `trolldeploy-0.1.0-windows-x86_64.zip` (each with a `.sha256` sidecar). URL pattern: `https://github.com/Evil0ctal/TrollDeploy/releases/download/v<version>/trolldeploy-<version>-<os>-<arch>.<tar.gz|zip>`. Tools that expect target triples (e.g. cargo-binstall) need a `pkg-url` override. Release notes are bilingual (English / 中文): section headings carry Chinese labels and a download/unpack tips block is prepended.

### Homebrew tap and Scoop bucket (MVP)

Each stable release gets a collapsed "For maintainers" section appended to its notes (by the last step of the `release` job in `release.yml`, via `scripts/gen-tap-snippets.sh`). It holds a ready-to-paste Homebrew formula and Scoop manifest with the real URLs and SHA256 values. This is the MVP: there is no automatic push yet, so after creating the repos you copy the snippets over by hand.

- Homebrew: create `Evil0ctal/homebrew-trolldeploy`, commit the formula as `Formula/trolldeploy.rb`, then users run `brew tap Evil0ctal/trolldeploy && brew install trolldeploy`.
- Scoop: create a bucket repo (e.g. `Evil0ctal/scoop-bucket`), commit the manifest as `bucket/trolldeploy.json`, then users run `scoop bucket add trolldeploy https://github.com/Evil0ctal/scoop-bucket && scoop install trolldeploy`. The manifest includes `checkver`/`autoupdate`, so the bucket's Excavator workflow can bump it automatically.

The files under `dist/` are starter templates only; their versions and hashes go stale once real releases exist.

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

## Real-device smoke (self-hosted runner)

`.github/workflows/real-device-smoke.yml` is a manually triggered template (`workflow_dispatch` only) that builds the CLI and runs install, re-install (all skipped) and uninstall guidance against real iPhones. It needs a self-hosted runner on a Mac with at least one paired, unlocked iPhone attached over USB. It installs the helper on every attached device.

1. In the repo, open Settings, Actions, Runners, New self-hosted runner, and pick macOS. Follow the download and `./config.sh --url ... --token ...` commands shown there.
2. When `config.sh` asks for labels, add `trolldeploy-rig` (the workflow targets `[self-hosted, macos, trolldeploy-rig]`). With the GitHub CLI you can fetch a token via `gh api -X POST repos/<owner>/<repo>/actions/runners/registration-token --jq .token`.
3. Install it as a service with `./svc.sh install && ./svc.sh start`, so it runs under your login session with access to usbmuxd.
4. Make sure Rust is available, trust the Mac on the iPhone, and keep the phone unlocked. Run the workflow from the Actions tab.

Only run self-hosted runners on private repositories you trust; forks can execute code on your Mac.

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

## GUI

TrollDeploy also ships a desktop GUI (`trolldeploy-gui`) for operators who prefer a window to the terminal. It shows attached USB devices on the left, lets you inspect a device, and runs **Install**, **Reinstall** or **Uninstall** on the selected one, with a live event log and per-run status. Device detection runs every 2 seconds; preferences (install vector app, concurrency, reinstall-by-default, reboot-after-restore) live in a settings modal and persist to `<config-dir>/trolldeploy/gui.toml`.

```sh
cargo run -p trolldeploy-gui
```

On macOS the GUI needs a `.app` bundle to launch from Finder (a bare Mach-O opens Terminal on double-click). Linux needs the GTK/X11/xkbcommon dev packages at build time, see `.github/workflows/release.yml`.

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
