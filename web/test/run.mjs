// Web client tests. Run from web/:  node test/run.mjs
import { register } from 'node:module';
import { readFileSync } from 'node:fs';

register('./loader.mjs', import.meta.url);

let failed = 0, passed = 0;
async function test(name, fn) {
  try { await fn(); passed++; console.log(`ok   ${name}`); }
  catch (e) { failed++; console.log(`FAIL ${name}\n     ${e.stack || e}`); }
}
const eq = (a, b, msg) => { if (a !== b) throw new Error(`${msg}: ${a} !== ${b}`); };

const P = await import('../js/pake.js');
const N = await import('../js/nostr.js');
const I = await import('../js/input.js');
const { hex } = P;
const v = JSON.parse(readFileSync(new URL('./vectors.json', import.meta.url)));

await test('pake: matches Rust vectors byte for byte', async () => {
  const sid = hex.dec(v.sid);
  const { ya, yaBytes } = P.initiate(v.pc_code, v.password, sid, hex.dec(v.ya_wide));
  eq(hex.enc(yaBytes), v.ya, 'Ya');
  const r = P.respond(v.pc_code, v.password, sid, yaBytes, hex.dec(v.yb_wide));
  eq(hex.enc(r.ybBytes), v.yb, 'Yb');
  const k = P.finish(sid, ya, yaBytes, r.ybBytes);
  for (const keys of [k, r.keys]) {
    eq(hex.enc(keys.tagH), v.tag_h, 'tag_h');
    eq(hex.enc(keys.tagB), v.tag_b, 'tag_b');
    eq(hex.enc(keys.kB2h), v.k_b2h, 'k_b2h');
    eq(hex.enc(keys.kH2b), v.k_h2b, 'k_h2b');
  }
  const sealed = await P.seal(k.kB2h, P.aad('b2h', sid), new TextEncoder().encode(v.seal_plain), hex.dec(v.seal_nonce));
  eq(hex.enc(sealed), v.seal_b2h, 'sealed');
  const opened = await P.open(r.keys.kB2h, P.aad('b2h', sid), sealed);
  eq(new TextDecoder().decode(opened), v.seal_plain, 'opened');
});

await test('pake: wrong password → different tags, no decrypt', async () => {
  const sid = P.randomBytes(16);
  const { ya, yaBytes } = P.initiate('482913007', 'right', sid);
  const r = P.respond('482913007', 'wrong', sid, yaBytes, P.randomBytes(64));
  const k = P.finish(sid, ya, yaBytes, r.ybBytes);
  eq(P.tagsEqual(k.tagH, r.keys.tagH), false, 'tags differ');
  const sealed = await P.seal(k.kB2h, P.aad('b2h', sid), new Uint8Array([1, 2, 3]));
  eq(await P.open(r.keys.kB2h, P.aad('b2h', sid), sealed), null, 'cannot open');
});

await test('pake: rejects identity and garbage points', () => {
  eq(P.finish(new Uint8Array(16), 5n, new Uint8Array(32), new Uint8Array(32)), null, 'identity');
  eq(P.finish(new Uint8Array(16), 5n, new Uint8Array(32), new Uint8Array(32).fill(255)), null, 'garbage');
});

await test('nostr: event id and signature verify (BIP-340)', async () => {
  const sk = P.randomBytes(32);
  const ev = N.makeEvent(sk, 25050, [['t', 'abc']], 'hello', 1700000000);
  eq(ev.id.length, 64, 'id length');
  eq(N.verifyEvent(ev), true, 'verifies');
  eq(N.verifyEvent({ ...ev, content: 'tampered' }), false, 'tamper detected');
});

await test('nostr: matches Rust event vector', async () => {
  const sk = hex.dec(v.nostr_sk);
  const ev = N.makeEvent(sk, 25050, [['t', v.nostr_topic]], v.nostr_content, v.nostr_created_at);
  eq(ev.pubkey, v.nostr_pubkey, 'pubkey');
  eq(ev.id, v.nostr_id, 'id');
  eq(N.verifyEvent({ ...ev, sig: v.nostr_sig }), true, 'Rust signature verifies in JS');
});

await test('input: messages encode to the agreed byte layout', () => {
  eq(hex.enc(I.encodeMove(-3, 300)), '01fdff2c01', 'move');
  eq(hex.enc(I.encodeKey(true, 'KeyW')), '0a01044b657957', 'key');
  eq(hex.enc(I.encodeButton(false, 2)), '0b0002', 'button');
  eq(hex.enc(I.encodeWheel(0, -120)), '03000088ff', 'wheel');
});

await test('topic: derived from the PC code', () => {
  eq(N.topicFor('482913007'), v.nostr_topic, 'topic');
});

await test('network: strict networks are recognised from the offer', async () => {
  const { describeNetwork } = await import('../js/connect.js');
  const c = (port, ip = '198.51.100.7') => `a=candidate:1 1 udp 1686052607 ${ip} ${port} typ srflx raddr 0.0.0.0 rport 0`;
  eq(/strict/.test(describeNetwork([c(40001), c(40002)].join('\r\n'))), true, 'two ports = strict');
  eq(/uncertain/.test(describeNetwork([c(40001), c(40001)].join('\r\n'))), true, 'one port = uncertain');
  eq(/UDP/.test(describeNetwork('a=candidate:1 1 udp 1 abc.local 5 typ host')), true, 'no public address');
  eq(/uncertain/.test(describeNetwork([c(40001), c(40009, '2001:db8::1')].join('\r\n'))), true, 'IPv6 ignored');
});

await test('relay: only stun/turn servers from the PC are used', async () => {
  const { checkIce } = await import('../js/connect.js');
  const turn = { urls: ['turn:turn.cloudflare.com:3478?transport=udp', 'javascript:x'], username: 'u', credential: 'c' };
  eq(JSON.stringify(checkIce([turn])), JSON.stringify([{ urls: ['turn:turn.cloudflare.com:3478?transport=udp'], username: 'u', credential: 'c' }]), 'keeps TURN, drops the rest');
  eq(checkIce([{ urls: 'stun:stun.cloudflare.com:3478' }]), null, 'STUN alone is no relay');
  eq(checkIce('nope'), null, 'not a list');
  eq(checkIce([]), null, 'empty');
});

await test('touch: tap, drag, long press, two-finger scroll and tap', async () => {
  const sent = [];
  const channel = { readyState: 'open', send: (d) => sent.push(hex.enc(d)) };
  const handlers = {};
  const video = { videoWidth: 1000, videoHeight: 500, addEventListener: (t, f) => { handlers[t] = f; }, removeEventListener() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 1000, height: 500 }) };
  I.attachTouch(video, channel);
  const ev = (touches, changed = touches, timeStamp = 0) => ({ touches, changedTouches: changed, timeStamp, preventDefault() {} });
  const t = (x, y) => ({ clientX: x, clientY: y });
  const abs = (x, y) => hex.enc(I.encodeAbs(x, y));
  const btn = (d, b) => hex.enc(I.encodeButton(d, b));

  handlers.touchstart(ev([t(500, 250)]));
  handlers.touchend(ev([], [t(500, 250)], 100));
  eq(sent.join(' '), [abs(32768, 32768), btn(true, 0), btn(false, 0)].join(' '), 'tap = move + left click');

  sent.length = 0;
  handlers.touchstart(ev([t(0, 0)], undefined, 1000));
  handlers.touchmove(ev([t(100, 0)]));
  handlers.touchend(ev([], [t(100, 0)], 1200));
  eq(sent.join(' '), [abs(0, 0), btn(true, 0), abs(6554, 0), btn(false, 0)].join(' '), 'drag = press, move, release');

  sent.length = 0;
  handlers.touchstart(ev([t(10, 10)], undefined, 2000));
  await new Promise((r) => setTimeout(r, 650));
  handlers.touchend(ev([], [t(10, 10)], 2700));
  eq(sent.slice(1).join(' '), [btn(true, 2), btn(false, 2)].join(' '), 'long press = right click, no left click');

  sent.length = 0;
  handlers.touchstart(ev([t(100, 100), t(200, 100)], undefined, 3000));
  handlers.touchmove(ev([t(100, 80), t(200, 80)]));
  handlers.touchend(ev([], [t(100, 80)], 3400));
  eq(sent.join(' '), hex.enc(I.encodeWheel(0, -80)), 'fingers up = scroll down');

  sent.length = 0;
  handlers.touchstart(ev([t(100, 100), t(200, 100)], undefined, 4000));
  handlers.touchend(ev([], [t(100, 100)], 4100));
  eq(sent.join(' '), [btn(true, 2), btn(false, 2)].join(' '), 'two-finger tap = right click');
});

await test('phone keyboard: typing, corrections and backspace become text and keys', () => {
  const sent = [];
  const channel = { readyState: 'open', send: (d) => sent.push(d) };
  const on = {};
  const box = { value: '', dataset: {}, addEventListener: (t, f) => { on[t] = f; }, setSelectionRange() {}, focus() {}, blur() {} };
  I.attachKeyboard(box, channel);
  const base = box.value;
  const type = (v) => { box.value = base + v; on.input(); };
  const read = () => sent.splice(0).map((d) => d[0] === 13 ? `text:${new TextDecoder().decode(d.slice(3))}` : d[0] === 10 && d[1] ? 'Backspace' : '').filter(Boolean);
  type('h'); type('hi');
  eq(read().join(','), 'text:h,text:i', 'letters');
  type('hk'); eq(read().join(','), 'Backspace,text:k', 'autocorrect replaces the end');
  type('hk é\n'); eq(read().join(','), 'text: é\n', 'accents and Enter');
  box.value = base.slice(1); on.input();
  eq(read().join(','), 'Backspace,Backspace,Backspace,Backspace,Backspace,Backspace', 'backspace past what was typed still reaches the PC');
  eq(box.value, base, 'box reset');
  eq(hex.enc(I.encodeText('é\n')), '0d0300c3a90a', 'text layout matches Rust');
});

await test('connection: failed offer closes its peer', async () => {
  const { makePeer } = await import('../js/connect.js');
  let closed = false;
  globalThis.RTCPeerConnection = class {
    addTransceiver() { throw new Error('failed preparation'); }
    close() { closed = true; }
  };
  try {
    await makePeer([], 10).catch((e) => eq(e.message, 'failed preparation', 'failure reported'));
    eq(closed, true, 'peer closed');
  } finally {
    delete globalThis.RTCPeerConnection;
  }
});

await test('connection: a late public candidate reaches the host encrypted once', async () => {
  const { connect } = await import('../js/connect.js');
  const line = 'candidate:1 1 udp 123 198.51.100.2 45001 typ srflx raddr 0.0.0.0 rport 0';
  const relays = N.DEFAULT_RELAYS.splice(0);
  const original = { ready: N.RelayPool.prototype.ready, publish: N.RelayPool.prototype.publish };
  const late = [];
  let response;
  globalThis.RTCPeerConnection = class extends EventTarget {
    iceGatheringState = 'complete';
    addTransceiver() { return {}; }
    createDataChannel() { return {}; }
    createOffer() { return { sdp: 'v=0\r\n' }; }
    setLocalDescription(offer) { this.localDescription = offer; }
    setRemoteDescription() { this.localDescription.sdp += 'a=' + line + '\r\n'; }
    close() { this.connectionState = 'closed'; this.dispatchEvent(new Event('connectionstatechange')); }
  };
  globalThis.RTCRtpReceiver = {};
  N.RelayPool.prototype.ready = async () => 1;
  N.RelayPool.prototype.publish = async function (ev) {
    const m = JSON.parse(ev.content);
    const sid = P.b64.dec(m.sid);
    const reply = (body) => this.onEvent({ pubkey: 'test-host', content: JSON.stringify({ v: 1, sid: m.sid, ...body }) });
    if (m.t === 'hello') {
      response = P.respond(v.pc_code, v.password, sid, P.b64.dec(m.ya), P.randomBytes(64));
      reply({ t: 'ack', yb: P.b64.enc(response.ybBytes), tag: P.b64.enc(response.keys.tagH) });
    } else if (m.t === 'offer') {
      const answer = await P.seal(response.keys.kH2b, P.aad('h2b', sid), new TextEncoder().encode('v=0'));
      reply({ t: 'answer', sdp: P.b64.enc(answer) });
    } else if (m.t === 'candidate') {
      late.push(P.open(response.keys.kB2h, P.aad('b2h-ice', sid), P.b64.dec(m.ice)));
    }
  };
  let session;
  try {
    session = await connect(v.pc_code, v.password, () => {});
    session.pc.dispatchEvent(Object.assign(new Event('icecandidate'), { candidate: { candidate: line } }));
    for (let i = 0; !late.length && i < 50; i++) await new Promise((resolve) => setTimeout(resolve, 5));
    eq(late.length, 1, 'one late candidate');
    eq(new TextDecoder().decode(await late[0]), line, 'sealed candidate');
  } finally {
    session?.pc.close();
    Object.assign(N.RelayPool.prototype, original);
    N.DEFAULT_RELAYS.push(...relays);
    delete globalThis.RTCPeerConnection;
    delete globalThis.RTCRtpReceiver;
  }
});

await test('sharing: revocation clears a pending copy and refusal stops an upload', async () => {
  const { attachShare } = await import('../js/share.js');
  const ctl = Object.assign(new EventTarget(), { readyState: 'open', bufferedAmount: 2 ** 20 });
  const sent = [];
  ctl.send = (data) => sent.push(typeof data === 'string' ? JSON.parse(data) : data);
  const ui = { root: new EventTarget(), drop: { dataset: {} }, filesButton: {}, fileInput: {}, toast() {} };
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  let writes = 0;
  const clipboard = { async writeText() { writes++; throw new Error('focus required'); } };
  Object.defineProperty(globalThis, 'navigator', { configurable: true, value: { clipboard } });
  const share = attachShare(ctl, null, ui);
  const receive = (msg) => ctl.onmessage({ data: JSON.stringify(msg) });
  try {
    receive({ t: 'perm', clip: true, files: true });
    receive({ t: 'clip', text: 'sample' });
    receive({ t: 'perm', clip: false, files: true });
    await share.onGesture();
    eq(writes, 1, 'no second clipboard write');
    let reads = 0;
    ui.fileInput.files = [{ name: 'large', size: 123456, slice() { reads++; } }];
    ui.fileInput.onchange();
    receive({ t: 'deny', id: sent[0].id });
    await new Promise((resolve) => setImmediate(resolve));
    eq(reads, 0, 'refusal cancels the blocked read');
    eq(sent.at(-1).t, 'cancel', 'cancel without end');
  } finally {
    share.stop();
    if (previous) Object.defineProperty(globalThis, 'navigator', previous);
    else delete globalThis.navigator;
  }
});

console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
