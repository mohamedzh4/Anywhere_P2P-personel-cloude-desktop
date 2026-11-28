//! The relay, for when both networks are strict (a new public port for every
//! destination, random): no direct path exists, so the stream goes through a
//! TURN server on Cloudflare. Used only then; everything else stays direct.
//!
//! Two ways to get relay logins (short-lived; the browser uses them):
//! - "shared": Everywhere's relay (relay/ in the repo, a Cloudflare Worker).
//!   The Cloudflare key stays a secret inside the Worker; it hands out logins
//!   with limits per PC, per address and in total, so nobody can run up the
//!   bill. This PC only knows its address.
//! - "own": the owner's own free Cloudflare TURN key, asked directly. Kept in
//!   config.json on this PC only.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::{json, Value};

use crate::config::Config;

/// The shared relay (see relay/README.md). A config's `relay_url` can point
/// elsewhere.
pub const SHARED_RELAY_URL: &str = "https://everywhere-relay.everywhere-p2p.workers.dev";

/// Logins for the browser, plus what the window shows.
pub struct Relay {
    /// RTCPeerConnection `iceServers` (STUN and TURN with username/credential).
    pub ice: Value,
    /// For the window: "shared relay: 3 of 20 this month", …
    pub note: String,
}

pub fn shared_url(c: &Config) -> &str {
    if c.relay_url.is_empty() {
        SHARED_RELAY_URL
    } else {
        &c.relay_url
    }
}

/// Whether a relay can be asked for, or why not (shown to the owner).
pub fn ready(c: &Config) -> Result<(), String> {
    match c.relay.as_str() {
        "off" => Err("the relay is turned off in the Everywhere window".into()),
        "own" if valid_key_id(&c.cf_turn_key_id) && valid_token(&c.cf_turn_api_token) => Ok(()),
        "own" => Err("your Cloudflare key is not set up yet (Everywhere window, Relay)".into()),
        _ if shared_url(c).starts_with("https://") => Ok(()),
        _ => Err("the shared relay is not available yet; use your own Cloudflare key".into()),
    }
}

/// Ask for relay logins (blocks up to ~10 s).
pub fn fetch(c: &Config) -> Result<Relay, String> {
    ready(c)?;
    if c.relay == "own" {
        own(&c.cf_turn_key_id, &c.cf_turn_api_token)
    } else {
        shared(c)
    }
}

/// Cloudflare's own API, with the owner's key.
pub fn own(key_id: &str, token: &str) -> Result<Relay, String> {
    if !valid_key_id(key_id) || !valid_token(token) {
        return Err("the key ID or API token has unexpected characters".into());
    }
    let url = format!(
        "https://rtc.live.cloudflare.com/v1/turn/keys/{key_id}/credentials/generate-ice-servers"
    );
    let auth = format!("Bearer {token}");
    let (code, body) = https_post(
        &url,
        &[("Authorization", &auth)],
        &json!({ "ttl": 12 * 3600 }).to_string(),
    )?;
    match code {
        200 | 201 => {}
        401 | 403 => return Err("Cloudflare refused the API token".into()),
        404 => return Err("Cloudflare does not know this key ID".into()),
        _ => return Err(format!("Cloudflare answered {code}")),
    }
    let v: Value = serde_json::from_str(&body)
        .map_err(|_| "Cloudflare's answer was not readable".to_string())?;
    Ok(Relay {
        ice: clean_ice(v.get("iceServers"))?,
        note: "your own Cloudflare relay".into(),
    })
}

fn shared(c: &Config) -> Result<Relay, String> {
    let url = format!("{}/ice", shared_url(c).trim_end_matches('/'));
    let body = json!({ "id": c.relay_id, "v": env!("CARGO_PKG_VERSION") }).to_string();
    let (code, body) = https_post(&url, &[], &body)?;
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let message = v
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    match code {
        200 => {}
        429 if !message.is_empty() => return Err(message),
        429 => return Err("the shared relay's limit is reached".into()),
        503 => return Err("the shared relay is switched off for now".into()),
        _ => return Err(format!("the shared relay answered {code}")),
    }
    let note = match (
        v.get("used").and_then(Value::as_u64),
        v.get("limit").and_then(Value::as_u64),
    ) {
        (Some(u), Some(l)) => format!("shared relay: {u} of {l} this month"),
        _ => "shared relay".into(),
    };
    Ok(Relay {
        ice: clean_ice(v.get("iceServers"))?,
        note,
    })
}

fn valid_key_id(s: &str) -> bool {
    (8..=64).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_token(s: &str) -> bool {
    (8..=256).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Keep what a browser accepts: stun/turn/turns addresses, not port 53
/// (browsers block it), with the login when there is one.
pub fn clean_ice(v: Option<&Value>) -> Result<Value, String> {
    let list: Vec<Value> = match v {
        Some(Value::Array(a)) => a.clone(),
        Some(o @ Value::Object(_)) => vec![o.clone()],
        _ => return Err("no relay servers in the answer".into()),
    };
    let mut out = Vec::new();
    for s in list {
        let urls: Vec<String> = match s.get("urls") {
            Some(Value::String(u)) => vec![u.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|u| u.as_str().map(String::from))
                .collect(),
            _ => continue,
        };
        let urls: Vec<String> = urls
            .into_iter()
            .filter(|u| {
                ["stun:", "turn:", "turns:"]
                    .iter()
                    .any(|p| u.starts_with(p))
                    && !port_53(u)
            })
            .collect();
        if urls.is_empty() {
            continue;
        }
        let mut e = json!({ "urls": urls });
        if let (Some(u), Some(p)) = (
            s.get("username").and_then(Value::as_str),
            s.get("credential").and_then(Value::as_str),
        ) {
            e["username"] = json!(u);
            e["credential"] = json!(p);
        }
        out.push(e);
    }
    let has_turn = out.iter().any(|e| {
        e["urls"].as_array().is_some_and(|a| {
            a.iter()
                .any(|u| u.as_str().is_some_and(|u| u.starts_with("turn")))
        })
    });
    if !has_turn {
        return Err("no TURN server in the answer".into());
    }
    Ok(Value::Array(out))
}

fn port_53(url: &str) -> bool {
    url.split('?').next().and_then(|h| h.rsplit(':').next()) == Some("53")
}

/// One HTTPS POST of JSON, answer read to the end (Connection: close).
fn https_post(url: &str, headers: &[(&str, &str)], body: &str) -> Result<(u16, String), String> {
    let rest = url.strip_prefix("https://").ok_or("not an https address")?;
    let (hostport, path) = rest
        .find('/')
        .map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| "bad port")?),
        None => (hostport, 443),
    };
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host}: no address"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("{host}: {e}"))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(8)));
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let mut tls = tls.connect(host, tcp).map_err(|e| format!("{host}: {e}"))?;
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Everywhere/{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        env!("CARGO_PKG_VERSION"),
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    tls.write_all(req.as_bytes())
        .map_err(|e| format!("{host}: {e}"))?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > 1 << 20 {
                    return Err("answer too long".into());
                }
            }
            // Some servers close without a TLS goodbye; what arrived counts.
            Err(_) if !raw.is_empty() => break,
            Err(e) => return Err(format!("{host}: {e}")),
        }
    }
    parse_http(&raw)
}

fn parse_http(raw: &[u8]) -> Result<(u16, String), String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("bad answer")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let body = &raw[split + 4..];
    let code = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or("bad answer")?;
    let chunked = head
        .lines()
        .any(|l| l.starts_with("transfer-encoding:") && l.contains("chunked"));
    let body = if chunked {
        dechunk(body)
    } else {
        body.to_vec()
    };
    Ok((code, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(mut s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = s.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&s[..eol]);
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        let rest = &s[eol + 2..];
        if n == 0 || rest.len() < n {
            break;
        }
        out.extend_from_slice(&rest[..n]);
        s = rest[n..].strip_prefix(b"\r\n").unwrap_or(&rest[n..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_browsers_accept() {
        let v = json!({"iceServers": [
            {"urls": ["stun:stun.cloudflare.com:3478", "stun:stun.cloudflare.com:53"]},
            {"urls": ["turn:turn.cloudflare.com:3478?transport=udp", "turn:turn.cloudflare.com:53?transport=udp",
                      "turns:turn.cloudflare.com:443?transport=tcp", "javascript:alert(1)"],
             "username": "u", "credential": "c"}
        ]});
        let ice = clean_ice(v.get("iceServers")).unwrap();
        assert_eq!(
            ice,
            json!([
                {"urls": ["stun:stun.cloudflare.com:3478"]},
                {"urls": ["turn:turn.cloudflare.com:3478?transport=udp", "turns:turn.cloudflare.com:443?transport=tcp"],
                 "username": "u", "credential": "c"}
            ])
        );
        assert!(
            clean_ice(Some(&json!([{"urls": "stun:x:3478"}]))).is_err(),
            "STUN alone is no relay"
        );
        assert!(clean_ice(None).is_err());
    }

    #[test]
    fn reads_http_answers() {
        let plain = b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\n\r\n{\"a\":1}";
        assert_eq!(parse_http(plain).unwrap(), (201, "{\"a\":1}".into()));
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(parse_http(chunked).unwrap(), (200, "{\"a\":1}".into()));
        assert!(parse_http(b"garbage").is_err());
    }

    #[test]
    fn readiness() {
        let mut c = Config {
            relay: "off".into(),
            ..Config::default()
        };
        assert!(ready(&c).is_err());
        c.relay = "own".into();
        assert!(ready(&c).is_err(), "no key yet");
        c.cf_turn_key_id = "0123456789abcdef0123456789abcdef".into();
        c.cf_turn_api_token = "abcDEF123_-.xyz".into();
        assert!(ready(&c).is_ok());
        c.cf_turn_api_token = "bad token\r\nX: 1".into();
        assert!(ready(&c).is_err(), "no header injection");
        c.relay = "shared".into();
        c.relay_url = "https://relay.example.workers.dev".into();
        assert!(ready(&c).is_ok());
    }
}
