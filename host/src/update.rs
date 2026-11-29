//! Updates. Anywhere looks for a newer GitHub release at start and every few
//! hours; the window then offers it.
//!
//! On a Mac, "Update" installs it in place: download (curl, so the file gets
//! no quarantine flag and no "Open Anyway" prompt), check that the new app is
//! signed by the same certificate as this one, swap the two bundles, restart.
//! macOS ties Screen Recording and Accessibility to that certificate, so the
//! new version keeps them. The restarted app shares again and keeps the relay
//! choice (resume file below), so an update can be done from far away.
//!
//! Elsewhere (or when the Mac app cannot replace itself) "Update" opens the
//! release page.

use serde::Serialize;
use serde_json::Value;
use std::process::Command;

pub const REPO: &str = "mohamedzh4/Everywhere_P2P-personel-cloude-desktop";

#[derive(Clone, Debug, Default, Serialize)]
pub struct Info {
    /// Newest released version ("0.1.5"); empty until checked.
    pub latest: String,
    pub available: bool,
    /// "Update" installs it here; otherwise it opens the release page.
    pub can_install: bool,
    /// Why it cannot install here (shown in the window).
    pub why: String,
    /// "", "downloading", "checking", "installing" or "failed: …".
    pub progress: String,
    #[serde(skip)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub zip_url: String,
}

pub fn release_page() -> String {
    format!("https://github.com/{REPO}/releases/latest")
}

/// Asks GitHub for the latest release.
pub fn check() -> Result<Info, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let out = Command::new(curl())
        .args(["-fsSL", "-m", "20", "-H", "Accept: application/vnd.github+json", &url])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err("GitHub did not answer".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "bad answer from GitHub")?;
    let latest = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    let zip_url = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with("-macos-arm64.zip")))
        .and_then(|a| a["browser_download_url"].as_str())
        .unwrap_or("")
        .to_string();
    let available = newer(&latest, env!("CARGO_PKG_VERSION"));
    #[cfg(target_os = "macos")]
    let blocker = if zip_url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        mac::blocker()
    } else {
        Some("this release has no Mac download".to_string())
    };
    #[cfg(not(target_os = "macos"))]
    let blocker: Option<String> = Some(String::new());
    Ok(Info {
        latest,
        available,
        can_install: blocker.is_none(),
        why: blocker.unwrap_or_default(),
        progress: String::new(),
        zip_url,
    })
}

fn curl() -> &'static str {
    if cfg!(target_os = "macos") {
        "/usr/bin/curl"
    } else {
        "curl"
    }
}

/// "0.1.10" is newer than "0.1.9".
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u64>> { s.split('.').map(|p| p.parse().ok()).collect() };
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

// ---- after the restart: share again, keep the relay choice ----

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Resume {
    pub relay: String,
    pub sharing: bool,
    pub at: u64,
}

fn resume_path() -> std::path::PathBuf {
    crate::config::dir().join("resume-after-update.json")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn save_resume(relay: &str, sharing: bool) -> Result<(), String> {
    let r = Resume { relay: relay.into(), sharing, at: now() };
    std::fs::write(resume_path(), serde_json::to_vec(&r).unwrap_or_default()).map_err(|e| e.to_string())
}

/// The state saved just before an update restart (used once, and only if
/// recent: a leftover file must not switch sharing on days later).
pub fn take_resume() -> Option<Resume> {
    let p = resume_path();
    let r: Option<Resume> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let _ = std::fs::remove_file(&p);
    r.filter(|r| now().saturating_sub(r.at) < 300)
}

#[cfg(target_os = "macos")]
pub use mac::install;

#[cfg(target_os = "macos")]
mod mac {
    use super::Info;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// This app's bundle (…/Anywhere.app).
    fn bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let app = exe.parent()?.parent()?.parent()?.to_path_buf();
        (app.extension().is_some_and(|e| e == "app")).then_some(app)
    }

    /// This app's code requirement, when it is signed with a certificate
    /// (not ad-hoc): the new version must meet the same one.
    fn requirement(app: &Path) -> Option<String> {
        let out = Command::new("/usr/bin/codesign").args(["-d", "-r-"]).arg(app).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        let req = text.lines().find_map(|l| l.trim().strip_prefix("designated => "))?.to_string();
        req.contains("certificate leaf").then_some(req)
    }

    pub fn blocker() -> Option<String> {
        let Some(app) = bundle() else {
            return Some("not running as Anywhere.app".into());
        };
        if app.to_string_lossy().contains("/AppTranslocation/") {
            return Some("move Anywhere to Applications first".into());
        }
        if requirement(&app).is_none() {
            return Some("this version cannot update itself; download the new one once by hand".into());
        }
        let dir = app.parent()?;
        let probe = dir.join(".anywhere-write-test");
        if std::fs::create_dir(&probe).is_err() {
            return Some(format!("cannot write to {}", dir.display()));
        }
        let _ = std::fs::remove_dir(&probe);
        None
    }

    fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
        let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            Err(format!("{}: {}", cmd.rsplit('/').next().unwrap_or(cmd), err.lines().last().unwrap_or("failed").trim()))
        }
    }

    /// Downloads, checks and swaps in the new app; returns its path.
    /// `step` reports progress to the window.
    pub fn install(info: &Info, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
        if let Some(why) = blocker() {
            return Err(why);
        }
        let app = bundle().ok_or("not running as Anywhere.app")?;
        let req = requirement(&app).ok_or("not signed with a certificate")?;
        // Next to the app, so the final swap is a rename on the same disk.
        let work = app.parent().ok_or("no folder")?.join(format!(".anywhere-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir(&work).map_err(|e| e.to_string())?;
        let result = (|| {
            let zip = work.join("update.zip");
            let unpacked = work.join("new");
            step("downloading");
            run(
                "/usr/bin/curl",
                &["-fsSL", "-m", "900", "--max-filesize", "400000000", "-o", &zip.to_string_lossy(), &info.zip_url],
            )?;
            step("checking");
            run("/usr/bin/ditto", &["-x", "-k", &zip.to_string_lossy(), &unpacked.to_string_lossy()])?;
            let new = unpacked.join("Anywhere.app");
            if !new.is_dir() {
                return Err("the download has no Anywhere.app".into());
            }
            // Installed as Anywhere.app, also when the old one was still
            // called Everywhere.app (same app id and certificate).
            let target = app.with_file_name("Anywhere.app");
            if target != app && target.exists() {
                return Err(format!("{} is in the way", target.display()));
            }
            // Same certificate and app id as this one, and intact.
            run(
                "/usr/bin/codesign",
                &["--verify", "--deep", "--strict", "-R", &format!("={req}"), &new.to_string_lossy()],
            )
            .map_err(|e| format!("the download is not signed like this app ({e})"))?;
            step("installing");
            let old = work.join("old.app");
            std::fs::rename(&app, &old).map_err(|e| format!("cannot move the old app: {e}"))?;
            if let Err(e) = std::fs::rename(&new, &target) {
                let _ = std::fs::rename(&old, &app);
                return Err(format!("cannot put the new app in place: {e}"));
            }
            Ok(target)
        })();
        let _ = std::fs::remove_dir_all(&work);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.1.5", "0.1.4"));
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("1.0.0", "0.9.9"));
        assert!(!newer("0.1.4", "0.1.4"));
        assert!(!newer("0.1.3", "0.1.4"));
        assert!(!newer("", "0.1.4"));
        assert!(!newer("0.1.x", "0.1.4"));
    }
}
