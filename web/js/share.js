// Clipboard and files with the PC, on the "ctl" data channel. The PC decides
// what is allowed (its window has a switch for each) and tells us with a
// "perm" message; the message layout is at the top of host/src/transfer.rs.

const CHUNK = 16 * 1024;
const HIGH = 1 << 20; // pause sending above this much queued
const MAX_FROM_PC = 2 * 1024 * 1024 * 1024;

/**
 * ui: { drop, toast(text), filesButton, fileInput }
 * Returns { beforePaste, onGesture, stop }.
 */
export function attachShare(ctl, video, ui) {
  let perm = { clip: false, files: false };
  let pendingClip = null; // PC text not yet written here (needs a click or key)
  let lastSentClip = null;
  let incoming = null;    // { id, name, size, got, parts }
  const queue = [];       // files waiting to go to the PC
  let sending = false;
  let nextId = 1;
  let active = null;
  let stopped = false;
  let clipVersion = 0;
  const waiting = new Map(); // id -> name, sent and waiting for "saved"

  const open = () => !stopped && ctl.readyState === 'open';
  const sendJson = (o) => { if (open()) ctl.send(JSON.stringify(o)); };
  ctl.bufferedAmountLowThreshold = HIGH / 2;

  const showPerm = () => {
    ui.filesButton.hidden = !perm.files;
    ui.drop.dataset.off = perm.files ? '' : '1';
  };
  showPerm();

  // ----- PC -> browser -----
  const writeClip = async () => {
    if (stopped || !perm.clip || pendingClip == null) return;
    const version = clipVersion;
    const text = pendingClip;
    try {
      await navigator.clipboard.writeText(text);
      if (version !== clipVersion) return;
      if (pendingClip === text) pendingClip = null;
      lastSentClip = text; // do not send it back on the next paste
    } catch (_) { /* needs focus or a click: tried again on the next one */ }
  };

  const save = (name, parts) => {
    const url = URL.createObjectURL(new Blob(parts));
    const a = document.createElement('a');
    a.href = url; a.download = name; a.rel = 'noopener';
    document.body.append(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  };

  ctl.binaryType = 'arraybuffer';
  ctl.onmessage = (e) => {
    if (typeof e.data !== 'string') {
      if (!incoming) return;
      incoming.got += e.data.byteLength;
      if (incoming.got > incoming.size || incoming.got > MAX_FROM_PC) { incoming = null; return; }
      incoming.parts.push(e.data);
      return;
    }
    let m;
    try { m = JSON.parse(e.data); } catch (_) { return; }
    switch (m.t) {
      case 'perm':
        perm = { clip: !!m.clip, files: !!m.files };
        if (!perm.clip) {
          clipVersion++;
          pendingClip = lastSentClip = null;
        }
        if (!perm.files) {
          queue.length = 0;
          incoming = null;
          active?.controller.abort();
        }
        showPerm();
        break;
      case 'clip':
        if (!perm.clip || typeof m.text !== 'string') break;
        pendingClip = m.text;
        writeClip().then(() => !stopped && perm.clip && ui.toast(pendingClip == null
          ? 'Copied from your PC'
          : 'Text copied on your PC: click or press a key here to bring it to this computer'));
        break;
      case 'file':
        if (!perm.files || m.size > MAX_FROM_PC) break;
        incoming = { id: m.id, name: String(m.name || 'file'), size: Number(m.size) || 0, got: 0, parts: [] };
        ui.toast(`Receiving ${incoming.name}…`);
        break;
      case 'end':
        if (incoming && incoming.id === m.id && incoming.got === incoming.size) {
          save(incoming.name, incoming.parts);
          sendJson({ t: 'received', id: m.id });
          ui.toast(`Received ${incoming.name}`);
        }
        incoming = null;
        break;
      case 'abort':
        if (incoming?.id === m.id) { ui.toast(`${incoming.name} stopped: ${m.why || 'files were switched off on the PC'}`); incoming = null; }
        break;
      case 'saved':
        ui.toast(`Saved on your PC: ${m.name}`);
        waiting.delete(m.id);
        break;
      case 'deny':
        if (active?.id === m.id) active.controller.abort();
        ui.toast(`${waiting.get(m.id) || 'File'} not sent: ${m.why || 'refused'}`);
        waiting.delete(m.id);
        break;
    }
  };

  // ----- browser -> PC -----
  const drain = (signal) => new Promise((resolve) => {
    if (signal.aborted || !open() || ctl.bufferedAmount < HIGH) return resolve();
    const finish = () => {
      ctl.removeEventListener('bufferedamountlow', finish);
      ctl.removeEventListener('close', finish);
      signal.removeEventListener('abort', finish);
      resolve();
    };
    ctl.addEventListener('bufferedamountlow', finish);
    ctl.addEventListener('close', finish);
    signal.addEventListener('abort', finish);
  });

  const pump = async () => {
    if (sending) return;
    sending = true;
    try {
      while (queue.length && open()) {
        const file = queue.shift();
        if (!perm.files) { ui.toast('Files are switched off on the PC'); queue.length = 0; break; }
        const id = nextId++;
        const controller = new AbortController();
        active = { id, controller };
        waiting.set(id, file.name);
        sendJson({ t: 'file', id, name: file.name, size: file.size });
        ui.toast(`Sending ${file.name}…`);
        const allowed = () => open() && perm.files && !controller.signal.aborted;
        try {
          for (let at = 0; at < file.size && allowed(); at += CHUNK) {
            await drain(controller.signal);
            if (!allowed()) break;
            const chunk = await file.slice(at, at + CHUNK).arrayBuffer();
            if (allowed()) ctl.send(chunk);
          }
          if (allowed()) sendJson({ t: 'end', id });
        } catch (_) {
          controller.abort();
          if (open()) ui.toast('A file could not be sent');
        } finally {
          active = null;
          if (controller.signal.aborted) {
            waiting.delete(id);
            sendJson({ t: 'cancel', id });
          }
        }
      }
    } finally {
      sending = false;
    }
  };

  const sendFiles = (files) => {
    const list = [...files].filter((f) => f.size >= 0 && !(f.size === 0 && f.type === '')); // skip folders
    if (!list.length) return;
    if (!perm.files) { ui.toast('Files are switched off on the PC. Allow them in the Anywhere window there.'); return; }
    queue.push(...list);
    pump();
  };

  // Drag files onto the picture.
  let depth = 0;
  const hasFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');
  const onEnter = (e) => { if (!hasFiles(e)) return; e.preventDefault(); depth++; ui.drop.hidden = false; };
  const onOver = (e) => { if (hasFiles(e)) e.preventDefault(); };
  const onLeave = (e) => { if (!hasFiles(e)) return; if (--depth <= 0) { depth = 0; ui.drop.hidden = true; } };
  const onDrop = (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault(); depth = 0; ui.drop.hidden = true;
    sendFiles(e.dataTransfer.files);
  };
  const root = ui.root;
  root.addEventListener('dragenter', onEnter);
  root.addEventListener('dragover', onOver);
  root.addEventListener('dragleave', onLeave);
  root.addEventListener('drop', onDrop);
  ui.filesButton.onclick = () => ui.fileInput.click();
  ui.fileInput.onchange = () => { sendFiles(ui.fileInput.files); ui.fileInput.value = ''; };

  return {
    /** Before Ctrl/Cmd+V goes to the PC: give it this browser's clipboard. */
    async beforePaste() {
      if (!perm.clip || !navigator.clipboard?.readText) return;
      try {
        const version = clipVersion;
        const text = await navigator.clipboard.readText();
        if (stopped || version !== clipVersion || !perm.clip) return;
        if (text && text !== lastSentClip && text.length <= 1_000_000) {
          lastSentClip = text;
          sendJson({ t: 'clip', text });
          // Give the PC a moment to put it on its clipboard before the keys arrive.
          await new Promise((r) => setTimeout(r, 60));
        }
      } catch (_) { /* refused by the browser: the PC pastes its own clipboard */ }
    },
    /** A click or key here: the moment browsers allow writing the clipboard. */
    onGesture: writeClip,
    stop() {
      stopped = true;
      clipVersion++;
      pendingClip = lastSentClip = null;
      active?.controller.abort();
      ctl.onmessage = null;
      ui.filesButton.onclick = ui.fileInput.onchange = null;
      waiting.clear();
      queue.length = 0; incoming = null;
      root.removeEventListener('dragenter', onEnter);
      root.removeEventListener('dragover', onOver);
      root.removeEventListener('dragleave', onLeave);
      root.removeEventListener('drop', onDrop);
      ui.drop.hidden = true;
    },
  };
}
