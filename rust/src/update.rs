//! Updates. The Windows build is published on the `windows-build` branch of [`REPOSITORY`]: `PokeSight.exe` and
//! `latest.json`, which names its version, size and SHA-256. On start the app reads `latest.json` (one anonymous
//! request, nothing about the user is sent); if the version is newer it downloads the exe next to the running one,
//! checks size and hash, and swaps the files: Windows lets a running exe be renamed, so the old one becomes
//! `PokeSight.exe.old` (deleted on the next start) and the new one takes its name. A restart starts the new version.
//! Any failure (offline, folder not writable, changed file) leaves the installed version as it is.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use regex::Regex;
use sha2::{Digest, Sha256};

/// The repository this version is released from (`repository` in Cargo.toml).
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// The branch the Windows build is published on.
pub const BRANCH: &str = "windows-build";
/// No exe of PokeSight is near this size; a bigger download is refused.
const MAX_SIZE: u64 = 200 * 1024 * 1024;

fn owner_repo() -> Option<(&'static str, &'static str)> {
    let path = REPOSITORY.strip_prefix("https://github.com/")?.trim_end_matches('/');
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some((owner, repo))
}

fn raw_url(file: &str) -> Option<String> {
    let (owner, repo) = owner_repo()?;
    Some(format!("https://raw.githubusercontent.com/{owner}/{repo}/{BRANCH}/{file}"))
}

pub fn manifest_url() -> Option<String> {
    raw_url("latest.json")
}

pub fn exe_url() -> Option<String> {
    raw_url("PokeSight.exe")
}

/// The branch's page on GitHub, to download by hand.
pub fn page_url() -> String {
    format!("{REPOSITORY}/tree/{BRANCH}")
}

/// A published version: `latest.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// SHA-256 of `PokeSight.exe`, lowercase hex.
    pub sha256: String,
    pub size: u64,
    pub notes: String,
}

/// The version this app was built as.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn version_pattern() -> Regex {
    Regex::new(r"^v?(\d+)\.(\d+)\.(\d+)$").unwrap()
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(timeout)).user_agent(crate::sprite::USER_AGENT).build().into()
}

/// The published version if it is newer than `current`; `None` on any failure. Blocks: call it on a background thread.
pub fn newer_than(current: &str) -> Option<Release> {
    let url = manifest_url()?;
    match agent(Duration::from_secs(10)).get(&url).call().and_then(|mut r| r.body_mut().read_to_string()) {
        Ok(json) => parse(&json).filter(|latest| is_newer(&latest.version, current)),
        Err(e) => {
            log::info!("Update check failed: {e}");
            None
        }
    }
}

pub fn parse(json: &str) -> Option<Release> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = version_pattern().captures(value.get("version")?.as_str()?)?;
    let sha256 = value.get("sha256")?.as_str()?.to_ascii_lowercase();
    let size = value.get("size")?.as_u64()?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) || size == 0 || size > MAX_SIZE {
        return None;
    }
    let notes = value.get("notes").and_then(|n| n.as_str()).unwrap_or_default().to_string();
    Some(Release { version: format!("{}.{}.{}", &version[1], &version[2], &version[3]), sha256, size, notes })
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

/// Whether this build can replace itself: only the Windows exe is published.
pub fn can_install() -> bool {
    cfg!(windows)
}

fn running_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Cannot find PokeSight.exe: {e}"))
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// Deletes what the last update left: the replaced exe (it could not be deleted while it ran) and a broken download.
pub fn remove_leftovers() {
    if let Ok(exe) = running_exe() {
        for suffix in [".old", ".new"] {
            let _ = std::fs::remove_file(sibling(&exe, suffix));
        }
    }
}

/// Downloads `release` next to the running exe and puts it in its place; `progress` counts the bytes received.
/// Blocks: call it on a background thread.
pub fn download_and_install(release: &Release, progress: &AtomicU64) -> Result<(), String> {
    let exe = running_exe()?;
    let url = exe_url().ok_or("No download address")?;
    let mut response = agent(Duration::from_secs(600)).get(&url).call().map_err(|e| format!("Download failed: {e}"))?;
    let reader = response.body_mut().with_config().limit(MAX_SIZE).reader();
    let new = sibling(&exe, ".new");
    let result = save_verified(reader, &new, release, progress).and_then(|()| replace(&exe, &new));
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// Writes the download to `target` and checks its size and SHA-256 against `release`.
fn save_verified(mut reader: impl Read, target: &Path, release: &Release, progress: &AtomicU64) -> Result<(), String> {
    let error = |e: std::io::Error| format!("Cannot save the update to {}: {e}", target.display());
    let mut file = std::fs::File::create(target).map_err(error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buffer).map_err(|e| format!("Download failed: {e}"))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > release.size {
            return Err("The download is bigger than announced".into());
        }
        hasher.update(&buffer[..n]);
        std::io::Write::write_all(&mut file, &buffer[..n]).map_err(error)?;
        progress.store(total, Ordering::Relaxed);
    }
    file.sync_all().map_err(error)?;
    let hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if total != release.size || hash != release.sha256 {
        return Err("The download is damaged (size or checksum differ); try again later".into());
    }
    Ok(())
}

/// Puts `new` in the place of `exe`, keeping the old one as `<exe>.old`; puts the old one back if that fails.
pub fn replace(exe: &Path, new: &Path) -> Result<(), String> {
    let old = sibling(exe, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("Cannot replace {}: {e}", exe.display()))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(format!("Cannot replace {}: {e}", exe.display()));
    }
    Ok(())
}

/// Starts the installed exe again; the caller then closes this one.
pub fn restart() -> Result<(), String> {
    let exe = running_exe()?;
    std::process::Command::new(&exe).spawn().map(|_| ()).map_err(|e| format!("Cannot start {}: {e}", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"; // "hello"

    fn release(size: u64, sha256: &str) -> Release {
        Release { version: "2.1.0".into(), sha256: sha256.into(), size, notes: String::new() }
    }

    #[test]
    fn manifests_are_parsed() {
        let json = format!(r#"{{"version": "2.1.0", "sha256": "{}", "size": 5, "notes": "Faster"}}"#, HASH.to_uppercase());
        assert_eq!(parse(&json), Some(Release { version: "2.1.0".into(), sha256: HASH.into(), size: 5, notes: "Faster".into() }));
        assert!(parse(r#"{"version": "2.1.0", "sha256": "abc", "size": 5}"#).is_none());
        assert!(parse(&format!(r#"{{"version": "nightly", "sha256": "{HASH}", "size": 5}}"#)).is_none());
        assert!(parse(&format!(r#"{{"version": "2.1.0", "sha256": "{HASH}", "size": 0}}"#)).is_none());
        assert!(parse("not json").is_none());
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("2.10.0", "2.9.9"));
        assert!(!is_newer("2.1.0", "2.1.0"));
        assert!(!is_newer("1.9.9", "2.0.0"));
        assert!(!is_newer("x", "2.0.0"));
    }

    #[test]
    fn reads_the_build_branch_of_this_repository() {
        assert_eq!(manifest_url().as_deref(), Some("https://raw.githubusercontent.com/praxie/pokesight/windows-build/latest.json"));
        assert_eq!(exe_url().as_deref(), Some("https://raw.githubusercontent.com/praxie/pokesight/windows-build/PokeSight.exe"));
    }

    #[test]
    fn only_the_announced_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("PokeSight.exe.new");
        let progress = AtomicU64::new(0);
        assert!(save_verified(&b"hello"[..], &target, &release(5, HASH), &progress).is_ok());
        assert_eq!(progress.load(Ordering::Relaxed), 5);
        assert!(save_verified(&b"hellO"[..], &target, &release(5, HASH), &progress).is_err());
        assert!(save_verified(&b"hello!"[..], &target, &release(5, HASH), &progress).is_err());
        assert!(save_verified(&b"hell"[..], &target, &release(5, HASH), &progress).is_err());
    }

    #[test]
    fn the_new_exe_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("PokeSight.exe");
        let new = dir.path().join("PokeSight.exe.new");
        std::fs::write(&exe, "old").unwrap();
        std::fs::write(&new, "new").unwrap();
        replace(&exe, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.path().join("PokeSight.exe.old")).unwrap(), "old");
        assert!(!new.exists());
        // A missing download leaves the installed exe in place.
        assert!(replace(&exe, &new).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
    }
}
