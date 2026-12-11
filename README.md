# TrollDeploy

TrollDeploy: a maintained, Rust-native successor to TrollRestore with batch installation support.

> **Status:** v1 is in development. There is no release yet.

## Overview

TrollDeploy installs the TrollStore persistence helper on supported iOS/iPadOS devices by reusing the sparse-restore primitive from the upstream TrollRestore project. The v1 goal is first-class batch installation: one operator workstation installing onto many connected devices in parallel. Batch mode is planned for Phase 3; Phase 1 ships single-device install only.

It is written in Rust so that each target ships as a single binary with no Python runtime and no bundled OpenSSL or libimobiledevice FFI. The core logic lives in a shared library, `trolldeploy-core`, used by both the CLI (`trolldeploy`) and the planned desktop GUI (`trolldeploy-gui`).

It is aimed at operators doing multi-device deployments, such as workshops, repair shops and device labs. v1 is USB only and assumes every target device is already paired ("Trust This Computer") with the workstation. `trolldeploy list` reports connected devices; a `trolldeploy doctor` command that diagnoses pairing and environment problems is planned for Phase 5.

## Supported devices

| Platform | Supported versions |
|----------|--------------------|
| iOS / iPadOS 15.2 – 16.7 | 15.2 through 16.7 build 20H18 (RC) |
| iOS / iPadOS 17.0 | Builds 21A326 / 21A327 / 21A329 / 21A331 |

Other versions, including iOS 14 and 15.0–15.1.1, are not supported.

## Prerequisites

- **Windows:** Apple Mobile Device Service (AMDS) is required. It ships with iTunes or the Apple Devices app.
- **Linux:** the `usbmuxd` daemon is required (`apt install usbmuxd` or your distro's equivalent).
- **macOS:** nothing extra beyond macOS 11+.

## Quick start (CLI)

The GUI arrives in Phase 4 and is not shipped yet.

```sh
trolldeploy list
```

Lists connected devices with their iOS version, support verdict and UDID.

```sh
trolldeploy install --udid <UDID> --app Tips
```

Installs the TrollStore helper on a single device, identified by its UDID, by replacing the Tips system app. `install` requires `--udid` (or `--config`) and exits with code 2 if neither is given.

Batch fan-out across all connected devices via `trolldeploy watch` is planned for Phase 3.

## Build from source

`rust-toolchain.toml` pins Rust 1.85.0; rustup picks it up automatically. Add the target for your platform and build:

```sh
# Windows x64
rustup target add x86_64-pc-windows-msvc
cargo build --release --target x86_64-pc-windows-msvc

# macOS Intel
rustup target add x86_64-apple-darwin
cargo build --release --target x86_64-apple-darwin

# macOS Apple Silicon
rustup target add aarch64-apple-darwin
cargo build --release --target aarch64-apple-darwin

# Linux x64
rustup target add x86_64-unknown-linux-gnu
cargo build --release --target x86_64-unknown-linux-gnu
```

## Verification

SHA-256 sums will be published with each GitHub release. No release exists yet.

## Attribution

See [NOTICE](NOTICE) for upstream credits.

## License

MIT; see [LICENSE](LICENSE).

Copyright (c) 2026 Evil0ctal
