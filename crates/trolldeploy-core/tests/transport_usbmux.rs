#[tokio::test]
async fn list_returns_empty_or_devices() {
    // No real device required. Daemon may or may not be reachable in the
    // test env. Both outcomes are acceptable:
    //   Ok(_) — daemon reachable, zero or more devices
    //   Err(Error::Transport(_)) — daemon unreachable; must not panic
    match trolldeploy_core::transport::usbmux::list().await {
        Ok(_) => {}
        Err(trolldeploy_core::error::Error::Transport(_)) => {}
        Err(other) => panic!("unexpected variant: {other:?}"),
    }
}
