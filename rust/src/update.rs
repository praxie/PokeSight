//! Asks GitHub once per start whether a newer release exists. The portable app has no updater, so users would
//! otherwise stay on old versions. One anonymous request to the GitHub API; nothing about the user is sent. Any failure
//! (offline, rate limit, changed API) just means no notice.

use std::time::Duration;

use regex::Regex;

/// The repository this version is released from (`repository` in Cargo.toml): its latest GitHub release is checked.
/// The Java original's releases have their own version numbers and are not this app's.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The GitHub API address of the latest release of [`REPOSITORY`].
pub fn latest_release_url() -> Option<String> {
    let path = REPOSITORY.strip_prefix("https://github.com/")?.trim_end_matches('/');
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"))
}

/// A release on GitHub: its version ("1.3.0") and its page with the download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub page: String,
}

/// The version this app was built as.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn version_pattern() -> Regex {
    // "rust-v2.0.0": the Rust version's release tags (plain "v1.10.0" tags are the Java version's).
    Regex::new(r"^(?:rust-)?v?(\d+)\.(\d+)\.(\d+)$").unwrap()
}

/// The latest release if it is newer than `current`; `None` on any failure. Blocks: call it on a background thread.
pub fn newer_than(current: &str) -> Option<Release> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(crate::sprite::USER_AGENT)
        .build()
        .into();
    let url = latest_release_url()?;
    let result = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut response| response.body_mut().read_to_string());
    match result {
        Ok(json) => parse(&json).filter(|latest| is_newer(&latest.version, current)),
        Err(e) => {
            log::info!("Update check failed: {e}");
            None
        }
    }
}

pub fn parse(json: &str) -> Option<Release> {
    let release: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = release.get("tag_name")?.as_str()?;
    let page = release.get("html_url")?.as_str()?;
    let version = version_pattern().captures(tag)?;
    if !page.starts_with("https://github.com/") {
        return None;
    }
    Some(Release { version: format!("{}.{}.{}", &version[1], &version[2], &version[3]), page: page.to_string() })
}

/// Compares "major.minor.patch" numerically; anything else is never newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let pattern = version_pattern();
    let parts = |v: &str| -> Option<[u64; 3]> {
        let c = pattern.captures(v)?;
        Some([c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?])
    };
    match (parts(candidate), parts(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_are_parsed() {
        let json = r#"{"tag_name": "v1.10.2", "html_url": "https://github.com/AlexanderLorbach/PokeSight/releases/tag/v1.10.2"}"#;
        assert_eq!(parse(json).unwrap().version, "1.10.2");
        assert!(parse(r#"{"tag_name": "v1.0.0", "html_url": "https://evil.example/"}"#).is_none());
        assert!(parse(r#"{"tag_name": "nightly", "html_url": "https://github.com/x"}"#).is_none());
        assert!(parse("not json").is_none());
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("1.7.0", "1.7.0"));
        assert!(!is_newer("1.6.9", "1.7.0"));
        assert!(!is_newer("x", "1.7.0"));
    }

    #[test]
    fn checks_the_releases_of_this_repository() {
        assert_eq!(
            latest_release_url().as_deref(),
            Some("https://api.github.com/repos/praxie/pokesight/releases/latest")
        );
    }

    #[test]
    fn reads_the_rust_release_tags() {
        let json = r#"{"tag_name": "rust-v2.1.0", "html_url": "https://github.com/praxie/pokesight/releases/tag/rust-v2.1.0"}"#;
        assert_eq!(parse(json).unwrap().version, "2.1.0");
    }
}
