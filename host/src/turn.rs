//! This PC's own relay address (a TURN client, RFC 8656), reached over TLS on
//! port 443 (or plain TCP when TLS is refused).
//!
//! Why: the browser's relay alone is not enough when this PC's network blocks
//! UDP (common on school and office lines) or shows the relay a different
//! public address than it showed STUN. With its own relay address the PC
//! only needs an outgoing connection that looks like ordinary web traffic.
//!
//! What it does: log in with the relay credentials the PC fetched for the
//! session, get a relay address (offered to the browser as a "relay"
//! candidate), let the browser's addresses send to it, and carry packets both
//! ways as Send / Data indications. Refreshed every 4 minutes; released when
//! the session ends.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use md5::{Digest, Md5};
use serde_json::Value;
use sha1::Sha1;

const MAGIC: u32 = 0x2112_A442;
const ALLOCATE: u16 = 0x0003;
const REFRESH: u16 = 0x0004;
const CREATE_PERMISSION: u16 = 0x0008;
const SEND_INDICATION: u16 = 0x0016;
const DATA_INDICATION: u16 = 0x0017;
const SUCCESS: u16 = 0x0100;
const ERROR: u16 = 0x0110;

const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_LIFETIME: u16 = 0x000D;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;

/// One way to reach the relay server, from the relay login.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    username: String,
    credential: String,
}

/// The TCP and TLS servers in a relay login (`iceServers`), TLS first.
pub fn servers(ice: &Value) -> Vec<Server> {
    let mut out = Vec::new();
    for s in ice.as_array().into_iter().flatten() {
        let (Some(user), Some(cred)) = (s["username"].as_str(), s["credential"].as_str()) else { continue };
        let urls: Vec<&str> = match &s["urls"] {
            Value::String(u) => vec![u.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => continue,
        };
        for url in urls {
            let (tls, rest) = if let Some(r) = url.strip_prefix("turns:") {
                (true, r)
            } else if let Some(r) = url.strip_prefix("turn:") {
                (false, r)
            } else {
                continue;
            };
            let (hostport, query) = rest.split_once('?').unwrap_or((rest, ""));
            if !tls && !query.contains("transport=tcp") {
                continue; // UDP: the PC's own network may block it; that is the point.
            }
            let (host, port) = match hostport.rsplit_once(':') {
                Some((h, p)) => (h, p.parse().unwrap_or(if tls { 443 } else { 3478 })),
                None => (hostport, if tls { 443 } else { 3478 }),
            };
            let srv = Server { host: host.into(), port, tls, username: user.into(), credential: cred.into() };
            if !out.contains(&srv) {
                out.push(srv);
            }
        }
    }
    out.sort_by_key(|s| (!s.tls, s.port != 443));
    out
}

enum Conn {
    Plain(TcpStream),
    Tls(native_tls::TlsStream<TcpStream>),
}

impl Conn {
    fn tcp(&self) -> &TcpStream {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(s) => s.get_ref(),
        }
    }
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(s) => s.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

fn connect(s: &Server) -> Result<Conn, String> {
    let addr = (s.host.as_str(), s.port)
        .to_socket_addrs()
        .map_err(|e| format!("{}: {e}", s.host))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| format!("{}: no IPv4 address", s.host))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(|e| format!("{addr}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
    if !s.tls {
        return Ok(Conn::Plain(tcp));
    }
    let tls = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    tls.connect(&s.host, tcp).map(Conn::Tls).map_err(|e| format!("{}: TLS: {e}", s.host))
}

// ---- STUN/TURN messages ----

struct Msg {
    kind: u16,
    tid: [u8; 12],
    attrs: Vec<(u16, Vec<u8>)>,
}

impl Msg {
    fn attr(&self, t: u16) -> Option<&[u8]> {
        self.attrs.iter().find(|(k, _)| *k == t).map(|(_, v)| v.as_slice())
    }
    fn error_code(&self) -> Option<u16> {
        let v = self.attr(ATTR_ERROR_CODE)?;
        (v.len() >= 4).then(|| (v[2] & 7) as u16 * 100 + v[3] as u16)
    }
}

fn tid() -> [u8; 12] {
    let mut t = [0u8; 12];
    let _ = getrandom::fill(&mut t);
    t
}

/// A message; with `key`, ends with MESSAGE-INTEGRITY over everything before it.
fn encode(kind: u16, tid: &[u8; 12], attrs: &[(u16, &[u8])], key: Option<&[u8]>) -> Vec<u8> {
    let mut body = Vec::new();
    for (t, v) in attrs {
        body.extend_from_slice(&t.to_be_bytes());
        body.extend_from_slice(&(v.len() as u16).to_be_bytes());
        body.extend_from_slice(v);
        while body.len() % 4 != 0 {
            body.push(0);
        }
    }
    let len = body.len() + if key.is_some() { 24 } else { 0 };
    let mut m = Vec::with_capacity(20 + len);
    m.extend_from_slice(&kind.to_be_bytes());
    m.extend_from_slice(&(len as u16).to_be_bytes());
    m.extend_from_slice(&MAGIC.to_be_bytes());
    m.extend_from_slice(tid);
    m.extend_from_slice(&body);
    if let Some(k) = key {
        let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(k).expect("any key length");
        mac.update(&m);
        m.extend_from_slice(&ATTR_MESSAGE_INTEGRITY.to_be_bytes());
        m.extend_from_slice(&20u16.to_be_bytes());
        m.extend_from_slice(&mac.finalize().into_bytes());
    }
    m
}

fn decode(m: &[u8]) -> Option<Msg> {
    if m.len() < 20 || m[0] & 0xC0 != 0 || u32::from_be_bytes(m[4..8].try_into().ok()?) != MAGIC {
        return None;
    }
    let kind = u16::from_be_bytes([m[0], m[1]]);
    let len = u16::from_be_bytes([m[2], m[3]]) as usize;
    let body = m.get(20..20 + len)?;
    let mut attrs = Vec::new();
    let mut i = 0;
    while i + 4 <= body.len() {
        let t = u16::from_be_bytes([body[i], body[i + 1]]);
        let l = u16::from_be_bytes([body[i + 2], body[i + 3]]) as usize;
        let v = body.get(i + 4..i + 4 + l)?;
        attrs.push((t, v.to_vec()));
        i += 4 + (l + 3) / 4 * 4;
    }
    Some(Msg { kind, tid: m[8..20].try_into().ok()?, attrs })
}

fn xor_addr(a: SocketAddr) -> Vec<u8> {
    let mut v = vec![0, 1];
    v.extend_from_slice(&(a.port() ^ (MAGIC >> 16) as u16).to_be_bytes());
    let ip = match a.ip() {
        IpAddr::V4(ip) => u32::from(ip) ^ MAGIC,
        IpAddr::V6(_) => 0,
    };
    v.extend_from_slice(&ip.to_be_bytes());
    v
}

fn unxor_addr(v: &[u8]) -> Option<SocketAddr> {
    if v.len() < 8 || v[1] != 1 {
        return None;
    }
    let port = u16::from_be_bytes([v[2], v[3]]) ^ (MAGIC >> 16) as u16;
    let ip = u32::from_be_bytes(v[4..8].try_into().ok()?) ^ MAGIC;
    Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip)), port))
}

/// Splits whole frames off the front of `buf` (STUN messages, or ChannelData
/// frames, which are skipped).
fn next_frame(buf: &mut Vec<u8>) -> Option<Vec<u8>> {
    loop {
        if buf.len() < 4 {
            return None;
        }
        let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        let (total, stun) = match buf[0] >> 6 {
            0 => (20 + len, true),
            1 => (4 + (len + 3) / 4 * 4, false),
            _ => {
                buf.clear(); // out of step: start over
                return None;
            }
        };
        if buf.len() < total {
            return None;
        }
        let frame: Vec<u8> = buf.drain(..total).collect();
        if stun {
            return Some(frame);
        }
    }
}

/// Sends a request and waits for its answer (only during the login).
fn ask(conn: &mut Conn, buf: &mut Vec<u8>, req: &[u8], tid: &[u8; 12]) -> Result<Msg, String> {
    conn.write_all(req).map_err(|e| format!("send: {e}"))?;
    let until = Instant::now() + Duration::from_secs(5);
    let mut chunk = [0u8; 4096];
    loop {
        while let Some(f) = next_frame(buf) {
            if let Some(m) = decode(&f) {
                if &m.tid == tid {
                    return Ok(m);
                }
            }
        }
        if Instant::now() > until {
            return Err("no answer from the relay".into());
        }
        match conn.read(&mut chunk) {
            Ok(0) => return Err("the relay closed the connection".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(format!("read: {e}")),
        }
    }
}

struct Auth {
    username: Vec<u8>,
    realm: Vec<u8>,
    nonce: Vec<u8>,
    key: Vec<u8>,
}

impl Auth {
    fn request(&self, kind: u16, tid: &[u8; 12], extra: &[(u16, &[u8])]) -> Vec<u8> {
        let mut attrs: Vec<(u16, &[u8])> = extra.to_vec();
        attrs.push((ATTR_USERNAME, &self.username));
        attrs.push((ATTR_REALM, &self.realm));
        attrs.push((ATTR_NONCE, &self.nonce));
        encode(kind, tid, &attrs, Some(&self.key))
    }
}

enum Out {
    Send(SocketAddr, Vec<u8>),
}

/// A live relay address for this session.
pub struct Turn {
    pub relay: SocketAddr,
    /// "TLS 443" or "TCP 80", for the log.
    pub via: String,
    out: Sender<Out>,
    stop: Arc<AtomicBool>,
}

impl Turn {
    /// Sends `data` from the relay address to `to`.
    pub fn send(&self, to: SocketAddr, data: &[u8]) {
        let _ = self.out.send(Out::Send(to, data.to_vec()));
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Logs in to the first relay server that answers, lets `peers` send to the
/// relay address, and starts carrying packets. `deliver(data, from)` gets
/// what arrives.
pub fn allocate(
    ice: &Value,
    peers: &[IpAddr],
    deliver: impl Fn(Vec<u8>, SocketAddr) -> bool + Send + 'static,
) -> Result<Turn, String> {
    let list = servers(ice);
    if list.is_empty() {
        return Err("the relay login has no TCP or TLS server".into());
    }
    let mut last = String::new();
    for s in &list {
        match login(s) {
            Ok((conn, buf, auth, relay)) => {
                let (out, rx) = mpsc::channel();
                let stop = Arc::new(AtomicBool::new(false));
                let via = format!("{} {}", if s.tls { "TLS" } else { "TCP" }, s.port);
                let peers: Vec<IpAddr> = peers.iter().copied().filter(IpAddr::is_ipv4).collect();
                let st = stop.clone();
                thread::Builder::new()
                    .name("turn".into())
                    .spawn(move || run(conn, buf, auth, peers, rx, st, deliver))
                    .map_err(|e| e.to_string())?;
                return Ok(Turn { relay, via, out, stop });
            }
            Err(e) => last = format!("{}:{} ({}): {e}", s.host, s.port, if s.tls { "TLS" } else { "TCP" }),
        }
    }
    Err(last)
}

fn login(s: &Server) -> Result<(Conn, Vec<u8>, Auth, SocketAddr), String> {
    let mut conn = connect(s)?;
    let mut buf = Vec::new();
    let udp = [17u8, 0, 0, 0];
    let t = tid();
    let first = ask(&mut conn, &mut buf, &encode(ALLOCATE, &t, &[(ATTR_REQUESTED_TRANSPORT, &udp)], None), &t)?;
    let (realm, nonce) = match (first.attr(ATTR_REALM), first.attr(ATTR_NONCE)) {
        (Some(r), Some(n)) => (r.to_vec(), n.to_vec()),
        _ => return Err(format!("unexpected first answer (error {:?})", first.error_code())),
    };
    let key = Md5::digest(format!("{}:{}:{}", s.username, String::from_utf8_lossy(&realm), s.credential).as_bytes()).to_vec();
    let mut auth = Auth { username: s.username.as_bytes().to_vec(), realm, nonce, key };
    for _ in 0..2 {
        let t = tid();
        let m = ask(&mut conn, &mut buf, &auth.request(ALLOCATE, &t, &[(ATTR_REQUESTED_TRANSPORT, &udp)]), &t)?;
        if m.kind == ALLOCATE | SUCCESS {
            let relay = m.attr(ATTR_XOR_RELAYED_ADDRESS).and_then(unxor_addr).ok_or("no relay address in the answer")?;
            let _ = conn.tcp().set_read_timeout(Some(Duration::from_millis(2)));
            return Ok((conn, buf, auth, relay));
        }
        match (m.error_code(), m.attr(ATTR_NONCE)) {
            (Some(438), Some(n)) => auth.nonce = n.to_vec(), // stale nonce: once more
            (code, _) => return Err(format!("the relay refused the login (error {})", code.unwrap_or(0))),
        }
    }
    Err("the relay kept refusing the login".into())
}

/// Carries packets until the session ends or the connection drops.
fn run(
    mut conn: Conn,
    mut buf: Vec<u8>,
    mut auth: Auth,
    peers: Vec<IpAddr>,
    rx: Receiver<Out>,
    stop: Arc<AtomicBool>,
    deliver: impl Fn(Vec<u8>, SocketAddr) -> bool,
) {
    let mut permitted: HashSet<IpAddr> = HashSet::new();
    let mut chunk = vec![0u8; 16 * 1024];
    let mut refresh_at = Instant::now() + Duration::from_secs(240);
    let mut write = |conn: &mut Conn, m: &[u8]| conn.write_all(m).is_ok();
    let permit = |conn: &mut Conn, auth: &Auth, ip: IpAddr, write: &mut dyn FnMut(&mut Conn, &[u8]) -> bool| {
        let peer = xor_addr(SocketAddr::new(ip, 0));
        write(conn, &auth.request(CREATE_PERMISSION, &tid(), &[(ATTR_XOR_PEER_ADDRESS, &peer)]))
    };
    for ip in peers {
        if permit(&mut conn, &auth, ip, &mut write) {
            permitted.insert(ip);
        }
    }
    'outer: while !stop.load(Ordering::Relaxed) {
        // Outgoing packets.
        loop {
            match rx.try_recv() {
                Ok(Out::Send(to, data)) => {
                    if to.is_ipv6() {
                        continue;
                    }
                    if !permitted.contains(&to.ip()) {
                        if !permit(&mut conn, &auth, to.ip(), &mut write) {
                            break 'outer;
                        }
                        permitted.insert(to.ip());
                    }
                    let peer = xor_addr(to);
                    let m = encode(SEND_INDICATION, &tid(), &[(ATTR_XOR_PEER_ADDRESS, &peer), (ATTR_DATA, &data)], None);
                    if !write(&mut conn, &m) {
                        break 'outer;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break 'outer,
            }
        }
        // Keep the address and the permissions alive (they last 10 and 5 min).
        if Instant::now() > refresh_at {
            refresh_at = Instant::now() + Duration::from_secs(240);
            let life = 600u32.to_be_bytes();
            if !write(&mut conn, &auth.request(REFRESH, &tid(), &[(ATTR_LIFETIME, &life)])) {
                break;
            }
            for ip in permitted.clone() {
                permit(&mut conn, &auth, ip, &mut write);
            }
        }
        // Incoming packets and answers.
        match conn.read(&mut chunk) {
            Ok(0) => {
                crate::say!("  this PC's relay connection closed");
                break;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                while let Some(f) = next_frame(&mut buf) {
                    let Some(m) = decode(&f) else { continue };
                    if m.kind == DATA_INDICATION {
                        if let (Some(from), Some(data)) = (m.attr(ATTR_XOR_PEER_ADDRESS).and_then(unxor_addr), m.attr(ATTR_DATA)) {
                            if !deliver(data.to_vec(), from) {
                                break 'outer;
                            }
                        }
                    } else if m.kind & ERROR == ERROR {
                        // A stale nonce: take the new one and redo the
                        // permissions and the refresh with it.
                        if let (Some(438), Some(n)) = (m.error_code(), m.attr(ATTR_NONCE)) {
                            auth.nonce = n.to_vec();
                            permitted.clear();
                            refresh_at = Instant::now();
                        }
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    // Release the address at once instead of letting it time out.
    let zero = 0u32.to_be_bytes();
    let _ = conn.write_all(&auth.request(REFRESH, &tid(), &[(ATTR_LIFETIME, &zero)]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_relay_logins() {
        let ice = serde_json::json!([
            {"urls": ["stun:stun.cloudflare.com:3478"]},
            {"urls": ["turn:turn.cloudflare.com:3478?transport=udp", "turn:turn.cloudflare.com:80?transport=tcp",
                      "turns:turn.cloudflare.com:443?transport=tcp"], "username": "u", "credential": "c"}
        ]);
        let s = servers(&ice);
        assert_eq!(s.len(), 2, "UDP is left out");
        assert!(s[0].tls && s[0].port == 443, "TLS 443 first");
        assert!(!s[1].tls && s[1].port == 80);
    }

    #[test]
    fn messages_round_trip() {
        let t = tid();
        let peer: SocketAddr = "203.0.113.9:5000".parse().unwrap();
        let a = xor_addr(peer);
        let m = encode(SEND_INDICATION, &t, &[(ATTR_XOR_PEER_ADDRESS, &a), (ATTR_DATA, b"hello")], None);
        let d = decode(&m).unwrap();
        assert_eq!(d.kind, SEND_INDICATION);
        assert_eq!(d.attr(ATTR_DATA), Some(&b"hello"[..]));
        assert_eq!(d.attr(ATTR_XOR_PEER_ADDRESS).and_then(unxor_addr), Some(peer));
        // Two frames and half of a third in one read.
        let mut buf = [m.clone(), m.clone(), m[..10].to_vec()].concat();
        assert!(next_frame(&mut buf).is_some() && next_frame(&mut buf).is_some());
        assert!(next_frame(&mut buf).is_none());
        assert_eq!(buf.len(), 10);
    }

    #[test]
    fn integrity_is_computed_right() {
        // Known answers: RFC 2202 case 1 (HMAC-SHA1) and the empty MD5.
        let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(&[0x0b; 20]).unwrap();
        mac.update(b"Hi There");
        assert_eq!(hex::encode(mac.finalize().into_bytes()), "b617318655057264e28bc0b6fb378c8ef146be00");
        assert_eq!(hex::encode(Md5::digest(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        // MESSAGE-INTEGRITY covers the header (length already counting it)
        // and every attribute before it.
        let t = tid();
        let m = encode(ALLOCATE, &t, &[(ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0])], Some(b"key"));
        assert_eq!(u16::from_be_bytes([m[2], m[3]]) as usize, m.len() - 20);
        let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(b"key").unwrap();
        mac.update(&m[..m.len() - 24]);
        assert_eq!(&m[m.len() - 20..], &mac.finalize().into_bytes()[..]);
        assert_eq!(decode(&m).unwrap().attr(ATTR_MESSAGE_INTEGRITY).map(<[u8]>::len), Some(20));
    }
}
