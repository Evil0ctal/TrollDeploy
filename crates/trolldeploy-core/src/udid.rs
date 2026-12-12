//! UDID shape validation shared by fleet config and the watch allowlist.
//!
//! Two shapes exist: the classic 40 hex characters, and the 25-character
//! `XXXXXXXX-XXXXXXXXXXXXXXXX` form (8 hex, dash, 16 hex) used by newer devices.

const CLASSIC_LEN: usize = 40;
const MODERN_LEN: usize = 25;
const MODERN_DASH_AT: usize = 8;

/// Human-readable description of the accepted shapes, for error messages.
pub const EXPECTED_SHAPES: &str = "40 hex chars or 8 hex, dash, 16 hex";

/// Whether `s` is a classic (40 hex) or modern (8 hex, `-`, 16 hex) UDID.
/// Hex digits are accepted in either case.
#[must_use]
pub fn is_valid_udid(s: &str) -> bool {
    let b = s.as_bytes();
    match b.len() {
        CLASSIC_LEN => b.iter().all(u8::is_ascii_hexdigit),
        MODERN_LEN => {
            b[MODERN_DASH_AT] == b'-'
                && b[..MODERN_DASH_AT].iter().all(u8::is_ascii_hexdigit)
                && b[MODERN_DASH_AT + 1..].iter().all(u8::is_ascii_hexdigit)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_valid_udid;

    #[test]
    fn accepts_classic_lower_and_upper() {
        assert!(is_valid_udid("6618c3a75e68948f3cf4dd651a0573e7ca8397d3"));
        assert!(is_valid_udid("6618C3A75E68948F3CF4DD651A0573E7CA8397D3"));
    }

    #[test]
    fn accepts_modern() {
        assert!(is_valid_udid("00008110-001A2B3C4D5E6F78"));
        assert!(is_valid_udid("00008110-001a2b3c4d5e6f78"));
    }

    #[test]
    fn rejects_malformed() {
        assert!(!is_valid_udid(""));
        assert!(!is_valid_udid("abc"));
        assert!(!is_valid_udid(&"z".repeat(40)));
        assert!(!is_valid_udid("0000811-0001A2B3C4D5E6F78"));
        assert!(!is_valid_udid("00008110001A2B3C4D5E6F78A"));
        assert!(!is_valid_udid("00008110-001A2B3C4D5E6F789"));
        assert!(!is_valid_udid("00008110-001A2B3C4D5E6F7G"));
        assert!(!is_valid_udid("00008110_001A2B3C4D5E6F78"));
        // 25 bytes but multi-byte char: must not panic.
        assert!(!is_valid_udid("0000811é-001A2B3C4D5E6F7"));
    }
}
