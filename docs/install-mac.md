# Everywhere for Mac

Use this Mac from any browser, anywhere. Nothing to install on the other laptop.
Needs macOS 13 or newer on an Apple Silicon Mac (M1 or later).

## On this Mac

1. Unzip and drag **Everywhere.app** to **Applications**.
2. Open it. The first time, macOS says it cannot check the app (it is free and
   not paid-signed by Apple):
   - macOS 15 and newer: open **System Settings > Privacy & Security**, scroll
     down and click **Open Anyway** next to Everywhere, then confirm.
   - macOS 13–14: right-click Everywhere.app, choose **Open**, then **Open**.
3. macOS asks for two permissions. Allow both, **before you leave home**:
   - **Screen & System Audio Recording**, so the browser sees the screen and
     hears the sound. After switching it on, quit and reopen Everywhere.
   - **Accessibility**, so the browser can move the mouse and type.

   If you missed a prompt, the Everywhere window shows **Open Settings** next to
   anything still missing.
4. The window shows the web page to open, your **PC code** and your
   **password**.

Leave Everywhere running (the window can be minimised) while you are away.
Closing the window stops it. To keep the Mac awake, turn on **System Settings >
Displays > Advanced > Prevent automatic sleeping when the display is off**
(or Energy settings on older macOS).

## On the other laptop

Open the web page in Chrome or Edge, type the PC code and the password, and
click **Connect**. Keys follow the Mac's layout: the Windows key on a PC
keyboard acts as **Command**.

## If both networks are strict

Most connections go direct. When the PC's network and the browser's are both
"strict" (a new public port for every destination: phone hotspots, many 4G/5G
networks, some home boxes), no direct path exists. Everywhere tries in order:

1. **Direct** (and, when only one side is strict, extra port guessing, which
   often gets through).
2. **Harder**, if that fails: port guessing on both sides at once (256 ports
   opened on the PC, 200 guesses for the browser, the browser's nearby ports
   tried).
3. **A relay**, when still no direct path works and you chose one. At the top of
   the Everywhere window, under **Connection**, choose:
   - **Direct** (the choice at every start): no relay.
   - **My Cloudflare**: your own free Cloudflare key. The
     **Set up my Cloudflare** button shows the steps; the choice switches only
     once a key is saved.
   - **Shared**: free, with a monthly limit per PC.

   To change it, click **Stop sharing** first; then choose and start sharing
   again.

   The stream stays encrypted end to end; the relay cannot see it.
4. Or remove the cause: turn on **IPv6** in the home router (the **Router tips**
   button shows how). IPv6 connects directly even between strict networks.

## Good to know

- Everywhere starts with sharing **off**: click **Start sharing** at the bottom
  of the window before you leave. **Stop sharing** turns access off again.
- **Updates:** when a new version is out, the window shows **Update now**.
  Everywhere downloads it, checks it is signed like the running app, replaces
  itself and restarts, keeping its permissions, sharing and relay choice. This
  works from 0.1.5 on; going from 0.1.4 or older to 0.1.5 is by hand, once.
- If the switches in Privacy & Security look on but Everywhere says "Not
  allowed" (after installing an update by hand), select Everywhere, remove it
  with **−**, add it again with **+** (from Applications), then restart
  Everywhere. Do this in both Screen & System Audio Recording and Accessibility.
- Always open Everywhere from **Applications**, not from Downloads: a copy
  opened from Downloads runs from a hidden place and permissions may not stick.
- Settings and the log: `~/Library/Application Support/Everywhere/`.
- To remove Everywhere: delete the app, that folder, and its entries in
  Privacy & Security.
