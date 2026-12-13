// Connecting to the PC: meeting point (Nostr relays) + password handshake +
// WebRTC. The host side is host/src/signaling.rs; message shapes are there.

import * as pake from './pake.js';
import { DEFAULT_RELAYS, KIND, RelayPool, makeEvent, topicFor } from './nostr.js';

// Three servers: if this network gives a different public port to each, the
// PC sees it in the offer and also tries the ports that come next.
const STUN = [{ urls: ['stun:stun.l.google.com:19302', 'stun:stun1.l.google.com:19302', 'stun:stun.cloudflare.com:3478'] }];
const { b64 } = pake;
const enc = new TextEncoder();
const dec = new TextDecoder();

/** What this browser's network looks like, from its own ICE candidates. */
export function describeNetwork(sdp) {
  const ports = new Map();
  for (const line of (sdp || '').split(/\r?\n/)) {
    const f = line.replace(/^a=candidate:/, '').split(' ');
    if (!line.startsWith('a=candidate:') || f[6] !== 'typ' || f[7] !== 'srflx' || f[4].includes(':')) continue;
    if (!ports.has(f[4])) ports.set(f[4], new Set());
    ports.get(f[4]).add(Number(f[5]));
  }
  if (!ports.size) return 'This network did not let the browser find its public address (UDP may be blocked here).';
  if (![...ports.values()].some((p) => p.size > 1)) return 'Only one public port per address was observed. NAT behavior is uncertain.';
  return 'This network gives a new public port for every destination (a strict network, common on phone hotspots).';
}

/** Relay servers from the PC: only stun/turn/turns addresses with string logins. */
export function checkIce(list) {
  if (!Array.isArray(list) || !list.length || list.length > 8) return null;
  const out = [];
  for (const s of list) {
    const urls = [].concat(s?.urls || []).filter((u) => typeof u === 'string' && /^(stun|turns?):/.test(u));
    if (!urls.length) continue;
    const e = { urls };
    if (typeof s.username === 'string' && typeof s.credential === 'string') { e.username = s.username; e.credential = s.credential; }
    out.push(e);
  }
  return out.some((e) => e.urls.some((u) => u.startsWith('turn'))) ? out : null;
}

/** A receive-only peer connection with its offer made and its candidates gathered. */
export async function makePeer(iceServers, gatherMs) {
  const pc = new RTCPeerConnection({ iceServers, bundlePolicy: 'max-bundle' });
  try {
    return await preparePeer(pc, gatherMs);
  } catch (error) {
    pc.close();
    throw error;
  }
}

async function preparePeer(pc, gatherMs) {
  const video = pc.addTransceiver('video', { direction: 'recvonly' });
  pc.addTransceiver('audio', { direction: 'recvonly' });
  const caps = RTCRtpReceiver.getCapabilities?.('video');
  if (caps && video.setCodecPreferences) {
    try { video.setCodecPreferences(caps.codecs.filter((c) => /h264|rtx|red|ulpfec/i.test(c.mimeType))); } catch (_) {}
  }
  const fast = pc.createDataChannel('fast', { ordered: false, maxRetransmits: 0 });
  const reliable = pc.createDataChannel('reliable');
  // Clipboard and files (only what the PC allows; see share.js).
  const ctl = pc.createDataChannel('ctl');
  fast.binaryType = reliable.binaryType = ctl.binaryType = 'arraybuffer';
  await pc.setLocalDescription(await pc.createOffer());
  await new Promise((res) => {
    if (pc.iceGatheringState === 'complete') return res();
    const finish = () => {
      clearTimeout(timer);
      pc.removeEventListener('icegatheringstatechange', check);
      res();
    };
    const check = () => { if (pc.iceGatheringState === 'complete') finish(); };
    const timer = setTimeout(finish, gatherMs);
    pc.addEventListener('icegatheringstatechange', check);
  });
  return { pc, fast, reliable, ctl };
}

export class ConnectError extends Error {
  constructor(kind, message) { super(message); this.kind = kind; }
}

function waitFor(pool, sid, predicate, ms, host) {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => { pool.listeners.delete(fn); reject(new ConnectError('timeout', 'timeout')); }, ms);
    const fn = (ev, msg) => {
      if (msg.sid !== sid || (host && ev.pubkey !== host)) return;
      if (msg.t === 'error') {
        clearTimeout(t); pool.listeners.delete(fn);
        reject(new ConnectError(msg.reason, msg.reason === 'wait' ? String(msg.wait) : String(msg.why || msg.reason).slice(0, 240)));
      } else if (predicate(ev, msg)) {
        clearTimeout(t); pool.listeners.delete(fn); resolve({ ev, msg });
      }
    };
    pool.listeners.add(fn);
  });
}

/**
 * Connect to a PC. `onStep(text)` reports progress. Resolves with
 * { pc, fast, reliable, plan, relayOk, why } once the host has answered; the
 * caller waits for the media connection itself. `wantRelay`: go through the
 * relay straight away; `harder`: a second direct round with birthday ports
 * and port spraying together (both after a direct try failed).
 */
export async function connect(pcCode, password, onStep, { wantRelay = false, harder = false } = {}) {
  const code = pcCode.replace(/\D/g, '');
  if (code.length !== 9) throw new ConnectError('code', 'The PC code has 9 digits.');
  const topic = topicFor(code);
  const sk = pake.randomBytes(32);
  const myPub = makeEvent(sk, KIND, [], '').pubkey;
  let pool;
  pool = new RelayPool(DEFAULT_RELAYS, topic, (ev) => {
    if (ev.pubkey === myPub) return;
    let msg;
    try { msg = JSON.parse(ev.content); } catch (_) { return; }
    if (msg?.v !== 1) return;
    for (const l of [...pool.listeners]) l(ev, msg);
  });
  pool.listeners = new Set();
  const send = (body, to) => pool.publish(makeEvent(sk, KIND, [['t', topic], ...(to ? [['p', to]] : [])], JSON.stringify(body)));

  let peer;
  let offered;
  try {
    onStep('Reaching the meeting point…');
    if ((await pool.ready(1, 6000)) === 0) {
      throw new ConnectError('relays', 'Cannot reach the meeting point. Check the internet connection; some networks block it.');
    }

    // WebRTC offer first, so the handshake round trips stay short.
    peer = await makePeer(STUN, 3000);

    onStep('Looking for your PC…');
    const sid = pake.randomBytes(pake.SID_LEN);
    const sidB64 = b64.enc(sid);
    const { ya, yaBytes } = pake.initiate(code, password, sid);
    const ackP = waitFor(pool, sidB64, (_ev, m) => m.t === 'ack', 12000);
    send({ v: 1, t: 'hello', sid: sidB64, ya: b64.enc(yaBytes) });
    let ack;
    try { ack = await ackP; } catch (e) {
      if (e.kind === 'timeout') throw new ConnectError('offline', 'Your PC did not answer. Is Anywhere running on it, and is the PC code right?');
      if (e.kind === 'paused') throw new ConnectError('paused', 'Sharing is turned off on your PC. Click Start sharing in the Anywhere window on it.');
      if (e.kind === 'locked') throw new ConnectError('locked', 'Your PC locked itself after too many wrong passwords. Unlock it from the Anywhere status page on the PC.');
      if (e.kind === 'wait') throw new ConnectError('wait', `Too many tries. Wait ${e.message} seconds and try again.`);
      throw e;
    }

    onStep('Checking the password…');
    const keys = pake.finish(sid, ya, yaBytes, b64.dec(ack.msg.yb));
    if (!keys || !pake.tagsEqual(keys.tagH, b64.dec(ack.msg.tag))) {
      throw new ConnectError('password', 'Wrong password for this PC code.');
    }
    const host = ack.ev.pubkey;

    onStep(wantRelay ? 'Asking your PC for the relay…'
      : harder ? 'Trying harder: guessing ports on both sides…' : 'Connecting to your PC…');
    const offer = async (extra) => {
      offered = peer.pc.localDescription.sdp;
      const sealed = await pake.seal(keys.kB2h, pake.aad('b2h', sid), enc.encode(offered));
      const p = waitFor(pool, sidB64, (ev, m) => (m.t === 'answer' || m.t === 'relay') && ev.pubkey === host, 20000, host);
      send({ v: 1, t: 'offer', sid: sidB64, tag: b64.enc(keys.tagB), sdp: b64.enc(sealed), ...extra }, host);
      try { return (await p).msg; } catch (e) {
        if (e.kind === 'failed') throw new ConnectError('failed', 'Your PC could not start the stream. Look at its status page.');
        if (e.kind === 'paused') throw new ConnectError('paused', 'Sharing stopped or this connection was cancelled on the PC.');
        if (e.kind === 'norelay') throw new ConnectError('norelay', e.message === 'norelay' ? 'Relay unavailable.' : e.message);
        throw new ConnectError('offline', 'Your PC stopped answering.');
      }
    };
    let reply = await offer(wantRelay ? { want_relay: true } : harder ? { harder: true } : {});
    let relayed = false;
    if (reply.t === 'relay') {
      // The PC has a relay and a plain direct path is not certain: make the
      // offer again with the relay added. Direct candidates stay in it, so ICE
      // keeps a direct path when one works.
      const ice = await pake.open(keys.kH2b, pake.aad('h2b-ice', sid), b64.dec(reply.ice));
      let servers = null;
      try { servers = ice && checkIce(JSON.parse(dec.decode(ice))); } catch (_) {}
      if (!servers) throw new ConnectError('tamper', 'The relay details were damaged on the way. Try again.');
      onStep('Trying direct and the relay together…');
      try { peer.pc.close(); } catch (_) {}
      peer = await makePeer([...STUN, ...servers], 10000);
      relayed = true;
      reply = await offer({ relay: true });
      if (reply.t !== 'answer') throw new ConnectError('failed', 'Your PC could not start the stream through the relay.');
    }
    const sdp = await pake.open(keys.kH2b, pake.aad('h2b', sid), b64.dec(reply.sdp));
    if (!sdp) throw new ConnectError('tamper', 'The answer was damaged on the way. Try again.');
    await peer.pc.setRemoteDescription({ type: 'answer', sdp: dec.decode(sdp) });
    // Include candidates gathered while the PC prepared its answer.
    const pc = peer.pc;
    const known = new Set(offered.split(/\r?\n/).map((line) => line.slice(2)));
    const publish = async (line) => {
      if (!line || known.has(line) || !/^candidate:\S+ 1 udp /i.test(line)) return;
      known.add(line);
      const ice = await pake.seal(keys.kB2h, pake.aad('b2h-ice', sid), enc.encode(line));
      if (!pool.closed) send({ v: 1, t: 'candidate', sid: sidB64, ice: b64.enc(ice) }, host);
    };
    const late = (line) => publish(line).catch(() => console.warn('Could not send a late ICE candidate'));
    const onCandidate = (e) => late(e.candidate?.candidate);
    pc.addEventListener('icecandidate', onCandidate);
    for (const line of pc.localDescription.sdp.split(/\r?\n/)) {
      if (line.startsWith('a=candidate:')) late(line.slice(2));
    }
    const finish = () => {
      clearTimeout(timer);
      pc.removeEventListener('icecandidate', onCandidate);
      pc.removeEventListener('connectionstatechange', check);
      pool.close();
    };
    const check = () => { if (['connected', 'closed', 'failed'].includes(pc.connectionState)) finish(); };
    const timer = setTimeout(finish, pc.iceGatheringState === 'complete' ? 2000 : 20000);
    pc.addEventListener('connectionstatechange', check);
    return { ...peer, plan: relayed ? 'relay' : String(reply.plan || 'direct'), relayOk: !!reply.relay_ok && !relayed, why: String(reply.why || '') };
  } catch (error) {
    peer?.pc.close();
    pool.close();
    throw error;
  }
}
