# Everywhere's shared relay

A tiny Cloudflare Worker. When both networks are strict (both give a new
public port for every destination, as phone hotspots and many 4G/5G networks
do), no direct path exists and the stream must go through a TURN relay. An
Everywhere PC then asks this Worker for a short-lived Cloudflare TURN login
and hands it to the browser, sealed with the session key. Everything else
stays direct and never comes here.

The stream through the relay stays encrypted end to end (DTLS-SRTP between
the browser and the PC): Cloudflare passes packets it cannot read.

## Why the key is safe in an open-source project

The Cloudflare TURN key is a **Worker secret**: set once with `wrangler secret
put`, stored encrypted by Cloudflare, never in this repository, the app or
any file. The code is public; the key is not. Anyone may run their own copy
with their own key.

## Limits (so nobody can run up the bill)

The app is open source, so anyone can call this Worker. Limits bound the
damage. All are in `wrangler.toml`:

| Setting | Default | Meaning |
|---|---|---|
| `PER_PC_MONTH` | 10 | Logins per PC (random id) per month |
| `PER_PC_DAY` | 3 | Logins per PC per day |
| `PER_IP_DAY` | 3 | Logins per address per day (stored as a salted hash) |
| `ALL_DAY` / `ALL_MONTH` | 10 / 150 | Logins for everyone together |
| `TTL_SECONDS` | 3600 | A login works 1 h: the longest a relayed session lasts |
| `ENABLED` | yes | Anything else switches the shared relay off at once |

The stream is not slowed on the relay: it runs at the PC's normal bitrate (20
Mbit/s at most by default), so a 1 h session is at most about 9 GB. 150 logins
a month are then at most about 1,350 GB if every one ran the full hour at full
rate; Cloudflare's free allowance is 1,000 GB a month at the time of writing
(then about $0.05 per GB; check [current pricing](https://developers.cloudflare.com/realtime/turn/)).
Real sessions are mostly shorter and lighter. To stay under the free amount
even in the worst case, set `ALL_MONTH` to 100. Also set a **billing
notification** in the Cloudflare dashboard. `ENABLED = "no"` and a redeploy
stops the shared relay at once.

People who need more use their own free key (Everywhere window > Relay > My
Cloudflare), which never touches this Worker.

## Deploy (once, about 10 minutes)

You need a free Cloudflare account and Node.js. From this folder:

1. Make a TURN key: dashboard > **Realtime** > **TURN Server** > **Create**.
   Keep the **Turn Token ID** and the **API Token** (shown once).
2. Sign in and make the database:

   ```bash
   npx wrangler login
   ```

   ```bash
   npx wrangler d1 create everywhere-relay
   ```

   Put the `database_id` it prints into `wrangler.toml`, then:

   ```bash
   npx wrangler d1 execute everywhere-relay --remote --file schema.sql
   ```

3. Store the secrets (each command asks for the value):

   ```bash
   npx wrangler secret put TURN_KEY_ID
   ```

   ```bash
   npx wrangler secret put TURN_KEY_API_TOKEN
   ```

   ```bash
   npx wrangler secret put SALT
   ```

   For `SALT`, type any long random text.
4. Deploy:

   ```bash
   npx wrangler deploy
   ```

   It prints the address, like `https://everywhere-relay.<you>.workers.dev`.
5. Put that address in `SHARED_RELAY_URL` in `host/src/relay.rs` and release
   a new version. (A single PC can also use it before that: set `relay_url` in
   its `config.json`.)

## Test

```bash
node relay/test.mjs
```

It runs the Worker against a fake database and a fake Cloudflare: the limits,
the filtering of port 53 (browsers block it) and the off switch.

## API

`POST /ice` with `{"id": "<32 hex>", "v": "<app version>"}`:

- `200 {"iceServers": [...], "ttl": 3600, "used": 3, "limit": 10}`
- `429 {"message": "..."}` when a limit is reached (shown in the Everywhere window)
- `503` when switched off, `400` for a bad request
