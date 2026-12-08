//! Settings kept on this PC: the PC code, the password and stream options.
//!
//! Stored as JSON in the user's config folder, readable only by this user:
//!   Windows  %APPDATA%\Anywhere\config.json
//!   macOS    ~/Library/Application Support/Anywhere/config.json
//!   Linux    ~/.config/anywhere/config.json

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::pake::random_bytes;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 9 digits. An address, not a secret.
    pub pc_code: String,
    /// The secret. Checked by this PC only, through the PAKE.
    pub password: String,
    pub relays: Vec<String>,
    pub stun_servers: Vec<String>,
    pub width: usize,
    pub height: usize,
    pub fps: u32,
    pub max_bitrate_mbps: f64,
    /// Ask the router for a port per session (UPnP). Off: hole punching only.
    pub upnp: bool,
    /// Local status page, 127.0.0.1 only.
    pub status_port: u16,
    /// "screen" (default on Windows) or "pattern".
    pub source: String,
    /// The web client people open on the laptop (GitHub Pages of the repo).
    pub web_url: String,
    /// When no direct path is certain, a relay can carry the stream too: "off"
    /// (direct only, the default), "own" (your Cloudflare key) or "shared"
    /// (Anywhere's, with limits). Kept across restarts.
    pub relay: String,
    /// The shared relay's address; empty: the one built in (relay::SHARED_RELAY_URL).
    pub relay_url: String,
    /// Random id the shared relay counts this PC's uses by. Not a secret.
    pub relay_id: String,
    /// Your own Cloudflare TURN key (dashboard: Realtime > TURN), for "own".
    pub cf_turn_key_id: String,
    pub cf_turn_api_token: String,
    /// While someone is connected: share the clipboard text both ways.
    /// Off until the owner switches it on in the window.
    pub allow_clipboard: bool,
    /// While someone is connected: files from the browser are saved in
    /// Downloads/Anywhere, and files put in its "Send to browser" folder go
    /// to the browser. Off until the owner switches it on.
    pub allow_files: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pc_code: new_pc_code(),
            password: new_password(),
            relays: crate::nostr::DEFAULT_RELAYS.iter().map(|s| s.to_string()).collect(),
            stun_servers: vec!["stun.l.google.com:19302".into(), "stun.cloudflare.com:3478".into()],
            width: 1920,
            height: 1080,
            fps: 60,
            max_bitrate_mbps: 20.0,
            upnp: true,
            status_port: 47800,
            source: "screen".into(),
            web_url: DEFAULT_WEB_URL.into(),
            relay: "off".into(),
            relay_url: String::new(),
            relay_id: hex::encode(random_bytes::<16>()),
            cf_turn_key_id: String::new(),
            cf_turn_api_token: String::new(),
            allow_clipboard: false,
            allow_files: false,
        }
    }
}

pub const DEFAULT_WEB_URL: &str = "https://mohamedzh4.github.io/Anywhere_P2P-personel-cloude-desktop/";
const OLD_WEB_URL: &str = "https://mohamedzh4.github.io/Everywhere_P2P-personel-cloude-desktop/";

pub fn new_pc_code() -> String {
    let n = u64::from_le_bytes(random_bytes::<8>()) % 1_000_000_000;
    format!("{n:09}")
}

/// 12 characters from an alphabet without look-alikes (no 0/o, 1/l/i),
/// shown as xxxx-xxxx-xxxx. About 59 bits; online guessing is rate-limited.
pub fn new_password() -> String {
    const A: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut out = String::new();
    let mut i = 0;
    while i < 12 {
        let b = random_bytes::<1>()[0];
        // Rejection sampling keeps the choice uniform.
        if (b as usize) < 256 - 256 % A.len() {
            if i > 0 && i % 4 == 0 {
                out.push('-');
            }
            out.push(A[b as usize % A.len()] as char);
            i += 1;
        }
    }
    out
}

/// PC code as shown to people: 482-913-007.
pub fn pretty_code(code: &str) -> String {
    code.as_bytes().chunks(3).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// What the user types may have dashes or spaces.
#[cfg_attr(not(test), allow(dead_code))]
pub fn normalize_code(input: &str) -> String {
    input.chars().filter(|c| c.is_ascii_digit()).collect()
}

pub fn dir() -> PathBuf {
    if let Ok(d) = std::env::var("ANYWHERE_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    {
        if let Ok(a) = std::env::var("APPDATA") {
            return PathBuf::from(a).join("Anywhere");
        }
    }
    let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Anywhere")
    } else {
        std::env::var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|_| home.join(".config")).join("anywhere")
    }
}

pub fn path() -> PathBuf {
    dir().join("config.json")
}

/// The folder versions up to 0.1.6 used, when the app was called Everywhere.
fn old_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        return std::env::var("APPDATA").ok().map(|a| PathBuf::from(a).join("Everywhere"));
    }
    #[allow(unreachable_code)]
    {
        let home = PathBuf::from(std::env::var("HOME").ok()?);
        Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Everywhere")
        } else {
            std::env::var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|_| home.join(".config")).join("everywhere")
        })
    }
}

/// Moves the settings of an Everywhere install over once, so the PC code,
/// password and saved Cloudflare key stay the same after the rename.
fn move_old_settings() {
    if std::env::var_os("ANYWHERE_CONFIG_DIR").is_some() || dir().exists() {
        return;
    }
    if let Some(old) = old_dir().filter(|d| d.join("config.json").exists()) {
        let _ = std::fs::rename(&old, dir());
    }
}

pub fn load_or_create() -> Result<Config, String> {
    move_old_settings();
    let p = path();
    match std::fs::read_to_string(&p) {
        Ok(s) => {
            let mut c: Config =
                serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))?;
            // The website moved when the repository was renamed (Everywhere ->
            // Anywhere); the old address no longer works.
            let moved = c.web_url == OLD_WEB_URL;
            if moved {
                c.web_url = DEFAULT_WEB_URL.into();
            }
            // Settings added in a newer version get their defaults saved, so
            // the random relay id stays the same from now on.
            if moved || !s.contains("\"relay_id\"") {
                save(&c)?;
            }
            Ok(c)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let c = Config::default();
            save(&c)?;
            Ok(c)
        }
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn save(c: &Config) -> Result<(), String> {
    let p = path();
    std::fs::create_dir_all(dir()).map_err(|e| format!("{}: {e}", dir().display()))?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(c).expect("serialize config")).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    // On Windows the file inherits %APPDATA%'s ACL, which is per-user already.
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_and_password_shapes() {
        for _ in 0..200 {
            let c = new_pc_code();
            assert_eq!(c.len(), 9);
            assert!(c.chars().all(|x| x.is_ascii_digit()));
            let p = new_password();
            assert_eq!(p.len(), 14);
            assert_eq!(p.matches('-').count(), 2);
            assert!(!p.contains(['0', 'o', '1', 'l', 'i']));
        }
        assert_eq!(pretty_code("482913007"), "482-913-007");
        assert_eq!(normalize_code(" 482-913 007 "), "482913007");
    }

    #[test]
    fn save_and_load_round_trip() {
        let d = std::env::temp_dir().join(format!("anywhere-test-{}", std::process::id()));
        std::env::set_var("ANYWHERE_CONFIG_DIR", &d);
        let c = load_or_create().unwrap();
        let again = load_or_create().unwrap();
        assert_eq!(c.pc_code, again.pc_code);
        assert_eq!(c.password, again.password);
        let _ = std::fs::remove_dir_all(&d);
        std::env::remove_var("ANYWHERE_CONFIG_DIR");
    }
}
