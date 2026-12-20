// SPDX-License-Identifier: GPL-3.0-or-later
//! Debug builds on Windows only: WebDriver's WebView2 arguments (K-8.7).
//!
//! msedgedriver starts the app with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (with
//! `--remote-debugging-port=0`, among others). wry always passes its own arguments through the
//! WebView2 API (`CoreWebView2EnvironmentOptions::AdditionalBrowserArguments`) and doesn't read
//! the variable. On WebView2 158 the API value wins, so the browser started without a debugging
//! port and the tauri-driver session timed out ("DevToolsActivePort file doesn't exist").
//! Debug builds pass the variable on together with wry's defaults. Release builds never read it.

/// The variable msedgedriver sets (and WebView2 documents).
// Read in lib.rs on Windows debug builds; elsewhere only the tests build this module.
#[cfg_attr(not(all(windows, debug_assertions)), allow(dead_code))]
pub const ENV: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

const DISABLE_FEATURES: &str = "--disable-features=";
/// wry 0.57's defaults (`webview2/mod.rs`, `create_environment`): passing our own arguments
/// replaces them, so they're repeated here. `autoplay` is on by default in wry and Tauri.
const WRY_DISABLED_FEATURES: &str = "msWebOOUI,msPdfOOUI,msSmartScreenProtection";
const WRY_AUTOPLAY: &str = "--autoplay-policy=no-user-gesture-required";

/// wry's default arguments plus the `env` value, or `None` (keep wry's defaults) when the
/// variable is unset or blank. Chromium keeps only the last copy of a switch, so the
/// `--disable-features` lists are merged into one. Arguments are split at whitespace: quoted
/// values with spaces aren't supported (msedgedriver sends none).
pub fn merged(env: Option<&str>) -> Option<String> {
    let mut features = vec![WRY_DISABLED_FEATURES];
    let mut args = vec![WRY_AUTOPLAY];
    for arg in env?.split_whitespace() {
        match arg.strip_prefix(DISABLE_FEATURES) {
            Some(list) => features.extend(list.split(',').filter(|f| !f.is_empty())),
            None => args.push(arg),
        }
    }
    if args.len() == 1 && features.len() == 1 {
        return None;
    }
    Some(format!(
        "{DISABLE_FEATURES}{} {}",
        features.join(","),
        args.join(" ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the wry default arguments look like on the browser's command line.
    const WRY_DEFAULTS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

    #[test]
    fn unset_or_blank_keeps_the_default_path() {
        assert_eq!(merged(None), None);
        assert_eq!(merged(Some("")), None);
        assert_eq!(merged(Some("  \t ")), None);
    }

    #[test]
    fn the_defaults_are_kept_and_the_variable_appended() {
        assert_eq!(
            merged(Some("--remote-debugging-port=0 --enable-automation")).as_deref(),
            Some(format!("{WRY_DEFAULTS} --remote-debugging-port=0 --enable-automation").as_str())
        );
    }

    #[test]
    fn disabled_features_are_merged_into_one_switch() {
        assert_eq!(
            merged(Some(
                "--disable-features=IgnoreDuplicateNavs,Prewarm --no-first-run"
            ))
            .as_deref(),
            Some(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,IgnoreDuplicateNavs,Prewarm \
                 --autoplay-policy=no-user-gesture-required --no-first-run"
            )
        );
    }

    /// The value msedgedriver 158 set in CI (run 50626806490).
    #[test]
    fn msedgedriver_gets_its_debugging_port_and_wry_keeps_its_features() {
        let ci = "--allow-pre-commit-input --disable-background-networking \
            --disable-background-timer-throttling --disable-backgrounding-occluded-windows \
            --disable-client-side-phishing-detection --disable-default-apps \
            --disable-features=IgnoreDuplicateNavs,Prewarm --disable-hang-monitor \
            --disable-popup-blocking --disable-prompt-on-repost --disable-sync --enable-automation \
            --enable-logging --log-level=0 --no-first-run --no-service-autorun \
            --password-store=basic --remote-debugging-port=0 --test-type=webdriver \
            --use-mock-keychain";
        let args = merged(Some(ci)).unwrap();
        let switches: Vec<&str> = args.split(' ').collect();
        assert!(switches.contains(&"--remote-debugging-port=0"), "{args}");
        assert!(switches.contains(&WRY_AUTOPLAY), "{args}");
        let disable: Vec<&str> = switches
            .iter()
            .filter(|s| s.starts_with(DISABLE_FEATURES))
            .copied()
            .collect();
        assert_eq!(
            disable,
            [
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,IgnoreDuplicateNavs,Prewarm"
            ]
        );
        assert_eq!(switches.len(), ci.split_whitespace().count() + 1);
    }
}
