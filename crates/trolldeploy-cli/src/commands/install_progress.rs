// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Evil0ctal

//! Optional per-device progress spinners for batch installs.
//!
//! Spinners draw to stderr and are enabled only when `--json` is off, the
//! batch holds more than one device and stderr is a terminal. In every other
//! case [`Progress`] is a no-op and callers fall back to plain text lines, so
//! the stdout contract (`OK` / `SKIP`) is unchanged.

use std::io::IsTerminal;
use std::time::Duration;

use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};

/// Spinner redraw interval.
const TICK_MS: u64 = 100;
/// Spinner template: spinner, short UDID, current stage.
// Keep in sync with SHORT_UDID_LEN in install.rs
const TEMPLATE: &str = "{spinner} {prefix:7} {msg}";

/// Shared handle over an optional `MultiProgress`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Progress {
    mp: Option<MultiProgress>,
}

impl Progress {
    /// Plain mode: no spinners.
    pub(crate) fn disabled() -> Self {
        Self { mp: None }
    }

    /// Enable spinners only for non-JSON batch runs on a terminal stderr.
    pub(crate) fn detect(json: bool, batch_mode: bool) -> Self {
        Self::from_flag(!json && batch_mode && std::io::stderr().is_terminal())
    }

    fn from_flag(enabled: bool) -> Self {
        if !enabled {
            return Self::disabled();
        }
        let mp = MultiProgress::with_draw_target(ProgressDrawTarget::stderr_with_hz(10));
        if mp.is_hidden() {
            return Self::disabled();
        }
        Self { mp: Some(mp) }
    }

    /// Build with an explicit (possibly hidden) target; used by tests.
    #[cfg(test)]
    fn with_multi(mp: MultiProgress) -> Self {
        Self { mp: Some(mp) }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.mp.is_some()
    }

    /// Add a spinner for one device, or `None` in plain mode.
    pub(crate) fn add_device(&self, short_udid: &str) -> Option<ProgressBar> {
        let mp = self.mp.as_ref()?;
        let bar = mp.add(ProgressBar::new_spinner());
        if let Ok(style) = ProgressStyle::with_template(TEMPLATE) {
            bar.set_style(style);
        }
        bar.set_prefix(short_udid.to_owned());
        bar.set_message("starting");
        bar.enable_steady_tick(Duration::from_millis(TICK_MS));
        Some(bar)
    }

    /// Print a stdout line without tearing the spinners.
    pub(crate) fn println_stdout(&self, line: &str) {
        match &self.mp {
            Some(mp) => mp.suspend(|| println!("{line}")),
            None => println!("{line}"),
        }
    }

    /// Print a stderr line without tearing the spinners.
    pub(crate) fn eprintln(&self, line: &str) {
        match &self.mp {
            Some(mp) => {
                // `println` only fails on I/O errors writing to the terminal.
                let _ = mp.println(line);
            }
            None => eprintln!("{line}"),
        }
    }

    /// Remove any remaining spinner rows (call before the final summary).
    pub(crate) fn clear(&self) {
        if let Some(mp) = &self.mp {
            let _ = mp.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_or_single_device_is_disabled() {
        assert!(!Progress::detect(true, true).is_enabled());
        assert!(!Progress::detect(false, false).is_enabled());
    }

    #[test]
    fn non_terminal_stderr_is_disabled() {
        // `cargo test` captures stderr, so it is never a terminal here.
        assert!(!Progress::detect(false, true).is_enabled());
        assert!(!Progress::from_flag(false).is_enabled());
    }

    #[test]
    fn disabled_adds_no_bar() {
        assert!(Progress::disabled().add_device("abc").is_none());
    }

    #[test]
    fn hidden_target_bar_accepts_messages() {
        let p = Progress::with_multi(MultiProgress::with_draw_target(ProgressDrawTarget::hidden()));
        let bar = p.add_device("abc1234").expect("bar");
        bar.set_message("probing helper");
        bar.finish_and_clear();
        p.eprintln("x");
        p.clear();
    }
}
