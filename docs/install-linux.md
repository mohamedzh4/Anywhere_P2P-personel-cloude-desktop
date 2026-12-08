# Anywhere for Linux

Use this computer from any browser, anywhere. Nothing to install on the other
laptop. Needs a 64-bit (x86-64) Linux desktop running **X11 (Xorg)**.

## Wayland or X11?

Most new desktops (Ubuntu 22.04+, Fedora) start in **Wayland**, which Anywhere
does not support yet. Check with:

```bash
echo $XDG_SESSION_TYPE
```

If it says `wayland`: log out, click the gear on the login screen, choose
**Ubuntu on Xorg** (or "GNOME on Xorg", "Plasma (X11)"), and log in again.

## On this computer

1. Unpack and start it:

   ```bash
   tar xzf Anywhere-*-linux-x64.tar.gz
   cd Anywhere-*/
   ./anywhere
   ```

2. The Anywhere page opens in your browser (only on this computer) with the
   web page to open elsewhere, your **PC code** and your **password**.
3. For sound, install the PulseAudio tools if they are missing
   (`sudo apt install pulseaudio-utils`; they work with PipeWire too).

Leave it running while you are away; stop it with Ctrl+C in the terminal.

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
- The firewall must allow UDP for the app (most desktops allow outgoing
  connections and their replies by default).
- Settings and the log: `~/.config/anywhere/`.
- To remove Anywhere: delete the folder and `~/.config/anywhere/`.
