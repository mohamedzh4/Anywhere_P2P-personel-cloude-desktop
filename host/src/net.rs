//! Finding the ways in: local addresses, STUN (public address for hole
//! punching), UPnP port mapping. Every candidate found here is offered to the
//! browser; WebRTC's ICE tries them all and the fastest working one wins.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// The address this machine uses to reach the internet over IPv4 (no packet
/// is sent: connecting a UDP socket only selects the interface).
pub fn local_ipv4() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

fn is_global_v6(ip: &Ipv6Addr) -> bool {
    let s = ip.segments();
    // 2000::/3 is global unicast. Excludes link-local, ULA (fc00::/7), loopback.
    (s[0] & 0xe000) == 0x2000
}

/// A global IPv6 address on this machine, if the network has IPv6.
pub fn global_ipv6() -> Option<IpAddr> {
    let s = UdpSocket::bind("[::]:0").ok()?;
    s.connect("[2001:4860:4860::8888]:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V6(v6) if is_global_v6(&v6) => Some(IpAddr::V6(v6)),
        _ => None,
    }
}

const MAGIC: u32 = 0x2112_A442;

/// Ask every STUN server from the same socket and return all the answers.
/// Two different public ports for one socket means the router changes the
/// port for each destination (a "strict" NAT).
pub fn stun_all(sock: &UdpSocket, servers: &[String], timeout: Duration) -> Vec<SocketAddr> {
    stun_query(sock, servers, timeout, usize::MAX)
}

/// Sends a Binding request to each server and resends every 400 ms to those
/// that have not answered (UDP loses packets), until `want` answers arrived
/// or `timeout` passed.
fn stun_query(sock: &UdpSocket, servers: &[String], timeout: Duration, want: usize) -> Vec<SocketAddr> {
    let Ok(local) = sock.local_addr() else { return Vec::new() };
    let v6 = local.is_ipv6();
    // (server address, transaction id, answered)
    let mut asks: Vec<(SocketAddr, [u8; 12], bool)> = Vec::new();
    for s in servers {
        let Ok(addrs) = s.to_socket_addrs() else { continue };
        if let Some(addr) = addrs.into_iter().find(|a| a.is_ipv6() == v6) {
            if asks.iter().any(|a| a.0 == addr) { continue; }
            asks.push((addr, crate::pake::random_bytes(), false));
        }
    }
    let mut out = Vec::new();
    if asks.is_empty() {
        return out;
    }
    let tids: Vec<[u8; 12]> = asks.iter().map(|a| a.1).collect();
    let send = |addr: SocketAddr, tid: &[u8; 12]| {
        let mut msg = Vec::with_capacity(20);
        msg.extend_from_slice(&0x0001u16.to_be_bytes());
        msg.extend_from_slice(&0u16.to_be_bytes());
        msg.extend_from_slice(&MAGIC.to_be_bytes());
        msg.extend_from_slice(tid);
        let _ = sock.send_to(&msg, addr);
    };
    let deadline = Instant::now() + timeout;
    let resend_every = Duration::from_millis(400);
    let mut next_send = Instant::now();
    let mut buf = [0u8; 1500];
    let old = sock.read_timeout().ok().flatten();
    while out.len() < want.min(asks.len()) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if now >= next_send {
            for (addr, tid, done) in &asks {
                if !done {
                    send(*addr, tid);
                }
            }
            next_send = now + resend_every;
        }
        let wait = next_send.min(deadline).saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        let _ = sock.set_read_timeout(Some(wait));
        let Ok((n, _)) = sock.recv_from(&mut buf) else { continue };
        let d = &buf[..n];
        if let Some(a) = parse_binding_response(d, &tids) {
            if let Some(ask) = asks.iter_mut().find(|x| !x.2 && d.get(8..20) == Some(&x.1[..])) {
                ask.2 = true;
                out.push(a);
            }
        }
    }
    let _ = sock.set_read_timeout(old);
    out
}

/// How a NAT picks public ports, judged from the ports one socket got from
/// different servers.
#[derive(Debug, PartialEq)]
pub enum PortPattern {
    /// Same port for every destination: plain hole punching works.
    Stable,
    /// A new port per destination, counting up by `step`.
    Sequential { step: u16, last: u16 },
    /// A new port per destination, with no visible order.
    Random,
}

pub fn port_pattern(ports: &[u16]) -> PortPattern {
    let mut p: Vec<u16> = ports.to_vec();
    p.sort_unstable();
    p.dedup();
    if p.len() < 2 {
        return PortPattern::Stable;
    }
    let diffs: Vec<u16> = p.windows(2).map(|w| w[1] - w[0]).collect();
    if diffs.iter().all(|&d| d <= 64) {
        PortPattern::Sequential { step: *diffs.iter().min().unwrap_or(&1), last: *p.last().unwrap_or(&0) }
    } else {
        PortPattern::Random
    }
}

/// The browser's public IPv4 addresses (its "srflx" candidates in the SDP
/// offer), each with every port seen.
pub fn remote_public_v4(sdp: &str) -> Vec<(IpAddr, Vec<u16>)> {
    let mut out: Vec<(IpAddr, Vec<u16>)> = Vec::new();
    for line in sdp.lines() {
        let Some(rest) = line.trim().strip_prefix("a=candidate:") else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        // foundation component transport priority address port typ <type>
        if f.len() < 8 || !f[2].eq_ignore_ascii_case("udp") || f[6] != "typ" || f[7] != "srflx" {
            continue;
        }
        let (Ok(ip), Ok(port)) = (f[4].parse::<IpAddr>(), f[5].parse::<u16>()) else { continue };
        if !ip.is_ipv4() {
            continue;
        }
        match out.iter_mut().find(|(i, _)| *i == ip) {
            Some((_, ports)) => {
                if !ports.contains(&port) {
                    ports.push(port)
                }
            }
            None => out.push((ip, vec![port])),
        }
    }
    out
}

/// Ports to probe on a browser whose NAT counts up: the next `n` it is
/// likely to hand out (its connection to this PC is opened just after its
/// STUN queries, so it usually gets one of the next few).
pub fn predicted_ports(pattern: &PortPattern, n: u16) -> Vec<u16> {
    match *pattern {
        PortPattern::Sequential { step, last } => (1..=n)
            .filter_map(|k| last.checked_add(step.max(1).checked_mul(k)?))
            .filter(|&p| p >= 1024)
            .collect(),
        _ => Vec::new(),
    }
}

/// How easy one side's network is to reach, from the public ports its one
/// socket got from different STUN servers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nat {
    /// Same public port for every destination (or only one answer: assumed).
    Easy,
    /// A new public port per destination, counting up (predictable).
    Counting,
    /// A new public port per destination, in no visible order.
    Random,
    /// A single observation cannot establish mapping stability.
    Uncertain,
    /// No public IPv4 address found (UDP blocked, or IPv6 only).
    Unknown,
}

impl Nat {
    pub fn from_ports(ports: &[u16]) -> Nat {
        if ports.is_empty() {
            return Nat::Unknown;
        }
        if ports.len() == 1 { return Nat::Uncertain; }
        match port_pattern(ports) {
            PortPattern::Stable => Nat::Easy,
            PortPattern::Sequential { .. } => Nat::Counting,
            PortPattern::Random => Nat::Random,
        }
    }
    pub fn strict(self) -> bool {
        matches!(self, Nat::Counting | Nat::Random)
    }
    pub fn describe(self) -> &'static str {
        match self {
            Nat::Easy => "easy",
            Nat::Counting => "strict, ports count up",
            Nat::Random => "strict, random ports",
            Nat::Uncertain => "only one public port observed",
            Nat::Unknown => "no public IPv4 found",
        }
    }
}

/// How to reach the browser, decided from both networks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Plain hole punching (plus port prediction when the browser counts up).
    Direct,
    /// This PC is easy, the browser strict: also open this PC's side to the
    /// browser's ports near the ones it showed, so its first packet gets in.
    Spray,
    /// This PC is strict, the browser easy: open 256 ports here and give the
    /// browser 200 guesses ("birthday" punching: a few guesses usually hit).
    Birthday,
    /// Both strict: no direct path; only a relay works.
    Relay,
    /// Second round after a failed direct try: open 256 ports here with 200
    /// guesses for the browser AND spray the browser's nearby ports, whatever
    /// the two networks looked like.
    Harder,
}

impl Plan {
    pub fn name(self) -> &'static str {
        match self {
            Plan::Direct => "direct",
            Plan::Spray => "spray",
            Plan::Birthday => "birthday",
            Plan::Relay => "relay",
            Plan::Harder => "harder",
        }
    }
}

/// Default: direct. One strict side: punch harder from this PC. Both strict
/// (or the browser has no public IPv4): relay, unless both have IPv6.
pub fn plan(host: Nat, browser: Nat, both_ipv6: bool) -> Plan {
    let p = match (host, browser) {
        // No STUN answer here: UDP is blocked or filtered. Only this PC's own
        // relay (over TLS 443) can work; without one, still try.
        (Nat::Unknown, _) => Plan::Relay,
        (_, Nat::Unknown) => Plan::Relay,
        (h, b) if h.strict() && b.strict() => Plan::Relay,
        (h, _) if h.strict() => Plan::Birthday,
        (_, b) if b.strict() => Plan::Spray,
        _ => Plan::Direct,
    };
    if p == Plan::Relay && both_ipv6 {
        Plan::Direct
    } else {
        p
    }
}

/// Whether the browser offered a global IPv6 address.
pub fn offer_has_ipv6(sdp: &str) -> bool {
    candidates(sdp).any(|(ip, _, _)| matches!(ip, IpAddr::V6(v6) if is_global_v6(&v6)))
}

/// Every IPv4 address in the browser's offer (the relay must let them send).
pub fn offer_ips(sdp: &str) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    for (ip, _, _) in candidates(sdp) {
        if ip.is_ipv4() && !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// The relay addresses (TURN) in the browser's offer.
pub fn relay_ips(sdp: &str) -> Vec<IpAddr> {
    candidates(sdp)
        .filter(|(_, _, typ)| *typ == "relay")
        .map(|(ip, _, _)| ip)
        .collect()
}

/// (address, port, type) of every UDP candidate in an SDP.
fn candidates(sdp: &str) -> impl Iterator<Item = (IpAddr, u16, &str)> {
    sdp.lines().filter_map(|line| {
        let f: Vec<&str> = line
            .trim()
            .strip_prefix("a=candidate:")?
            .split_whitespace()
            .collect();
        if f.len() < 8 || !f[2].eq_ignore_ascii_case("udp") || f[6] != "typ" {
            return None;
        }
        Some((f[4].parse().ok()?, f[5].parse().ok()?, f[7]))
    })
}

// ---- the browser's hidden local address (mDNS) ----
//
// Browsers hide their local address behind a random name such as
// "3f2c…-…-….local" and answer questions about it on the local network
// (multicast DNS). Without it, two devices behind the same internet
// connection can only reach each other through the router's "hairpin",
// which many routers and phone hotspots do not allow.

/// The browser's `.local` host candidates: (name, port).
pub fn mdns_candidates(sdp: &str) -> Vec<(String, u16)> {
    sdp.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.trim().strip_prefix("a=candidate:")?.split_whitespace().collect();
            if f.len() < 8 || !f[2].eq_ignore_ascii_case("udp") || f[6] != "typ" || f[7] != "host" {
                return None;
            }
            let name = f[4].to_ascii_lowercase();
            let ok = name.ends_with(".local")
                && name.len() <= 100
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
            ok.then(|| Some((name, f[5].parse().ok()?)))?
        })
        .collect()
}

/// An mDNS question for `name` (type A). It asks for the usual answer to the
/// whole network: browsers do not send a direct ("unicast") one, and on a
/// shared port a direct answer would reach only one listener.
fn mdns_query(name: &str) -> Vec<u8> {
    let mut q = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.trim_end_matches('.').split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    q
}

/// Reads a (possibly compressed) DNS name at `pos`; returns it and the
/// position after it.
fn dns_name(msg: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end = None;
    for _ in 0..64 {
        let len = *msg.get(pos)? as usize;
        if len == 0 {
            return Some((labels.join("."), end.unwrap_or(pos + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let ptr = ((len & 0x3F) << 8) | *msg.get(pos + 1)? as usize;
            end.get_or_insert(pos + 2);
            pos = ptr;
            continue;
        }
        let label = msg.get(pos + 1..pos + 1 + len)?;
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        pos += 1 + len;
    }
    None
}

/// The IPv4 address an mDNS answer gives for `name`, if any.
fn mdns_answer(msg: &[u8], name: &str) -> Option<Ipv4Addr> {
    let count = |i: usize| -> Option<usize> { Some(u16::from_be_bytes([*msg.get(i)?, *msg.get(i + 1)?]) as usize) };
    let (qd, an) = (count(4)?, count(6)? + count(8)? + count(10)?);
    let mut pos = 12;
    for _ in 0..qd {
        pos = dns_name(msg, pos)?.1 + 4;
    }
    for _ in 0..an {
        let (n, p) = dns_name(msg, pos)?;
        let typ = count(p)?;
        let len = count(p + 8)?;
        let data = msg.get(p + 10..p + 10 + len)?;
        if typ == 1 && len == 4 && n == name.trim_end_matches('.') {
            return Some(Ipv4Addr::new(data[0], data[1], data[2], data[3]));
        }
        pos = p + 10 + len;
    }
    None
}

/// A socket on the mDNS port that hears the group's traffic, shared with the
/// system's own mDNS service.
fn mdns_socket() -> Option<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).ok()?;
    s.set_reuse_address(true).ok()?;
    #[cfg(unix)]
    let _ = s.set_reuse_port(true);
    s.bind(&SocketAddr::from(([0, 0, 0, 0], 5353)).into()).ok()?;
    let iface = match local_ipv4() {
        Some(IpAddr::V4(v)) => v,
        _ => Ipv4Addr::UNSPECIFIED,
    };
    s.join_multicast_v4(&Ipv4Addr::new(224, 0, 0, 251), &iface).ok()?;
    let _ = s.set_multicast_if_v4(&iface);
    let _ = s.set_multicast_loop_v4(true);
    Some(s.into())
}

/// Asks the local network for the browser's `.local` names; returns the
/// addresses found within `wait`.
pub fn resolve_mdns(names: &[(String, u16)], wait: Duration) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    // Browsers answer to the whole network, so listen where answers go (port
    // 5353, the mDNS group); a plain socket hears direct answers only.
    let Some(sock) = mdns_socket().or_else(|| UdpSocket::bind("0.0.0.0:0").ok()) else { return out };
    let _ = sock.set_multicast_ttl_v4(255);
    let group = SocketAddr::from(([224, 0, 0, 251], 5353));
    for (name, _) in names {
        let _ = sock.send_to(&mdns_query(name), group);
    }
    let until = Instant::now() + wait;
    let mut buf = [0u8; 1500];
    while out.len() < names.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || sock.set_read_timeout(Some(left)).is_err() {
            break;
        }
        let Ok((n, _)) = sock.recv_from(&mut buf) else { break };
        for (name, port) in names {
            if let Some(ip) = mdns_answer(&buf[..n], name) {
                let a = SocketAddr::new(IpAddr::V4(ip), *port);
                if !out.contains(&a) {
                    out.push(a);
                }
            }
        }
    }
    out
}

/// Ports to open towards a strict browser, nearest to the ones it showed
/// first (mobile carriers often hand each phone a block of nearby ports),
/// at most `max`.
pub fn spray_ports(seen: &[u16], max: usize) -> Vec<u16> {
    let mut taken = vec![false; 65536];
    let mut out = Vec::new();
    let mut push = |p: i64, out: &mut Vec<u16>| {
        if (1024..=65535).contains(&p) && !taken[p as usize] && out.len() < max {
            taken[p as usize] = true;
            out.push(p as u16);
        }
    };
    for d in 0..65536i64 {
        if out.len() >= max {
            break;
        }
        for &s in seen {
            push(s as i64 + d, &mut out);
            push(s as i64 - d, &mut out);
        }
    }
    out
}

/// `n` different random ports from 1024..=65535.
pub fn random_ports(n: usize) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::with_capacity(n);
    while out.len() < n {
        let p = 1024 + u16::from_le_bytes(crate::pake::random_bytes()) % (65535 - 1024 + 1);
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Add guessed candidates (this PC's public address at `ports`) to an SDP
/// answer, inside the first media section, with the lowest priorities so the
/// browser tries the real ones first.
pub fn add_guesses(sdp: &str, ip: IpAddr, ports: &[u16]) -> String {
    let lines: Vec<&str> = sdp.split("\r\n").collect();
    let first_m = lines.iter().position(|l| l.starts_with("m="));
    let Some(first_m) = first_m else {
        return sdp.to_string();
    };
    let end = lines
        .iter()
        .skip(first_m + 1)
        .position(|l| l.starts_with("m="))
        .map_or(lines.len(), |i| i + first_m + 1);
    // After the section's last candidate, or before its end (and before a
    // trailing empty line).
    let mut at = lines[first_m..end]
        .iter()
        .rposition(|l| l.starts_with("a=candidate:"))
        .map(|i| i + first_m + 1)
        .unwrap_or(end);
    while at > first_m + 1 && lines[at - 1].is_empty() {
        at -= 1;
    }
    let extra: Vec<String> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| {
            format!(
                "a=candidate:g{i} 1 udp {} {ip} {p} typ srflx raddr 0.0.0.0 rport 0",
                1000 + i
            )
        })
        .collect();
    let mut out: Vec<String> = lines[..at].iter().map(|s| s.to_string()).collect();
    out.extend(extra);
    out.extend(lines[at..].iter().map(|s| s.to_string()));
    out.join("\r\n")
}

pub fn parse_binding_response(d: &[u8], tids: &[[u8; 12]]) -> Option<SocketAddr> {
    if d.len() < 20 || u16::from_be_bytes([d[0], d[1]]) != 0x0101 {
        return None;
    }
    let tid: [u8; 12] = d[8..20].try_into().ok()?;
    if !tids.contains(&tid) {
        return None;
    }
    let end = (20 + u16::from_be_bytes([d[2], d[3]]) as usize).min(d.len());
    let mut pos = 20;
    while pos + 4 <= end {
        let ty = u16::from_be_bytes([d[pos], d[pos + 1]]);
        let len = u16::from_be_bytes([d[pos + 2], d[pos + 3]]) as usize;
        let v = d.get(pos + 4..pos + 4 + len)?;
        if (ty == 0x0020 || ty == 0x0001) && v.len() >= 8 {
            let xor = ty == 0x0020;
            let mut port = u16::from_be_bytes([v[2], v[3]]);
            if xor {
                port ^= (MAGIC >> 16) as u16;
            }
            let mut key = MAGIC.to_be_bytes().to_vec();
            key.extend_from_slice(&tid);
            let ip = match v[1] {
                1 => {
                    let mut b: [u8; 4] = v[4..8].try_into().ok()?;
                    if xor {
                        b.iter_mut().zip(&key).for_each(|(x, k)| *x ^= k);
                    }
                    IpAddr::from(b)
                }
                2 if v.len() >= 20 => {
                    let mut b: [u8; 16] = v[4..20].try_into().ok()?;
                    if xor {
                        b.iter_mut().zip(&key).for_each(|(x, k)| *x ^= k);
                    }
                    IpAddr::from(b)
                }
                _ => return None,
            };
            return Some(SocketAddr::new(ip, port));
        }
        pos += 4 + len + (4 - len % 4) % 4;
    }
    None
}

/// One line about this PC's network, printed at start: whether other
/// networks can reach it directly, and why not.
pub fn home_report(servers: &[String]) -> String {
    let v6 = global_ipv6().map(|ip| format!("yes ({ip})")).unwrap_or_else(|| "no".into());
    let Some(ip) = local_ipv4() else { return format!("no IPv4 network; IPv6: {v6}") };
    let Ok(sock) = UdpSocket::bind(SocketAddr::new(ip, 0)) else { return format!("IPv6: {v6}") };
    let answers = stun_all(&sock, servers, Duration::from_millis(2500));
    let Some(first) = answers.first() else {
        return format!("could not reach a STUN server (UDP blocked?); IPv6: {v6}");
    };
    let ports: Vec<u16> = answers.iter().map(SocketAddr::port).collect();
    let kind = match port_pattern(&ports) {
        PortPattern::Stable if answers.len() > 1 => "easy (same public port for everyone)",
        PortPattern::Stable => "unknown (only one STUN server answered)",
        _ => "strict (new public port per destination): connections from strict networks such as phone hotspots may fail",
    };
    format!("public IPv4 {}, NAT {kind}; IPv6: {v6}", first.ip())
}

/// A port opened on the home router for one session; closed again on drop.
pub struct UpnpMapping {
    gateway: igd_next::Gateway,
    pub external: SocketAddr,
}

impl Drop for UpnpMapping {
    fn drop(&mut self) {
        let _ = self.gateway.remove_port(igd_next::PortMappingProtocol::UDP, self.external.port());
    }
}

/// Map the same external port as `local` (or any free one) to `local`.
/// Fails quietly when the router has no UPnP, is behind CGNAT, or double NAT.
pub fn upnp_map(local: SocketAddr) -> Option<UpnpMapping> {
    let mut opts = igd_next::SearchOptions::default();
    opts.timeout = Some(Duration::from_millis(1500));
    opts.single_search_timeout = Some(Duration::from_millis(1500));
    let gateway = igd_next::search_gateway(opts).ok()?;
    let ext_ip = gateway.get_external_ip().ok()?;
    // A private "external" address means another NAT above the router: useless.
    let public = match ext_ip {
        IpAddr::V4(v4) => !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64),
        IpAddr::V6(_) => false,
    };
    if !public {
        return None;
    }
    // Leases are 1 hour; a session that runs longer keeps working as long as
    // the router keeps the connection's state, and we renew below in future.
    let lease = 3600;
    for port in [local.port(), 0] {
        let ext_port = if port == 0 { 20000 + (u16::from_le_bytes(crate::pake::random_bytes()) % 40000) } else { port };
        if gateway.add_port(igd_next::PortMappingProtocol::UDP, ext_port, local, lease, "Anywhere").is_ok() {
            return Some(UpnpMapping { gateway, external: SocketAddr::new(ext_ip, ext_port) });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xor_mapped_ipv4() {
        let tid = [9u8; 12];
        // XOR-MAPPED-ADDRESS for 203.0.113.5:40000
        let port = 40000u16 ^ (MAGIC >> 16) as u16;
        let ip = [203u8, 0, 113, 5];
        let m = MAGIC.to_be_bytes();
        let mut d = vec![0x01, 0x01, 0x00, 0x0c];
        d.extend_from_slice(&m);
        d.extend_from_slice(&tid);
        d.extend_from_slice(&[0x00, 0x20, 0x00, 0x08, 0x00, 0x01]);
        d.extend_from_slice(&port.to_be_bytes());
        d.extend(ip.iter().zip(m).map(|(a, b)| a ^ b));
        assert_eq!(parse_binding_response(&d, &[tid]), Some("203.0.113.5:40000".parse().unwrap()));
        assert_eq!(parse_binding_response(&d, &[[1u8; 12]]), None, "unknown transaction");
    }

    #[test]
    fn reads_browser_public_ports() {
        let sdp = "v=0\r\na=candidate:1 1 udp 2122260223 abcd.local 50000 typ host generation 0\r\n\
a=candidate:2 1 udp 1686052607 198.51.100.7 40001 typ srflx raddr 0.0.0.0 rport 0\r\n\
a=candidate:3 1 udp 1686052607 198.51.100.7 40002 typ srflx raddr 0.0.0.0 rport 0\r\n\
a=candidate:4 1 udp 1686052607 198.51.100.7 40002 typ srflx raddr 0.0.0.0 rport 0\r\n\
a=candidate:5 1 udp 1686052607 2001:db8::5 40003 typ srflx raddr :: rport 0\r\n";
        let r = remote_public_v4(sdp);
        assert_eq!(r, vec![("198.51.100.7".parse().unwrap(), vec![40001, 40002])]);
    }

    #[test]
    fn port_patterns() {
        assert_eq!(port_pattern(&[5000]), PortPattern::Stable);
        assert_eq!(port_pattern(&[5000, 5000]), PortPattern::Stable);
        assert_eq!(port_pattern(&[40002, 40001, 40003]), PortPattern::Sequential { step: 1, last: 40003 });
        assert_eq!(port_pattern(&[1000, 30000]), PortPattern::Random);
        let p = predicted_ports(&PortPattern::Sequential { step: 2, last: 40000 }, 3);
        assert_eq!(p, vec![40002, 40004, 40006]);
        assert_eq!(predicted_ports(&PortPattern::Sequential { step: 1, last: 65534 }, 5), vec![65535]);
        assert!(predicted_ports(&PortPattern::Random, 5).is_empty());
    }

    #[test]
    fn reads_mdns_answers() {
        let sdp = "a=candidate:1 1 udp 2122260223 3f2c1a7e-1111-2222-3333-444455556666.local 50000 typ host generation 0\r\n\
                   a=candidate:2 1 udp 1686052607 196.64.65.179 61709 typ srflx raddr 0.0.0.0 rport 0\r\n";
        let names = mdns_candidates(sdp);
        assert_eq!(names, vec![("3f2c1a7e-1111-2222-3333-444455556666.local".to_string(), 50000)]);
        // An answer that repeats the question, then the A record by pointer.
        let name = &names[0].0;
        let q = mdns_query(name);
        let mut msg = vec![0, 0, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
        msg.extend_from_slice(&q[12..]);
        msg.extend_from_slice(&[0xC0, 12, 0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 192, 168, 137, 7]);
        assert_eq!(mdns_answer(&msg, name), Some(Ipv4Addr::new(192, 168, 137, 7)));
        assert_eq!(mdns_answer(&msg, "other.local"), None);
        assert!(mdns_answer(&msg[..20], name).is_none(), "cut short");
    }

    #[test]
    fn plans() {
        use Nat::*;
        assert_eq!(plan(Easy, Easy, false), Plan::Direct);
        assert_eq!(plan(Easy, Random, false), Plan::Spray);
        assert_eq!(plan(Easy, Counting, false), Plan::Spray);
        assert_eq!(plan(Random, Easy, false), Plan::Birthday);
        assert_eq!(plan(Random, Random, false), Plan::Relay);
        assert_eq!(plan(Counting, Random, false), Plan::Relay);
        assert_eq!(plan(Easy, Unknown, false), Plan::Relay);
        assert_eq!(
            plan(Random, Random, true),
            Plan::Direct,
            "IPv6 on both"
        );
        assert_eq!(plan(Uncertain, Easy, false), Plan::Direct);
        assert_eq!(Nat::from_ports(&[4000, 4000]), Easy);
        assert_eq!(plan(Unknown, Random, false), Plan::Relay, "UDP blocked here: only this PC's relay (TLS) works");
        assert_eq!(plan(Unknown, Easy, false), Plan::Relay);
        assert_eq!(Nat::from_ports(&[]), Unknown);
        assert_eq!(Nat::from_ports(&[4000]), Uncertain);
        assert_eq!(Nat::from_ports(&[4000, 52000]), Random);
    }

    #[test]
    fn spray_starts_near_the_seen_ports() {
        let p = spray_ports(&[40000, 40010], 6);
        assert_eq!(p, vec![40000, 40010, 40001, 39999, 40011, 40009]);
        assert_eq!(spray_ports(&[1024], 3), vec![1024, 1025, 1026]);
        let r = random_ports(50);
        assert_eq!(r.len(), 50);
        assert!(r.iter().all(|&x| x >= 1024));
    }

    #[test]
    fn guesses_go_into_the_first_section() {
        let sdp = "v=0\r\nm=video 9 UDP\r\na=mid:0\r\na=candidate:1 1 udp 100 10.0.0.2 5000 typ host\r\na=rtcp-mux\r\nm=audio 9 UDP\r\na=mid:1\r\n";
        let out = add_guesses(sdp, "203.0.113.9".parse().unwrap(), &[7000, 7001]);
        let want = "v=0\r\nm=video 9 UDP\r\na=mid:0\r\na=candidate:1 1 udp 100 10.0.0.2 5000 typ host\r\n\
a=candidate:g0 1 udp 1000 203.0.113.9 7000 typ srflx raddr 0.0.0.0 rport 0\r\n\
a=candidate:g1 1 udp 1001 203.0.113.9 7001 typ srflx raddr 0.0.0.0 rport 0\r\na=rtcp-mux\r\nm=audio 9 UDP\r\na=mid:1\r\n";
        assert_eq!(out, want);
        let offer = "a=candidate:1 1 udp 5 2a01:e0a::5 6000 typ host\r\na=candidate:2 1 udp 5 104.30.1.2 3478 typ relay raddr 1.2.3.4 rport 9\r\n";
        assert!(offer_has_ipv6(offer));
        assert_eq!(
            relay_ips(offer),
            vec!["104.30.1.2".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn global_v6_filter() {
        assert!(is_global_v6(&"2a01:e0a::1".parse().unwrap()));
        assert!(!is_global_v6(&"fe80::1".parse().unwrap()));
        assert!(!is_global_v6(&"fd00::1".parse().unwrap()));
        assert!(!is_global_v6(&"::1".parse().unwrap()));
    }
}
