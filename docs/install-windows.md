# Anywhere for Windows

Use this PC from any browser, anywhere. Nothing to install on the other laptop.

## On this PC

1. Unzip and double-click **Anywhere.exe**. The Anywhere window opens.
2. If Windows asks about the firewall, tick **Private** and **Public**
   networks, then click **Allow access**.
3. The window shows three things:
   - the web page to open (https://mohamedzh4.github.io/Anywhere_P2P-personel-cloude-desktop/)
   - your **PC code** (like `482-913-007`)
   - your **password** (like `k7mq-2xpn-r4dw`)

Leave the window open (minimised is fine) while you are away. Closing it stops
Anywhere. Double-clicking Anywhere.exe again just brings the window back.

The window also shows who is connected (with a Disconnect button), whether your
network can be reached, and an activity log under **Activity**. If something
does not work, click **Copy log** and send it; it never contains the password.
The same page opens at `http://127.0.0.1:47800` on this PC only.

## On the other laptop

1. Open the web page in Chrome or Edge.
2. Type the PC code and the password, click **Connect**.
3. Click the picture to control your PC. **Full screen** sends keys like Esc and
   Alt+Tab to your PC; hold Esc to get the mouse back.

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
- **Keep the password secret.** The PC code is only an address. After 5 wrong
  passwords your PC slows down answers; after 20 in a day it stops answering
  until you click **Unlock** in the window.
- **Some networks block direct connections** (some universities, some hotels).
  Anywhere then says so. A phone hotspot usually works.
- **Sound** needs Windows' output at 48 000 Hz (Sound settings > your speakers >
  Properties > Advanced).
- **Programs running as administrator, the lock screen and UAC prompts** cannot
  be controlled yet.
- Settings are in `%APPDATA%\Anywhere\config.json`, the log of the last run
  in `%APPDATA%\Anywhere\anywhere.log`. To remove Anywhere, delete the
  unzipped folder and `%APPDATA%\Anywhere`.
