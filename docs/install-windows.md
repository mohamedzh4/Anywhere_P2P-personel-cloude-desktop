# Everywhere for Windows

Use this PC from any browser, anywhere. Nothing to install on the other laptop.

## On this PC

1. Unzip and double-click **Everywhere.exe**. The Everywhere window opens.
2. If Windows asks about the firewall, tick **Private** and **Public**
   networks, then click **Allow access**.
3. The window shows three things:
   - the web page to open (https://mohamedzh4.github.io/Everywhere_P2P-personel-cloude-desktop/)
   - your **PC code** (like `482-913-007`)
   - your **password** (like `k7mq-2xpn-r4dw`)

Leave the window open (minimised is fine) while you are away. Closing it stops
Everywhere. Double-clicking Everywhere.exe again just brings the window back.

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
- **Keep the password secret.** The PC code is only an address. After 5 wrong
  passwords your PC slows down answers; after 20 in a day it stops answering
  until you click **Unlock** in the window.
- **Some networks block direct connections** (some universities, some hotels).
  Everywhere then says so. A phone hotspot usually works.
- **Sound** needs Windows' output at 48 000 Hz (Sound settings > your speakers >
  Properties > Advanced).
- **Programs running as administrator, the lock screen and UAC prompts** cannot
  be controlled yet.
- Settings are in `%APPDATA%\Everywhere\config.json`, the log of the last run
  in `%APPDATA%\Everywhere\everywhere.log`. To remove Everywhere, delete the
  unzipped folder and `%APPDATA%\Everywhere`.
