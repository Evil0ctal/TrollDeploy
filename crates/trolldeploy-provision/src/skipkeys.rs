//! SkipSetup key array for iOS 15.2-17.0.x (Addendum §E).
//!
//! go-ios `skipAllSetup` (71 keys) minus the 10 keys introduced after iOS 17.0.
//! `ActionButton` (17.0) is kept; the 4 deprecated-but-accepted keys are retained;
//! `DeviceFeaturesTour` is deliberately NOT included (never in go-ios).

pub const SKIP_SETUP_IOS15_17: &[&str] = &[
    "Accessibility","AccessibilityAppearance","ActionButton","Android","Appearance","AppleID","AppStore",
    "Avatar","Biometric","CloudStorage","DeviceProtection","DeviceToDeviceMigration","Diagnostics","Display",
    "ExpressLanguage","FileVault","iCloudDiagnostics","iCloudStorage","iMessageAndFaceTime","IntendedUser",
    "Keyboard","Language","LanguageAndLocale","Location","LockdownMode","MessagingActivationUsingPhoneNumber",
    "Passcode","Payment","PreferredLanguage","Privacy","Region","Registration","Restore","RestoreCompleted",
    "Safety","ScreenSaver","ScreenTime","SIMSetup","Siri","SoftwareUpdate","SpokenLanguage","TapToSetup",
    "TermsOfAddress","Tips","Tone","TOS","TouchID","TrueToneDisplay","TVHomeScreenSync","TVProviderSignIn",
    "TVRoom","UnlockWithWatch","UpdateCompleted","Wallpaper","WatchMigration","Welcome","WiFi",
    // deprecated but still accepted (safe-ignored)
    "DisplayTone","HomeButtonSensitivity","OnBoarding","Zoom",
];
