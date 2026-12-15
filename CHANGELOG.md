# Changelog

## [0.5.0](https://github.com/Evil0ctal/TrollDeploy/compare/v0.4.0...v0.5.0) (2026-12-15)


### Features

* **provision:** Phase 5 — supervise a fresh device + install the helper over USB ([0cf051a](https://github.com/Evil0ctal/TrollDeploy/commit/0cf051ae25a8802d798adca6a6886f3ab443b10e))

## [0.4.0](https://github.com/Evil0ctal/TrollDeploy/compare/v0.3.1...v0.4.0) (2026-12-12)


### Features

* **gui:** auto-probe helper status on selection + multi-select batch operations ([f25534f](https://github.com/Evil0ctal/TrollDeploy/commit/f25534fbc038b5cbb432c1d9d0212b5377cd349b))

## [0.3.1](https://github.com/Evil0ctal/TrollDeploy/compare/v0.3.0...v0.3.1) (2026-12-12)


### Bug Fixes

* **ci:** make crates.io publish job skip gracefully when CRATES_IO_TOKEN is absent ([5563bd8](https://github.com/Evil0ctal/TrollDeploy/commit/5563bd8f9266d0e7774ea044501190fe3255a3fd))

## [0.3.0](https://github.com/Evil0ctal/TrollDeploy/compare/v0.2.0...v0.3.0) (2026-12-12)


### Features

* **cli:** add --verbose/--quiet/--log-file global flags for tracing control ([939d0ac](https://github.com/Evil0ctal/TrollDeploy/commit/939d0ac5f14b58b8fcd37cad428076aadc9e2296))
* **cli:** add indicatif progress bars for batch install in TTY mode ([c85b6cd](https://github.com/Evil0ctal/TrollDeploy/commit/c85b6cdc072a604175e95462bb7a9f20bbfa20cb))
* **gui:** add Doctor panel and Settings modal ([53576fd](https://github.com/Evil0ctal/TrollDeploy/commit/53576fd91ea6c4889bb58adf8aba924363a7e96a))
* **gui:** package macOS GUI as .app bundle so Finder double-click opens the window ([029cbd2](https://github.com/Evil0ctal/TrollDeploy/commit/029cbd2005ac9a2e95ea8daf8c5e9d939e39d02a))


### Bug Fixes

* **release:** split snippets into its own job; tighten gen-tap-snippets error handling; bump dist templates to 0.1.1 ([a8d6bc5](https://github.com/Evil0ctal/TrollDeploy/commit/a8d6bc5ef0f20f89a00be3473f6de02cc42e122e))

## [0.2.0](https://github.com/Evil0ctal/TrollDeploy/compare/v0.1.1...v0.2.0) (2026-12-12)


### Features

* **gui:** implement minimum viable desktop GUI with device list, install/reinstall/uninstall, live event log ([0c86713](https://github.com/Evil0ctal/TrollDeploy/commit/0c867134ddeb5c1b24cbac506b9deb3b4aeac304))

## [0.1.1](https://github.com/Evil0ctal/TrollDeploy/compare/v0.1.0...v0.1.1) (2026-12-12)


### Bug Fixes

* **release:** correct release-please jsonpath TOML accessor and update dist URLs for new artifact naming ([8869488](https://github.com/Evil0ctal/TrollDeploy/commit/88694889dcd240bc9ac1d0f928eef71deff2f6bd))
* **release:** remove dead release:published trigger, add bootstrap-sha, use --locked for reproducible builds ([50b432c](https://github.com/Evil0ctal/TrollDeploy/commit/50b432c3f481ee8ee42681f6f2aba8d6ac8796ad))
