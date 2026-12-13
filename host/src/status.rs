//! Local status page: http://127.0.0.1:47800 (this PC only).
//!
//! Shows the PC code and password, relay connections, the live session, and
//! wrong-password attempts; buttons to disconnect, unlock and make a new
//! password. Stands in for the tray app until phase 6.
//!
//! Safety: bound to 127.0.0.1. Requests must carry `Host: 127.0.0.1:<port>` or
//! `localhost:<port>` (blocks DNS rebinding) and actions need the header
//! `X-Anywhere: 1`, which a web page from elsewhere cannot send without a
//! CORS preflight that we never approve (blocks cross-site form posts).

use std::sync::{Arc, Mutex};

use serde_json::json;
use tiny_http::{Header, Method, Response, Server};

use crate::config::{self, Config};
use crate::signaling::HostState;

const PAGE: &str = include_str!("../web/status.html");

const ICON: &[u8] = include_bytes!("../../assets/icons/anywhere-64.png");
const FONT: &[u8] = include_bytes!("../../web/vendor/fonts/figtree-latin-wght-normal.woff2");

/// What the window shows about the relay. The API token is never sent back.
fn relay_status(c: &Config, note: &str) -> serde_json::Value {
    let ready = crate::relay::ready(c);
    let key = &c.cf_turn_key_id;
    json!({
        "mode": c.relay,
        "ready": ready.is_ok(),
        "why": ready.err(),
        "note": note,
        "shared_available": crate::relay::shared_url(c).starts_with("https://"),
        "key_id": if key.chars().count() > 6 { format!("{}…", key.chars().take(6).collect::<String>()) } else { key.clone() },
        "has_token": !c.cf_turn_api_token.is_empty(),
    })
}

fn json_body(req: &mut tiny_http::Request) -> Option<serde_json::Value> {
    let mut s = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), 8 * 1024), &mut s)
        .ok()?;
    serde_json::from_str(&s).ok()
}

/// Serve the page on an already bound 127.0.0.1 server.
pub fn run(server: Server, cfg: Arc<Mutex<Config>>, state: Arc<Mutex<HostState>>) {
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let allowed_hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    for mut req in server.incoming_requests() {
        let host_ok = req
            .headers()
            .iter()
            .any(|h| h.field.equiv("Host") && allowed_hosts.iter().any(|a| h.value.as_str() == a));
        let marked = req.headers().iter().any(|h| h.field.equiv("X-Anywhere") && h.value.as_str() == "1");
        let reply = |req: tiny_http::Request, code: u16, ctype: &str, body: String| {
            let _ = req.respond(
                Response::from_string(body)
                    .with_status_code(code)
                    .with_header(Header::from_bytes("Content-Type", ctype).expect("header"))
                    .with_header(Header::from_bytes("Cache-Control", "no-store").expect("header"))
                    .with_header(Header::from_bytes("X-Frame-Options", "DENY").expect("header"))
                    .with_header(Header::from_bytes("Referrer-Policy", "no-referrer").expect("header")),
            );
        };
        if !host_ok {
            reply(req, 403, "text/plain", "forbidden\n".into());
            continue;
        }
        let url = req.url().to_string();
        match (req.method().clone(), url.as_str()) {
            (Method::Get, u) if u == "/" || u.starts_with("/?") => reply(req, 200, "text/html; charset=utf-8", PAGE.into()),
            (Method::Get, "/icon.png") => {
                let _ = req.respond(
                    Response::from_data(ICON)
                        .with_header(Header::from_bytes("Content-Type", "image/png").expect("header"))
                        .with_header(Header::from_bytes("Cache-Control", "max-age=86400").expect("header")),
                );
            }
            (Method::Get, "/figtree.woff2") => {
                let _ = req.respond(
                    Response::from_data(FONT)
                        .with_header(Header::from_bytes("Content-Type", "font/woff2").expect("header"))
                        .with_header(Header::from_bytes("Cache-Control", "max-age=86400").expect("header")),
                );
            }
            (Method::Post, "/api/update") if marked => {
                start_update(&cfg, &state);
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/open-web") if marked => {
                crate::ui::open_in_browser(&cfg.lock().expect("config").web_url.clone());
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Get, "/api/status") if marked => {
                let c = cfg.lock().expect("config").clone();
                let s = state.lock().expect("state");
                let session = s.session.as_ref().map(|h| h.status());
                let body = json!({
                    "pc_code": config::pretty_code(&c.pc_code),
                    "password": c.password,
                    "web_url": c.web_url,
                    "relays_up": s.relays_up,
                    "relays_total": s.relays_total,
                    "network": s.network,
                    "paused": s.paused,
                    "checks": s.checks,
                    "version": env!("CARGO_PKG_VERSION"),
                    "guard": s.guard.snapshot(),
                    "session": session,
                    "events": crate::logbook::recent(),
                    "config_path": config::path().display().to_string(),
                    "relay": relay_status(&c, &s.relay_note),
                    "update": s.update,
                    "share": {
                        "clipboard": c.allow_clipboard,
                        "files": c.allow_files,
                        "folder": crate::transfer::folder().display().to_string(),
                    },
                });
                reply(req, 200, "application/json", body.to_string());
            }
            (Method::Post, "/api/share") if marked => {
                // Clipboard and files can change at any time, even mid-session:
                // switching one off stops it at once.
                let Some(body) = json_body(&mut req) else {
                    reply(req, 400, "text/plain", "bad body\n".into());
                    continue;
                };
                let mut c = cfg.lock().expect("config");
                if let Some(b) = body["clipboard"].as_bool() {
                    c.allow_clipboard = b;
                }
                if let Some(b) = body["files"].as_bool() {
                    c.allow_files = b;
                }
                crate::transfer::set_allowed(c.allow_clipboard, c.allow_files);
                let saved = config::save(&c);
                let (clip, files) = (c.allow_clipboard, c.allow_files);
                drop(c);
                let mut s = state.lock().expect("state");
                s.log(&format!("clipboard {}, files {}", if clip { "on" } else { "off" }, if files { "on" } else { "off" }));
                if let Err(e) = saved {
                    s.log(&format!("could not save the setting: {e}"));
                }
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/open-folder") if marked => {
                crate::transfer::open_folder();
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/disconnect") if marked => {
                let mut s = state.lock().expect("state");
                s.cancel_connecting();
                if let Some(h) = s.session.take() {
                    h.stop();
                    s.log("disconnected from the status page");
                }
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, u) if marked && u.starts_with("/api/open-settings?which=") => {
                crate::permissions::open_settings(&u["/api/open-settings?which=".len()..]);
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/stop-sharing") if marked => {
                let mut s = state.lock().expect("state");
                s.paused = true;
                s.cancel_connecting();
                if let Some(h) = s.session.take() {
                    h.stop();
                }
                s.log("sharing stopped: nobody can connect");
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/start-sharing") if marked => {
                let mut s = state.lock().expect("state");
                s.paused = false;
                s.log("sharing started");
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/relay") if marked => {
                // The connection choice changes only while sharing is off, so
                // nobody is cut off by surprise and every session starts with
                // the choice the window shows.
                if !state.lock().expect("state").paused {
                    reply(req, 409, "text/plain", "stop sharing first\n".into());
                    continue;
                }
                let Some(body) = json_body(&mut req) else {
                    reply(req, 400, "text/plain", "bad body\n".into());
                    continue;
                };
                let current = cfg.lock().expect("config").clone();
                let before = current.relay.clone();
                let mut n = current.clone();
                if let Some(m) = body.get("mode").and_then(|v| v.as_str()) {
                    if ["shared", "own", "off"].contains(&m) {
                        n.relay = m.into();
                    }
                }
                if let Some(k) = body.get("key_id").and_then(|v| v.as_str()) {
                    n.cf_turn_key_id = k.trim().into();
                }
                if let Some(t) = body.get("token").and_then(|v| v.as_str()) {
                    n.cf_turn_api_token = t.trim().into();
                }
                // "My Cloudflare" only with a usable key: otherwise the choice
                // stays what it was.
                if n.relay == "own" {
                    if let Err(e) = crate::relay::ready(&n) {
                        reply(req, 400, "application/json", json!({ "message": e }).to_string());
                        continue;
                    }
                }
                // A new key is kept only once Cloudflare accepts it (one test
                // login); a wrong one is never saved.
                let new_key = n.cf_turn_key_id != current.cf_turn_key_id
                    || n.cf_turn_api_token != current.cf_turn_api_token;
                if new_key && !(n.cf_turn_key_id.is_empty() && n.cf_turn_api_token.is_empty()) {
                    if let Err(e) = crate::relay::own(&n.cf_turn_key_id, &n.cf_turn_api_token) {
                        state.lock().expect("state").relay_note = format!("key not saved ({e})");
                        reply(req, 400, "application/json", json!({ "message": e }).to_string());
                        continue;
                    }
                    let mut s = state.lock().expect("state");
                    s.relay_note = "test passed".into();
                    s.log("Cloudflare key checked and saved");
                }
                let mut c = cfg.lock().expect("config");
                *c = n;
                let saved = config::save(&c);
                let mode = c.relay.clone();
                drop(c);
                if mode != before {
                    state.lock().expect("state").log(format!("relay set to: {mode}"));
                }
                match saved {
                    Ok(()) => reply(req, 200, "application/json", "{}".into()),
                    Err(e) => reply(req, 500, "text/plain", e),
                }
            }
            (Method::Post, "/api/relay-test") if marked => {
                // Asks Cloudflare for one login with the saved key (own key only:
                // the shared relay's uses are counted).
                let c = cfg.lock().expect("config").clone();
                let result = crate::relay::own(&c.cf_turn_key_id, &c.cf_turn_api_token);
                let note = match &result {
                    Ok(_) => "test passed".to_string(),
                    Err(e) => format!("test failed ({e})"),
                };
                state.lock().expect("state").relay_note = note;
                let body = match result {
                    Ok(_) => json!({"ok": true, "message": "Your Cloudflare key works."}),
                    Err(e) => json!({"ok": false, "message": e}),
                };
                reply(req, 200, "application/json", body.to_string());
            }
            (Method::Post, "/api/unlock") if marked => {
                let mut s = state.lock().expect("state");
                s.guard.unlock();
                s.log("unlocked from the status page");
                reply(req, 200, "application/json", "{}".into());
            }
            (Method::Post, "/api/new-password") if marked => {
                let mut c = cfg.lock().expect("config");
                c.password = config::new_password();
                let saved = config::save(&c);
                let mut s = state.lock().expect("state");
                // A new password also ends any session that used the old one.
                s.cancel_connecting();
                if let Some(h) = s.session.take() {
                    h.stop();
                }
                s.guard.unlock();
                s.log("new password made");
                match saved {
                    Ok(()) => reply(req, 200, "application/json", "{}".into()),
                    Err(e) => reply(req, 500, "text/plain", e),
                }
            }
            _ => {
                let mut sink = String::new();
                let _ = std::io::Read::read_to_string(&mut req.as_reader(), &mut sink);
                reply(req, 404, "text/plain", "not found\n".into());
            }
        }
    }
}

/// "Update" in the window: install in place where possible (macOS), else
/// open the release page.
fn start_update(cfg: &Arc<Mutex<Config>>, state: &Arc<Mutex<HostState>>) {
    let info = {
        let mut s = state.lock().expect("state");
        if !s.update.available || ["downloading", "checking", "installing"].contains(&s.update.progress.as_str()) {
            return;
        }
        if !s.update.can_install {
            crate::ui::open_in_browser(&crate::update::release_page());
            return;
        }
        s.update.progress = "downloading".into();
        let msg = format!("updating to {}", s.update.latest);
        s.log(msg);
        s.update.clone()
    };
    #[cfg(target_os = "macos")]
    {
        let (cfg, state) = (cfg.clone(), state.clone());
        std::thread::spawn(move || {
            let step = |p: &str| {
                if let Ok(mut s) = state.lock() {
                    s.update.progress = p.into();
                }
            };
            match crate::update::install(&info, &step) {
                Ok(app) => {
                    let relay = cfg.lock().map(|c| c.relay.clone()).unwrap_or_else(|_| "off".into());
                    let mut s = state.lock().expect("state");
                    if let Err(e) = crate::update::save_resume(&relay, !s.paused) {
                        s.log(format!("could not save the state for after the update: {e}"));
                    }
                    s.cancel_connecting();
                    if let Some(h) = s.session.take() {
                        h.stop();
                    }
                    s.log(format!("updated to {}; restarting", info.latest));
                    drop(s);
                    // Start the new app once this one has let go of its port.
                    let _ = std::process::Command::new("/bin/sh")
                        .arg("-c")
                        .arg("sleep 1; /usr/bin/open -n \"$0\"")
                        .arg(&app)
                        .spawn();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    std::process::exit(0);
                }
                Err(e) => {
                    let mut s = state.lock().expect("state");
                    s.update.progress = format!("failed: {e}");
                    s.log(format!("update failed: {e}"));
                }
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (cfg, info);
    }
}
