//! Clipboard and files between this PC and the browser, on the browser's
//! "ctl" data channel (reliable, ordered). Both are off until the owner
//! allows them in the window, and can be switched off at any time.
//!
//! Text messages are JSON; binary messages are the bytes of the file in
//! progress (one file at a time in each direction).
//!   PC → browser:
//!     {t:"perm", clip, files}           what is allowed (on open and on change)
//!     {t:"clip", text}                  the PC's clipboard changed
//!     {t:"file", id, name, size}, bytes…, {t:"end", id}
//!                                       a file put in "Send to browser"
//!     {t:"abort", id}                   that file stopped (files switched off)
//!     {t:"saved", id, name}             a file from the browser is saved
//!     {t:"deny", id, why}               a file from the browser was refused
//!   browser → PC:
//!     {t:"received", id}                all announced bytes received
//!     {t:"cancel", id}                  browser stopped an upload
//!     {t:"clip", text}                  paste: the browser's clipboard
//!     {t:"file", id, name, size}, bytes…, {t:"end", id}
//!
//! Files from the browser land in Downloads/Anywhere. Files put in
//! Downloads/Anywhere/Send to browser go to the browser, then move to its
//! "Sent" folder so they are not sent twice.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

static ALLOW_CLIP: AtomicBool = AtomicBool::new(false);
static ALLOW_FILES: AtomicBool = AtomicBool::new(false);

/// Longest clipboard text passed either way (bytes).
const MAX_CLIP: usize = 1 << 20;
/// Biggest file sent to a browser (it holds the file in memory).
const MAX_OUT: u64 = 2 << 30;
/// Biggest file accepted from a browser.
const MAX_IN: u64 = 50 << 30;
const CHUNK: usize = 16 * 1024;
/// Keep at most this much queued in the channel, so the picture and
/// input are not stuck behind a file.
const QUEUE: usize = 1 << 20;

pub fn set_allowed(clip: bool, files: bool) {
    ALLOW_CLIP.store(clip, Ordering::Relaxed);
    ALLOW_FILES.store(files, Ordering::Relaxed);
    if files {
        let _ = fs::create_dir_all(outbox());
    }
}

pub fn allowed() -> (bool, bool) {
    (ALLOW_CLIP.load(Ordering::Relaxed), ALLOW_FILES.load(Ordering::Relaxed))
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Where files from the browser are saved.
pub fn folder() -> PathBuf {
    home().join("Downloads").join("Anywhere")
}

/// Files put here go to the browser.
pub fn outbox() -> PathBuf {
    folder().join("Send to browser")
}

/// Show the Anywhere folder in the file manager.
pub fn open_folder() {
    let dir = folder();
    let _ = fs::create_dir_all(outbox());
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(&dir).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&dir).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&dir).spawn();
    if let Err(e) = r {
        crate::say!("could not open {}: {e}", dir.display());
    }
}

/// A file name from the browser, made safe: no folders, no hidden or
/// device names, nothing that is not a plain name on every system.
pub fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .take(200)
        .collect();
    s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4);
    if s.is_empty() || reserved {
        s = format!("file {s}").trim().to_string();
    }
    s
}

/// `name`, or `name (2)`… when a file of that name is already there.
fn unique(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..10_000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .unwrap_or(p)
}

struct Incoming {
    id: u64,
    name: String,
    size: u64,
    got: u64,
    part: PathBuf,
    file: Option<File>,
}

struct Outgoing {
    id: u64,
    path: PathBuf,
    file: File,
    size: u64,
    sent: u64,
    /// A chunk read but not yet accepted by the channel.
    held: Option<Vec<u8>>,
    modified: SystemTime,
    awaiting_ack: Option<Instant>,
}

pub struct Transfer {
    clip: Option<arboard::Clipboard>,
    clip_failed: bool,
    last_clip: Option<String>,
    /// The clipboard was read once this session (what was there is not sent).
    primed: bool,
    next_poll: Instant,
    sent_perm: Option<(bool, bool)>,
    incoming: Option<Incoming>,
    /// Bytes of a refused file to drop until its "end".
    skipping: bool,
    outgoing: Option<Outgoing>,
    next_scan: Instant,
    seen: HashMap<PathBuf, (u64, SystemTime)>,
    too_big: HashSet<PathBuf>,
    deferred: HashMap<PathBuf, (u64, SystemTime)>,
    next_id: u64,
    out: Vec<(bool, Vec<u8>)>,
}

impl Transfer {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            clip: None,
            clip_failed: false,
            last_clip: None,
            primed: false,
            next_poll: now,
            sent_perm: None,
            incoming: None,
            skipping: false,
            outgoing: None,
            next_scan: now,
            seen: HashMap::new(),
            too_big: HashSet::new(),
            deferred: HashMap::new(),
            next_id: 1,
            out: Vec::new(),
        }
    }

    fn text(&mut self, v: Value) {
        self.out.push((false, v.to_string().into_bytes()));
    }

    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clip.is_none() && !self.clip_failed {
            match arboard::Clipboard::new() {
                Ok(c) => self.clip = Some(c),
                Err(e) => {
                    self.clip_failed = true;
                    crate::say!("clipboard not available: {e}");
                }
            }
        }
        self.clip.as_mut()
    }

    /// A message from the browser.
    pub fn on_message(&mut self, binary: bool, data: &[u8]) {
        if binary {
            return self.on_bytes(data);
        }
        let Ok(v) = serde_json::from_slice::<Value>(data) else { return };
        let id = v["id"].as_u64().unwrap_or(0);
        match v["t"].as_str().unwrap_or("") {
            "cancel" => {
                if self.incoming.as_ref().is_some_and(|f| f.id == id) {
                    self.drop_incoming();
                }
            }
            "received" => {
                if self.outgoing.as_ref().is_some_and(|o| o.id == id && o.awaiting_ack.is_some()) {
                    let o = self.outgoing.take().expect("acknowledged");
                    let name = o.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let mark = (o.size, o.modified);
                    drop(o.file);
                    let sent = o.path.with_file_name("Sent");
                    let result = fs::metadata(&o.path).and_then(|meta| {
                        if (meta.len(), meta.modified()?) != mark {
                            return Err(std::io::Error::other("file changed during transfer"));
                        }
                        fs::create_dir_all(&sent)?;
                        fs::rename(&o.path, unique(&sent, &name))
                    });
                    match result {
                        Ok(()) => crate::say!("browser received {name} ({} KB)", o.size / 1024),
                        Err(e) => {
                            self.deferred.insert(o.path, mark);
                            crate::say!("browser received {name}, could not archive: {e}");
                        }
                    }
                }
            }
            "clip" => {
                let Some(text) = v["text"].as_str() else { return };
                if !allowed().0 || text.len() > MAX_CLIP {
                    return;
                }
                let text = text.to_string();
                if let Some(c) = self.clipboard() {
                    if c.set_text(text.clone()).is_ok() {
                        self.last_clip = Some(text);
                    }
                }
            }
            "file" => {
                self.drop_incoming();
                let name = safe_name(v["name"].as_str().unwrap_or(""));
                let size = v["size"].as_u64().unwrap_or(u64::MAX);
                if !allowed().1 {
                    self.skipping = true;
                    return self.text(json!({"t": "deny", "id": id, "why": "Files are switched off on the PC."}));
                }
                if size > MAX_IN {
                    self.skipping = true;
                    return self.text(json!({"t": "deny", "id": id, "why": "The file is too big."}));
                }
                let dir = folder();
                let part = dir.join(format!(".{name}.{id}.part"));
                match fs::create_dir_all(&dir).and_then(|_| File::create(&part)) {
                    Ok(f) => {
                        self.skipping = false;
                        self.incoming = Some(Incoming { id, name, size, got: 0, part, file: Some(f) });
                    }
                    Err(e) => {
                        self.skipping = true;
                        self.text(json!({"t": "deny", "id": id, "why": format!("The PC could not save it: {e}")}));
                    }
                }
            }
            "end" => {
                if self.skipping {
                    self.skipping = false;
                    return;
                }
                let Some(mut inc) = self.incoming.take() else { return };
                let file = inc.file.take();
                let ok = allowed().1 && inc.id == id && inc.got == inc.size && file.is_some_and(|mut f| f.flush().is_ok());
                if !ok {
                    let _ = fs::remove_file(&inc.part);
                    return self.text(json!({"t": "deny", "id": inc.id, "why": "The file arrived incomplete."}));
                }
                let dest = unique(&folder(), &inc.name);
                match fs::rename(&inc.part, &dest) {
                    Ok(()) => {
                        let shown = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        crate::say!("received a file from the browser: {} ({} KB) in {}", shown, inc.size / 1024, folder().display());
                        self.text(json!({"t": "saved", "id": inc.id, "name": shown}));
                    }
                    Err(e) => {
                        let _ = fs::remove_file(&inc.part);
                        self.text(json!({"t": "deny", "id": inc.id, "why": format!("The PC could not save it: {e}")}));
                    }
                }
            }
            _ => {}
        }
    }

    fn on_bytes(&mut self, data: &[u8]) {
        if self.skipping {
            return;
        }
        if !allowed().1 {
            if let Some(inc) = &self.incoming {
                let id = inc.id;
                self.drop_incoming();
                self.skipping = true;
                self.text(json!({"t": "deny", "id": id, "why": "Files were switched off on the PC."}));
            }
            return;
        }
        let Some(inc) = self.incoming.as_mut() else { return };
        inc.got += data.len() as u64;
        let ok = inc.got <= inc.size && inc.file.as_mut().is_some_and(|f| f.write_all(data).is_ok());
        if !ok {
            let id = inc.id;
            self.drop_incoming();
            self.skipping = true;
            self.text(json!({"t": "deny", "id": id, "why": "The PC could not save it (disk full?)."}));
        }
    }

    fn drop_incoming(&mut self) {
        if let Some(mut inc) = self.incoming.take() {
            inc.file.take();
            let _ = fs::remove_file(&inc.part);
        }
    }

    /// Called often by the session loop. `buffered`: bytes waiting in the
    /// channel. `send` writes one message; false when it could not.
    pub fn pump(&mut self, buffered: usize, mut send: impl FnMut(bool, &[u8]) -> bool) {
        let now = Instant::now();
        let (clip_ok, files_ok) = allowed();
        if self.sent_perm != Some((clip_ok, files_ok)) {
            if !clip_ok {
                self.out.retain(|(_, data)| !serde_json::from_slice::<Value>(data).is_ok_and(|v| v["t"] == "clip"));
                self.primed = false;
                self.last_clip = None;
            }
            if !files_ok {
                self.drop_incoming();
            }
            self.sent_perm = Some((clip_ok, files_ok));
            self.text(json!({"t": "perm", "clip": clip_ok, "files": files_ok}));
        }

        // The PC's clipboard: only changes are sent, and only while allowed.
        if now >= self.next_poll {
            self.next_poll = now + Duration::from_millis(500);
            if clip_ok {
                let current = self.clipboard().and_then(|c| c.get_text().ok());
                if !self.primed {
                    // What was copied before the browser came is not sent.
                    self.primed = true;
                    self.last_clip = current;
                } else if let Some(t) = current {
                    if self.last_clip.as_ref() != Some(&t) {
                        self.last_clip = Some(t.clone());
                        if !t.is_empty() && t.len() <= MAX_CLIP {
                            self.text(json!({"t": "clip", "text": t}));
                        }
                    }
                }
            } else {
                self.primed = false;
                self.last_clip = None;
            }
        }

        if self.outgoing.is_some() && !files_ok {
            let o = self.outgoing.take().expect("outgoing");
            self.text(json!({"t": "abort", "id": o.id}));
        }
        if self.outgoing.is_none() && files_ok && now >= self.next_scan {
            self.next_scan = now + Duration::from_secs(1);
            self.scan();
        }

        let mut budget = QUEUE.saturating_sub(buffered);
        // Messages go in order; one the channel refuses waits for the next call.
        while let Some((bin, m)) = self.out.first() {
            if !send(*bin, m) {
                return;
            }
            budget = budget.saturating_sub(m.len());
            self.out.remove(0);
        }
        self.send_file(budget, send);
    }

    fn send_file(&mut self, mut budget: usize, mut send: impl FnMut(bool, &[u8]) -> bool) {
        let now = Instant::now();
        if self.outgoing.as_ref().and_then(|o| o.awaiting_ack).is_some_and(|t| t.elapsed() >= Duration::from_secs(60)) {
            let o = self.outgoing.take().expect("waiting for receipt");
            self.deferred.insert(o.path, (o.size, o.modified));
            crate::say!("no browser receipt after 60 seconds, file kept for the next session");
        }
        if let Some(o) = self.outgoing.as_mut() {
            while budget >= CHUNK && (o.held.is_some() || o.sent < o.size) {
                let chunk = match o.held.take() {
                    Some(c) => c,
                    None => {
                        let mut buf = vec![0u8; (o.size - o.sent).min(CHUNK as u64) as usize];
                        match o.file.read(&mut buf) {
                            Ok(0) | Err(_) => {
                                let failed = self.outgoing.take().expect("reading file");
                                self.deferred.insert(failed.path, (failed.size, failed.modified));
                                self.text(json!({"t":"abort", "id":failed.id, "why":"File could not be read completely"}));
                                crate::say!("file read interrupted, original kept for the next session");
                                return;
                            }
                            Ok(n) => {
                                buf.truncate(n);
                                o.sent += n as u64;
                                buf
                            }
                        }
                    }
                };
                if !send(true, &chunk) {
                    o.held = Some(chunk);
                    break;
                }
                budget -= chunk.len();
            }
            if o.held.is_none() && o.sent == o.size && o.awaiting_ack.is_none()
                && send(false, json!({"t": "end", "id": o.id}).to_string().as_bytes())
            {
                o.awaiting_ack = Some(now);
            }
        }
    }

    /// Start sending the first file in "Send to browser" that has stopped
    /// changing (same size and time as one second ago).
    fn scan(&mut self) {
        let Ok(dir) = fs::read_dir(outbox()) else { return };
        let mut now_seen = HashMap::new();
        let mut pick = None;
        for e in dir.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            let busy = [".part", ".crdownload", ".tmp", ".download"].iter().any(|x| name.ends_with(x));
            if !meta.is_file() || name.starts_with('.') || busy || name == "desktop.ini" {
                continue;
            }
            let mark = (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            if pick.is_none() && self.deferred.get(&path) != Some(&mark) && self.seen.get(&path) == Some(&mark) {
                if mark.0 > MAX_OUT {
                    if self.too_big.insert(path.clone()) {
                        crate::say!("not sent to the browser (over 2 GB): {name}");
                    }
                } else {
                    pick = Some((path.clone(), name, mark));
                }
            }
            now_seen.insert(path, mark);
        }
        self.seen = now_seen;
        let Some((path, name, (size, modified))) = pick else { return };
        let Ok(file) = File::open(&path) else { return };
        let id = self.next_id;
        self.next_id += 1;
        self.text(json!({"t": "file", "id": id, "name": name, "size": size}));
        self.outgoing = Some(Outgoing { id, path, file, size, sent: 0, held: None, modified, awaiting_ack: None });
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.drop_incoming();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_only_after_matching_receipt() {
        let dir = std::env::temp_dir().join(format!("anywhere-ack-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("example.txt");
        fs::write(&path, b"abc").unwrap();
        let outgoing = |size| Outgoing {
            id: 7, path: path.clone(), file: File::open(&path).unwrap(), size, sent: 0,
            held: None, modified: fs::metadata(&path).unwrap().modified().unwrap(), awaiting_ack: None,
        };
        let mut transfer = Transfer::new();
        transfer.outgoing = Some(outgoing(4));
        transfer.send_file(QUEUE, |binary, _| {
            assert!(binary, "short read must not send end");
            true
        });
        assert!(transfer.outgoing.is_none());
        assert!(path.exists());
        transfer.outgoing = Some(outgoing(3));
        transfer.send_file(QUEUE, |_, _| true);
        transfer.on_message(false, br#"{"t":"received","id":6}"#);
        assert!(path.exists());
        transfer.on_message(false, br#"{"t":"received","id":7}"#);
        assert_eq!(fs::read(dir.join("Sent/example.txt")).unwrap(), b"abc");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Windows\\system.ini"), "system.ini");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("a<b>:c?.txt"), "abc.txt");
        assert_eq!(safe_name("CON.txt"), "file CON.txt");
        assert_eq!(safe_name("com1"), "file com1");
        assert_eq!(safe_name("..."), "file");
        assert_eq!(safe_name("photo.jpg"), "photo.jpg");
        assert_eq!(safe_name("trailing. "), "trailing");
    }

    #[test]
    fn names_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("anywhere-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), b"x").unwrap();
        assert_eq!(unique(&dir, "a.txt"), dir.join("a (2).txt"));
        assert_eq!(unique(&dir, "b.txt"), dir.join("b.txt"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
