//! Once per launch, asks GitHub for the latest release and reports it when it is newer than
//! this build. Silent on any failure; set `ROOMY_NO_UPDATE_CHECK=1` to skip the request.

use std::sync::mpsc;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/sauravkoli31/roomy/releases/latest";
const RELEASES: &str = "https://github.com/sauravkoli31/roomy/releases/tag";

/// A release newer than the running build.
pub struct Release {
    /// "0.2.6", without the tag's leading "v".
    pub version: String,
    /// The release page, where the downloads are.
    pub url: String,
}

/// Check in the background; the receiver gets a release only if it is newer. `notify` runs
/// after a send, to repaint the window.
pub fn check_in_background(notify: impl FnOnce() + Send + 'static) -> mpsc::Receiver<Release> {
    let (tx, rx) = mpsc::channel();
    if std::env::var_os("ROOMY_NO_UPDATE_CHECK").is_some() {
        return rx;
    }
    std::thread::spawn(move || {
        let Some(tag) = fetch_latest_tag() else { return };
        if is_newer(&tag, env!("CARGO_PKG_VERSION")) {
            let version = tag.trim_start_matches('v').to_owned();
            let _ = tx.send(Release { url: format!("{RELEASES}/{tag}"), version });
            notify();
        }
    });
    rx
}

fn fetch_latest_tag() -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into();
    let mut response = agent
        .get(LATEST)
        .header("User-Agent", concat!("roomy/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let body = response.body_mut().read_to_string().ok()?;
    tag_name(&body)
}

/// The `"tag_name"` string from GitHub's release JSON.
fn tag_name(json: &str) -> Option<String> {
    let rest = &json[json.find("\"tag_name\"")? + "\"tag_name\"".len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_owned())
}

/// `v0.2.6` or `0.2.6` as (major, minor, patch).
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether release `tag` is newer than `current`; false when either doesn't parse.
fn is_newer(tag: &str, current: &str) -> bool {
    matches!((parse_version(tag), parse_version(current)), (Some(t), Some(c)) if t > c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.6", "0.2.5"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.0"));
        assert!(!is_newer("v0.2.5", "0.2.5"));
        assert!(!is_newer("v0.2.4", "0.2.5"));
        assert!(!is_newer("nightly", "0.2.5"));
        assert!(!is_newer("v0.2.6-beta", "0.2.5"));
        assert!(!is_newer("v0.2", "0.2.5"));
    }

    /// Hits GitHub: `cargo test -- --ignored live_check`.
    #[test]
    #[ignore]
    fn live_check() {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into();
        let result = agent.get(LATEST).header("User-Agent", "roomy-test").header("Accept", "application/vnd.github+json").call();
        match result {
            Ok(mut r) => {
                let body = r.body_mut().read_to_string().unwrap_or_default();
                println!("status ok, tag = {:?}", tag_name(&body));
            }
            Err(e) => println!("request failed: {e}"),
        }
    }

    #[test]
    fn reads_tag_name() {
        let json = r#"{"url":"x","html_url":"https://github.com/a/b","tag_name" : "v0.2.6","name":"Roomy 0.2.6"}"#;
        assert_eq!(tag_name(json).as_deref(), Some("v0.2.6"));
        assert_eq!(tag_name(r#"{"message":"Not Found"}"#), None);
        assert_eq!(tag_name(r#"{"tag_name":null}"#), None);
    }
}
