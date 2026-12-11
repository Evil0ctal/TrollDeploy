// SPDX-License-Identifier: MIT
//! Pinned `TrollStore` `PersistenceHelper_Embedded` reference.
//!
//! Source: opa334/TrollStore release 2.1.1, published 2026-04-01
//! URL: <https://github.com/opa334/TrollStore/releases/download/2.1.1/PersistenceHelper_Embedded>
//! Expected file size: `213_635` bytes
//! Pinned on: 2026-12-11 (Task 1.4)
//!
//! To rotate: download the asset, compute `shasum -a 256`, paste the hex
//! into `PINNED_SHA256_HEX`, update `PINNED_TAG` and the comment above.

pub const PINNED_TAG: &str = "2.1.1";
pub const PINNED_URL: &str =
    "https://github.com/opa334/TrollStore/releases/download/2.1.1/PersistenceHelper_Embedded";
pub const PINNED_SHA256_HEX: &str =
    "f0915cb7a608522ef84a43c6617433037e030ff68f5db89a6bb982f8430a0cb9";
#[allow(dead_code)] // documentation of the pin; not enforced separately from the hash
pub const PINNED_SIZE_BYTES: u64 = 213_635;
