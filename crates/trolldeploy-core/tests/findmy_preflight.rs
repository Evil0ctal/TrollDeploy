use trolldeploy_core::error::Error;
use trolldeploy_core::telemetry::events::classify_error;
use trolldeploy_core::transport::lockdown::parse_is_associated;

#[test]
fn boolean_values_map_to_some() {
    assert_eq!(
        parse_is_associated(&plist::Value::Boolean(true)),
        Some(true)
    );
    assert_eq!(
        parse_is_associated(&plist::Value::Boolean(false)),
        Some(false)
    );
}

#[test]
fn non_boolean_value_is_unknown() {
    assert_eq!(
        parse_is_associated(&plist::Value::String("yes".into())),
        None
    );
}

#[test]
fn find_my_error_message_and_class() {
    let e = Error::FindMyEnabled;
    assert!(!e.to_string().is_empty());
    assert_eq!(classify_error(&e), "other");
}
