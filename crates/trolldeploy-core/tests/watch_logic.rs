use trolldeploy_core::watch::{decide_trust, SessionDedupe, TrustDecision, WatchConfig};

fn cfg(allowlist: &[&str], trust_all: bool) -> WatchConfig {
    WatchConfig {
        allowlist: allowlist.iter().map(|s| (*s).to_string()).collect(),
        trust_all,
        max_concurrent: 4,
        app: "Tips".into(),
        reboot: true,
        reinstall: false,
        json: false,
    }
}

#[test]
fn allowlisted_udid_is_allowed() {
    let c = cfg(&["aaaa"], false);
    let d = SessionDedupe::default();
    assert!(matches!(decide_trust(&c, "aaaa", &d), TrustDecision::Allow));
}

#[test]
fn trust_all_allows_any() {
    let c = cfg(&[], true);
    let d = SessionDedupe::default();
    assert!(matches!(decide_trust(&c, "bbbb", &d), TrustDecision::Allow));
}

#[test]
fn unknown_udid_requires_prompt() {
    let c = cfg(&["aaaa"], false);
    let d = SessionDedupe::default();
    assert!(matches!(
        decide_trust(&c, "cccc", &d),
        TrustDecision::Prompt
    ));
}

#[test]
fn already_installed_is_dedupe() {
    let c = cfg(&[], true);
    let mut d = SessionDedupe::default();
    d.mark_installed("dddd");
    assert!(matches!(
        decide_trust(&c, "dddd", &d),
        TrustDecision::Dedupe(_)
    ));
}

#[test]
fn rejected_is_dedupe() {
    let c = cfg(&[], false);
    let mut d = SessionDedupe::default();
    d.mark_rejected("eeee");
    assert!(matches!(
        decide_trust(&c, "eeee", &d),
        TrustDecision::Dedupe(_)
    ));
}

#[test]
fn already_helpered_is_dedupe() {
    let c = cfg(&[], true);
    let mut d = SessionDedupe::default();
    d.mark_already_helpered("ffff");
    assert!(matches!(
        decide_trust(&c, "ffff", &d),
        TrustDecision::Dedupe(_)
    ));
}
