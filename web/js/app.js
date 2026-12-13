// Anywhere web client: the page people open on any laptop.

import { connect, describeNetwork } from './connect.js';
import { attachInput, attachKeyboard, attachTouch, enterPlayMode } from './input.js';
import { startStats } from './stats.js';
import { attachShare } from './share.js';
import { runLoader, startOrbit } from './look.js';

const $ = (id) => document.getElementById(id);
const REMEMBER_KEY = 'anywhere.code';

runLoader();
const orbit = startOrbit();
const dock = (text, live = false) => { $('dock-state').textContent = text; $('dock-state').classList.toggle('live', live); };

// ---------- connect screen ----------
const store = {
  get: () => { try { return localStorage.getItem(REMEMBER_KEY) || ''; } catch (_) { return ''; } },
  set: (v) => { try { v ? localStorage.setItem(REMEMBER_KEY, v) : localStorage.removeItem(REMEMBER_KEY); } catch (_) {} },
};

// Show the PC code as 482-913-007 while typing.
$('code').addEventListener('input', (e) => {
  const d = e.target.value.replace(/\D/g, '').slice(0, 9);
  e.target.value = d.replace(/(\d{3})(?=\d)/g, '$1-');
});
// Code may come from a link: …/#482913007 (never the password).
const fromHash = location.hash.replace(/\D/g, '').slice(0, 9);
const remembered = store.get();
$('code').value = (fromHash || remembered).replace(/(\d{3})(?=\d)/g, '$1-');
$('remember').checked = !!remembered;
(($('code').value.length === 11) ? $('password') : $('code')).focus();

if (!window.RTCPeerConnection || !window.isSecureContext) {
  $('compat').hidden = false;
  $('compat').textContent = 'This browser cannot do this. Use a recent Chrome, Edge or Firefox.';
}

function step(text, bad = false) {
  $('step').textContent = text;
  $('step').classList.toggle('bad', bad);
}

// ---------- "How to fix this" ----------
// What the last failed try learned: the PC's plan, whether it has a relay.
let failed = null;

function showFix() {
  if (!failed) return;
  $('fix-title').textContent = failed.kind === 'norelay' ? 'Relay unavailable' : 'No working connection';
  $('fix-why').textContent = failed.network || 'The PC answered, but the connection could not be established.';
  const ready = failed.relayOk;
  $('relay-text').textContent = ready
    ? 'Your PC has a relay ready. The stream then goes through Cloudflare\'s relay server, still encrypted end to end (the relay cannot see it).'
    : failed.why || 'On the PC, stop sharing and choose Shared or My Cloudflare under Connection.';
  $('try-relay').hidden = !ready;
  $('fix').showModal();
}
$('fix-open').onclick = showFix;
$('fix-close').onclick = () => $('fix').close();
$('try-relay').onclick = () => { $('fix').close(); start({ relay: true }); };

// Prefer the configured relay on retry. Otherwise retry direct once.
async function start({ relay = false, harder = false, previousWhy = '' } = {}) {
  const code = $('code').value, password = $('password').value.trim();
  if (!password) return step('Type the password shown on your PC.', true);
  store.set($('remember').checked ? code.replace(/\D/g, '') : '');
  $('go').disabled = true;
  $('fix-open').hidden = true;
  orbit.set('connecting');
  dock('Connecting');
  let session = null;
  try {
    session = await connect(code, password, (t) => step(t), { wantRelay: relay, harder });
    await play(session);
    $('password').value = ''; // kept until now, for "Try through the relay"
    failed = null;
  } catch (err) {
    // No path on the first try. With a relay on the PC: direct and the relay
    // together at once (the PC's relay works even where UDP is blocked).
    // Without one: one more direct try, guessing ports harder.
    if (err.kind === 'nopath' && !relay && !harder) {
      if (session?.relayOk) {
        step('No direct path yet; trying direct and the relay together…');
        return await start({ relay: true });
      }
      step('No direct path yet; trying harder…');
      return await start({ harder: true, previousWhy: session?.why });
    }
    step(err.message || String(err), true);
    orbit.set('idle');
    dock('Not connected');
    if (['nopath', 'norelay', 'relayfail'].includes(err.kind)) {
      failed = { kind: err.kind, plan: session?.plan, relayOk: !previousWhy && err.kind !== 'norelay' && !!session?.relayOk,
                 why: err.kind === 'norelay' ? err.message : previousWhy || session?.why || '', network: err.network };
      $('fix-open').hidden = false;
      if (err.kind === 'norelay') showFix();
    }
  } finally {
    $('go').disabled = false;
  }
}
$('form').addEventListener('submit', (e) => { e.preventDefault(); start(); });

// ---------- player ----------
async function play({ pc, fast, reliable, ctl, plan, relayOk }) {
  const video = $('video');
  // Take the tracks from the receivers: they exist from the moment the
  // transceivers were added, while `ontrack` already fired during connect()
  // (before this function ran), so listening for it here would miss them.
  const receivers = pc.getReceivers().filter((r) => r.track);
  for (const r of receivers) {
    // Ask the browser to show frames as soon as they are decoded.
    try { r.jitterBufferTarget = 0; } catch (_) {}
  }
  video.srcObject = new MediaStream(receivers.map((r) => r.track));

  try {
    await new Promise((resolve, reject) => {
      const fail = () => {
        const network = describeNetwork(pc.localDescription?.sdp);
        const e = new Error(plan === 'relay'
          ? 'The relay did not get through either. Try again, or another network.'
          : 'Your PC answered, but no direct path works between the two networks. ' + network);
        e.kind = plan === 'relay' ? 'relayfail' : 'nopath';
        e.network = network;
        return e;
      };
      // Direct tries give up sooner; the relay gets longer (TLS and two relays).
      const directMs = plan === 'uncertain' && relayOk ? 8000 : 18000;
      const t = setTimeout(() => reject(fail()), plan === 'relay' ? 25000 : directMs);
      const check = () => {
        if (!['connected', 'failed', 'closed'].includes(pc.connectionState)) return;
        clearTimeout(t);
        pc.removeEventListener('connectionstatechange', check);
        if (pc.connectionState === 'connected') resolve();
        else reject(fail());
      };
      pc.addEventListener('connectionstatechange', check);
      check();
    });
  } catch (e) {
    try {
      const report = await pc.getStats();
      const pairs = new Set();
      let relayFound = false;
      report.forEach((stat) => {
        if (stat.type === 'local-candidate' && stat.candidateType === 'relay') relayFound = true;
        if (stat.type !== 'candidate-pair') return;
        const local = report.get(stat.localCandidateId)?.candidateType;
        const remote = report.get(stat.remoteCandidateId)?.candidateType;
        pairs.add(`${local || '?'} → ${remote || '?'} (${stat.state})`);
      });
      if (pairs.size) e.network += ' ICE: ' + [...pairs].join(', ') + '.';
      if (plan === 'relay' && !relayFound) e.network += ' The browser obtained no TURN address.';
    } catch (_) {}
    try { pc.close(); } catch (_) {}
    video.srcObject = null;
    throw e;
  }

  orbit.set('connected');
  dock('Connected', true);
  $('connect').hidden = true;
  $('player').hidden = false;
  step('');
  video.muted = false; // the Connect click allows sound
  video.play().catch(() => { video.muted = true; video.play(); });

  let tip;
  const toast = (text) => {
    $('toast').textContent = text; $('toast').hidden = false;
    clearTimeout(tip); tip = setTimeout(() => { $('toast').hidden = true; }, 4000);
  };
  const share = attachShare(ctl, video, {
    root: $('player'), drop: $('drop'), toast, filesButton: $('send-files'), fileInput: $('file-input'),
  });
  const events = new AbortController();
  const { signal } = events;
  const stopInput = attachInput(video, fast, reliable, share);
  $('sound').onclick = () => {
    video.muted = !video.muted;
    if (!video.muted) video.play().catch(() => {});
    $('sound').textContent = video.muted ? 'Sound off' : 'Sound on';
  };
  $('sound').textContent = video.muted ? 'Sound off' : 'Sound on';
  video.addEventListener('volumechange', () => { $('sound').textContent = video.muted ? 'Sound off' : 'Sound on'; }, { signal });
  const touch = matchMedia('(pointer: coarse)').matches || navigator.maxTouchPoints > 0;
  $('player').classList.toggle('touch', touch);
  const stopTouch = attachTouch(video, reliable);
  const kbd = attachKeyboard($('kbd'), reliable);
  let last = {};
  const stopStats = startStats(pc, (s) => {
    last = s;
    $('path').textContent = s.path || '…';
    $('ping').textContent = s.rttMs != null ? `${Math.round(s.rttMs)} ms` : '';
    $('stats').textContent =
      `${s.size || ''} · ${(s.fps || 0).toFixed(0)} fps · ${(s.mbps || 0).toFixed(1)} Mbit/s\n` +
      `decode ${(s.decodeMs || 0).toFixed(1)} ms${s.hw ? ' (hardware)' : ''} · lost ${s.lost ?? 0}\n` +
      `path ${s.path || '?'} · round trip ${s.rttMs != null ? s.rttMs.toFixed(0) : '?'} ms`;
  });

  // Bar hides while playing; shows on mouse move when the mouse is free.
  let idle;
  const wake = () => {
    $('bar').classList.remove('idle');
    clearTimeout(idle);
    idle = setTimeout(() => $('bar').classList.add('idle'), 2500);
  };
  document.addEventListener('mousemove', () => { if (!document.pointerLockElement) wake(); }, { signal });
  wake();
  document.addEventListener('pointerlockchange', () => {
    $('hint').textContent = document.pointerLockElement
      ? 'Hold Esc to free the mouse'
      : 'Click the picture to control your PC';
  }, { signal });
  if (touch) {
    $('hint').textContent = 'Tap to click · hold to right click · two fingers to scroll';
    setTimeout(() => { $('hint').textContent = ''; }, 6000);
  }
  $('menu').onclick = () => wake();
  $('keyboard').onclick = () => { if (kbd.isOpen()) kbd.close(); else kbd.open(); wake(); };

  $('fullscreen').onclick = async () => {
    if (document.fullscreenElement || document.webkitFullscreenElement) {
      (document.exitFullscreen || document.webkitExitFullscreen)?.call(document);
      return;
    }
    if (!(await enterPlayMode(document.documentElement)) && touch) {
      $('hint').textContent = 'This browser has no full screen. On iPhone: Share > Add to Home Screen, then open it from there.';
      setTimeout(() => { $('hint').textContent = ''; }, 7000);
    }
  };
  $('toggle-stats').onclick = () => { $('stats').hidden = !$('stats').hidden; };
  let reconnectTimer;
  let ended = false;
  const end = (msg) => {
    if (ended) return;
    ended = true;
    clearTimeout(reconnectTimer);
    clearTimeout(tip);
    clearTimeout(idle);
    $('toast').hidden = true;
    pc.removeEventListener('connectionstatechange', onState);
    events.abort();
    stopInput(); stopStats(); stopTouch(); kbd.stop(); share.stop();
    try { pc.close(); } catch (_) {}
    video.srcObject = null;
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    $('player').hidden = true;
    $('connect').hidden = false;
    orbit.set('idle');
    dock('Not connected');
    step(msg || 'Disconnected.', !!msg);
  };
  $('disconnect').onclick = () => end();
  const lost = () => end(last.path ? 'The connection to your PC was lost.' : 'Could not keep the connection.');
  const onState = () => {
    if (['failed', 'closed'].includes(pc.connectionState)) return lost();
    if (pc.connectionState === 'disconnected' && !reconnectTimer) {
      toast('Reconnecting…');
      clearTimeout(tip);
      reconnectTimer = setTimeout(lost, 10000);
    } else if (pc.connectionState === 'connected' && reconnectTimer) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
      toast('Reconnected');
    }
  };
  pc.addEventListener('connectionstatechange', onState);
  onState();
}
