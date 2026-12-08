# Anywhere for Mac

Use this Mac from any browser, anywhere. Nothing to install on the other laptop.
Needs macOS 13 or newer on an Apple Silicon Mac (M1 or later).

## On this Mac

1. Unzip and drag **Anywhere.app** to **Applications**.
2. Open it. The first time, macOS says it cannot check the app (it is free and
   not paid-signed by Apple):
   - macOS 15 and newer: open **System Settings > Privacy & Security**, scroll
     down and click **Open Anyway** next to Anywhere, then confirm.
   - macOS 13–14: right-click Anywhere.app, choose **Open**, then **Open**.
3. macOS asks for two permissions. Allow both, **before you leave home**:
   - **Screen & System Audio Recording**, so the browser sees the screen and
     hears the sound. After switching it on, quit and reopen Anywhere.
   - **Accessibility**, so the browser can move the mouse and type.

   If you missed a prompt, the Anywhere window shows **Open Settings** next to
   anything still missing.
4. The window shows the web page to open, your **PC code** and your
   **password**.

Leave Anywhere running (the window can be minimised) while you are away.
Closing the window stops it. To keep the Mac awake, turn on **System Settings >
Displays > Advanced > Prevent automatic sleeping when the display is off**
(or Energy settings on older macOS).

## On the other laptop

Open the web page in Chrome or Edge, type the PC code and the password, and
click **Connect**. Keys follow the Mac's layout: the Windows key on a PC
keyboard acts as **Command**.

## If both networks are strict

Most connections go direct. Some networks make that hard or impossible:
"strict" ones (a new public port for every destination: phone hotspots, a
laptop sharing its connection, many 4G/5G networks) and networks that block
UDP (often school and office lines). Anywhere tries in order:

1. **Direct** (and, when only one side is strict, a little port guessing).
2. If a relay is chosen and a plain direct path is not certain (or the first
   try failed): **direct and the relay together**, in one try. The connection
   stays direct when it can. Both the browser and the PC reach Cloudflare's
   relay over the secure web port (TLS 443), so this works even where UDP is
   blocked. Choose the relay at the top of the Anywhere window, under
   **Connection**:
   - **Direct**: no relay.
   - **My Cloudflare**: your own free Cloudflare key. The
     **Set up my Cloudflare** button shows the steps; the choice switches only
     once Cloudflare accepts the key.
   - **Shared**: free, with a monthly limit per PC.

   The choice is kept when Anywhere restarts. To change it, click
   **Stop sharing** first; then choose and start sharing again. The stream
   stays encrypted end to end; the relay cannot see it.
3. Without a relay, one more direct try with more port guessing.
4. Or remove the cause: turn on **IPv6** in the home router (the **Router tips**
   button shows how). IPv6 connects directly even between strict networks.

## Good to know

- Anywhere starts with sharing **off**: click **Start sharing** at the bottom
  of the window before you leave. **Stop sharing** turns access off again.
- **Updates:** when a new version is out, the window shows **Update now**.
  Anywhere downloads it, checks it is signed like the running app, replaces
  itself and restarts, keeping its permissions, sharing and relay choice. This
  works from 0.1.5 on; going from 0.1.4 or older to 0.1.5 is by hand, once.
- If the switches in Privacy & Security look on but Anywhere says "Not
  allowed" (after installing an update by hand), select Anywhere, remove it
  with **−**, add it again with **+** (from Applications), then restart
  Anywhere. Do this in both Screen & System Audio Recording and Accessibility.
- Always open Anywhere from **Applications**, not from Downloads: a copy
  opened from Downloads runs from a hidden place and permissions may not stick.
- Settings and the log: `~/Library/Application Support/Anywhere/`.
- To remove Anywhere: delete the app, that folder, and its entries in
  Privacy & Security.
