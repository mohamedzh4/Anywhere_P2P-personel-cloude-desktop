// Keyboard, mouse and wheel capture, sent to the host over two data channels:
//   "fast"     unordered, no resend: mouse movement (latest wins, batched)
//   "reliable" ordered: keys, buttons, wheel, release-all
// Byte layout (little-endian) is shared with host/src/input.rs:
//   1  move    i16 dx, i16 dy       (relative, pointer locked)
//   2  abs     u16 x, u16 y         (0..65535 across the video)
//   3  wheel   i16 dx, i16 dy
//   10 key     u8 down, u8 len, utf8 KeyboardEvent.code
//   11 button  u8 down, u8 button  (0 left, 1 middle, 2 right, 3 back, 4 forward)
//   12 release all keys and buttons (focus lost)
//   13 text    u16 len, utf8 text  (phone keyboards; "\n" presses Enter)

const enc = new TextEncoder();

export function encodeMove(dx, dy) {
  const b = new DataView(new ArrayBuffer(5));
  b.setUint8(0, 1); b.setInt16(1, dx, true); b.setInt16(3, dy, true);
  return new Uint8Array(b.buffer);
}
export function encodeAbs(x, y) {
  const b = new DataView(new ArrayBuffer(5));
  b.setUint8(0, 2); b.setUint16(1, x, true); b.setUint16(3, y, true);
  return new Uint8Array(b.buffer);
}
export function encodeWheel(dx, dy) {
  const b = new DataView(new ArrayBuffer(5));
  b.setUint8(0, 3); b.setInt16(1, dx, true); b.setInt16(3, dy, true);
  return new Uint8Array(b.buffer);
}
export function encodeKey(down, code) {
  const c = enc.encode(code).slice(0, 255);
  const out = new Uint8Array(3 + c.length);
  out[0] = 10; out[1] = down ? 1 : 0; out[2] = c.length; out.set(c, 3);
  return out;
}
export function encodeButton(down, button) {
  return new Uint8Array([11, down ? 1 : 0, button]);
}
export const RELEASE_ALL = new Uint8Array([12]);
export function encodeText(text) {
  let t = enc.encode(text);
  if (t.length > 6000) t = t.slice(0, 6000);
  const out = new Uint8Array(3 + t.length);
  out[0] = 13; out[1] = t.length & 255; out[2] = t.length >> 8; out.set(t, 3);
  return out;
}

/** Where a point of the page falls on the picture (0..1), letterbox aware. */
function onPicture(video, clientX, clientY) {
  const r = video.getBoundingClientRect();
  const vw = video.videoWidth || r.width, vh = video.videoHeight || r.height;
  const s = Math.min(r.width / vw, r.height / vh);
  const pw = vw * s, ph = vh * s, ox = r.left + (r.width - pw) / 2, oy = r.top + (r.height - ph) / 2;
  return { x: (clientX - ox) / pw, y: (clientY - oy) / ph };
}
const toAbs = ({ x, y }) => encodeAbs(Math.round(Math.max(0, Math.min(1, x)) * 65535), Math.round(Math.max(0, Math.min(1, y)) * 65535));

const clamp16 = (v) => Math.max(-32768, Math.min(32767, Math.round(v)));

/**
 * Wire input on `video` to the two channels. Mouse motion is summed and sent
 * once per animation frame-ish tick (every 4 ms), like Moonlight's batching:
 * fewer packets, no queue building up, nothing lost.
 */
export function attachInput(video, fast, reliable, hooks = {}) {
  let dx = 0, dy = 0;
  // While the browser's clipboard goes to the PC (Ctrl/Cmd+V), later keys
  // wait behind it so the PC pastes the new text, in the right order.
  let gate = null;
  const down = new Set();
  const send = (ch, data) => { if (ch.readyState === 'open') ch.send(data); };
  const locked = () => document.pointerLockElement === video;

  const flush = setInterval(() => {
    if (dx || dy) {
      send(fast, encodeMove(clamp16(dx), clamp16(dy)));
      dx = 0; dy = 0;
    }
  }, 4);

  const onMove = (e) => {
    if (locked()) { dx += e.movementX; dy += e.movementY; return; }
    // Map to the visible picture inside the letterboxed element.
    const p = onPicture(video, e.clientX, e.clientY);
    if (p.x < 0 || p.x > 1 || p.y < 0 || p.y > 1) return;
    send(fast, toAbs(p));
  };
  const onDown = (e) => {
    hooks.onGesture?.();
    if (!locked()) {
      // First click captures the mouse (raw movement for games).
      video.requestPointerLock?.({ unadjustedMovement: true })?.catch?.(() => video.requestPointerLock());
    }
    send(reliable, encodeButton(true, e.button)); e.preventDefault();
  };
  const onUp = (e) => { send(reliable, encodeButton(false, e.button)); e.preventDefault(); };
  const onWheel = (e) => {
    // Browsers report pixels or lines; normalise to Windows' 120 per notch.
    const k = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 120 * 3 : 1;
    send(reliable, encodeWheel(clamp16(e.deltaX * k), clamp16(-e.deltaY * k)));
    e.preventDefault();
  };
  const onKey = (e) => {
    if (e.target?.dataset?.phoneKeyboard) return; // typed through attachKeyboard
    if (!locked() && document.fullscreenElement == null) return; // not playing
    const isDown = e.type === 'keydown';
    if (isDown && e.repeat) { e.preventDefault(); return; } // host OS does its own repeat
    if (isDown) down.add(e.code); else down.delete(e.code);
    const key = encodeKey(isDown, e.code);
    e.preventDefault();
    if (isDown) hooks.onGesture?.();
    const paste = isDown && e.code === 'KeyV' && (e.ctrlKey || e.metaKey) && hooks.beforePaste;
    if (!paste && !gate) { send(reliable, key); return; }
    const g = (gate || Promise.resolve())
      .then(() => paste && hooks.beforePaste()).catch(() => {})
      .then(() => send(reliable, key));
    gate = g;
    g.then(() => { if (gate === g) gate = null; });
  };
  const releaseAll = () => { down.clear(); send(reliable, RELEASE_ALL); };

  const events = new AbortController();
  const { signal } = events;
  video.addEventListener('mousemove', onMove, { signal });
  document.addEventListener('mousemove', (e) => { if (locked()) onMove(e); }, { signal });
  video.addEventListener('mousedown', onDown, { signal });
  video.addEventListener('mouseup', onUp, { signal });
  video.addEventListener('wheel', onWheel, { passive: false, signal });
  video.addEventListener('contextmenu', (e) => e.preventDefault(), { signal });
  window.addEventListener('keydown', onKey, { capture: true, signal });
  window.addEventListener('keyup', onKey, { capture: true, signal });
  window.addEventListener('blur', releaseAll, { signal });
  document.addEventListener('visibilitychange', () => { if (document.hidden) releaseAll(); }, { signal });
  document.addEventListener('pointerlockchange', () => { if (!locked()) releaseAll(); }, { signal });

  return () => { events.abort(); clearInterval(flush); };
}

/**
 * Fullscreen + Keyboard Lock, so Esc, Alt+Tab, Win reach the game
 * (Chrome/Edge). On phones also turns the picture sideways when it can.
 * Resolves false where the browser has no full screen (iPhone Safari).
 */
export async function enterPlayMode(el) {
  const go = el.requestFullscreen || el.webkitRequestFullscreen;
  if (!go) return false;
  try { await go.call(el, { navigationUI: 'hide' }); } catch (_) { return false; }
  try { await navigator.keyboard?.lock?.(); } catch (_) {}
  try { await screen.orientation?.lock?.('landscape'); } catch (_) {}
  return true;
}

/**
 * Touch, like a touch screen PC: tap = click where the finger is, drag =
 * hold and drag, long press = right click, two fingers = scroll (a quick
 * two-finger tap is a right click too). Moves go on the ordered channel so a
 * click never lands before the pointer has arrived.
 */
export function attachTouch(video, reliable) {
  const send = (data) => { if (reliable.readyState === 'open') reliable.send(data); };
  const LONG_MS = 550, SLOP = 10;
  let one = null;   // { x, y, at, dragging, done, timer }
  let two = null;   // { y, x, at, moved }
  let lastTap = null; // { p, at, x, y }: a second tap close by reuses the point (double click)
  let wheel = { x: 0, y: 0 };
  const click = (button) => { send(encodeButton(true, button)); send(encodeButton(false, button)); };
  const mid = (t) => ({ x: (t[0].clientX + t[1].clientX) / 2, y: (t[0].clientY + t[1].clientY) / 2 });

  const start = (e) => {
    e.preventDefault();
    const t = e.touches;
    if (t.length === 1) {
      const c = t[0];
      let p = onPicture(video, c.clientX, c.clientY);
      if (lastTap && e.timeStamp - lastTap.at < 350 && Math.hypot(c.clientX - lastTap.x, c.clientY - lastTap.y) < 24) p = lastTap.p;
      send(toAbs(p));
      one = { x: c.clientX, y: c.clientY, p, at: e.timeStamp, dragging: false, done: false };
      one.timer = setTimeout(() => {
        if (one && !one.dragging) { one.done = true; click(2); globalThis.navigator?.vibrate?.(25); }
      }, LONG_MS);
    } else if (t.length === 2) {
      if (one) {
        clearTimeout(one.timer);
        if (one.dragging) send(encodeButton(false, 0));
        one = null;
      }
      two = { ...mid(t), at: e.timeStamp, moved: false };
      wheel = { x: 0, y: 0 };
    }
  };
  const move = (e) => {
    e.preventDefault();
    const t = e.touches;
    if (one && t.length === 1) {
      const c = t[0];
      if (!one.dragging && !one.done && Math.hypot(c.clientX - one.x, c.clientY - one.y) > SLOP) {
        clearTimeout(one.timer);
        one.dragging = true;
        send(encodeButton(true, 0)); // press where the finger went down, then drag
      }
      if (one.dragging) send(toAbs(onPicture(video, c.clientX, c.clientY)));
    } else if (two && t.length === 2) {
      const m = mid(t);
      wheel.x += (m.x - two.x) * 4;
      wheel.y += (m.y - two.y) * 4;
      if (Math.abs(m.x - two.x) + Math.abs(m.y - two.y) > 2) two.moved = true;
      two.x = m.x; two.y = m.y;
      const dx = Math.trunc(wheel.x), dy = Math.trunc(wheel.y);
      if (dx || dy) {
        // Natural scrolling: content follows the fingers.
        send(encodeWheel(clamp16(-dx), clamp16(dy)));
        wheel.x -= dx; wheel.y -= dy;
      }
    }
  };
  const end = (e) => {
    e.preventDefault();
    if (one && e.touches.length === 0) {
      clearTimeout(one.timer);
      if (one.dragging) send(encodeButton(false, 0));
      else if (!one.done) {
        click(0);
        const c = e.changedTouches[0];
        lastTap = { p: one.p, at: e.timeStamp, x: c.clientX, y: c.clientY };
      }
      one = null;
    }
    if (two && e.touches.length === 0) {
      if (!two.moved && e.timeStamp - two.at < 300) click(2);
      two = null;
    }
  };
  const opts = { passive: false };
  video.addEventListener('touchstart', start, opts);
  video.addEventListener('touchmove', move, opts);
  video.addEventListener('touchend', end, opts);
  video.addEventListener('touchcancel', end, opts);
  return () => {
    video.removeEventListener('touchstart', start, opts);
    video.removeEventListener('touchmove', move, opts);
    video.removeEventListener('touchend', end, opts);
    video.removeEventListener('touchcancel', end, opts);
  };
}

/**
 * The phone's own keyboard, through a hidden text box. Phone keyboards send
 * characters (often whole words, with corrections), not key positions, so
 * what changed in the box is sent: removed characters as Backspace, new
 * ones as text. The box always starts with two placeholders, so Backspace
 * still works when nothing was typed yet.
 */
export function attachKeyboard(box, reliable) {
  const send = (data) => { if (reliable.readyState === 'open') reliable.send(data); };
  const BASE = '\u200b\u200b';
  box.dataset.phoneKeyboard = '1';
  let prev = BASE, composing = false;
  const reset = () => { box.value = BASE; prev = BASE; try { box.setSelectionRange(BASE.length, BASE.length); } catch (_) {} };
  const onInput = () => {
    const a = Array.from(prev), b = Array.from(box.value);
    let p = 0;
    while (p < a.length && p < b.length && a[p] === b[p]) p++;
    for (let i = 0; i < a.length - p; i++) { send(encodeKey(true, 'Backspace')); send(encodeKey(false, 'Backspace')); }
    const added = b.slice(p).join('');
    if (added) send(encodeText(added));
    prev = box.value;
    if (!composing && (!box.value.startsWith(BASE) || b.length > 40)) reset();
  };
  const events = new AbortController();
  box.addEventListener('input', onInput, { signal: events.signal });
  box.addEventListener('compositionstart', () => { composing = true; }, { signal: events.signal });
  box.addEventListener('compositionend', () => { composing = false; onInput(); }, { signal: events.signal });
  box.addEventListener('focus', reset, { signal: events.signal });
  reset();
  return {
    open: () => { reset(); box.focus({ preventScroll: true }); },
    close: () => box.blur(),
    stop: () => { events.abort(); box.blur(); },
    isOpen: () => document.activeElement === box,
  };
}
