// Everywhere's shared relay. When both networks are strict, an Everywhere PC
// asks here for a short-lived Cloudflare TURN login and hands it to the
// browser (sealed with the session key). Everything else never comes here.
//
// The Cloudflare TURN key is a Worker secret (`wrangler secret put …`), never
// in this file or the repository. Limits keep the bill bounded: per PC, per
// address, per day and per month in total (see wrangler.toml and README.md).

const ID = /^[0-9a-f]{32}$/;

const reply = (status, body) =>
  new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const num = (env, name, fallback) => {
  const v = Number(env[name]);
  return Number.isFinite(v) && v >= 0 ? v : fallback;
};

/** Addresses are counted by a salted hash, not stored. */
async function hash(text) {
  const d = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
  return [...new Uint8Array(d)].slice(0, 12).map((b) => b.toString(16).padStart(2, '0')).join('');
}

/** Keep what browsers accept: no port 53 (they block it). */
export function cleanServers(data) {
  const list = Array.isArray(data?.iceServers) ? data.iceServers : data?.iceServers ? [data.iceServers] : [];
  return list
    .map((s) => ({ ...s, urls: [].concat(s.urls || []).filter((u) => typeof u === 'string' && !/:53(\?|$)/.test(u)) }))
    .filter((s) => s.urls.length);
}

export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    if (url.pathname !== '/ice') return reply(404, { message: 'not found' });
    if (req.method !== 'POST') return reply(405, { message: 'POST only' });
    if (env.ENABLED !== 'yes') return reply(503, { message: 'The shared relay is switched off for now.' });
    let body;
    try { body = await req.json(); } catch (_) { return reply(400, { message: 'bad request' }); }
    const id = String(body?.id || '');
    if (!ID.test(id)) return reply(400, { message: 'bad id' });

    const now = new Date();
    const day = now.toISOString().slice(0, 10);
    const month = day.slice(0, 7);
    const ip = await hash((req.headers.get('CF-Connecting-IP') || '') + (env.SALT || ''));
    const own = 'Set up your own free Cloudflare key in the Everywhere window to keep using a relay.';
    // [counter, limit, message when reached]; the first one is shown to the PC.
    const limits = [
      [`pc:${id}:${month}`, num(env, 'PER_PC_MONTH', 10), `This PC used its shared relay sessions for this month. ${own}`],
      [`pcday:${id}:${day}`, num(env, 'PER_PC_DAY', 3), 'This PC used its shared relay sessions for today. Try tomorrow.'],
      [`ip:${ip}:${day}`, num(env, 'PER_IP_DAY', 3), 'Too many shared relay sessions from this address today.'],
      [`all:${day}`, num(env, 'ALL_DAY', 10), `The shared relay is full today. ${own}`],
      [`all:${month}`, num(env, 'ALL_MONTH', 150), `The shared relay is full this month. ${own}`],
    ];
    const keys = limits.map((l) => l[0]);
    const { results } = await env.DB.prepare(`SELECT k, n FROM uses WHERE k IN (${keys.map(() => '?').join(',')})`)
      .bind(...keys)
      .all();
    const have = new Map((results || []).map((r) => [r.k, r.n]));
    for (const [k, max, message] of limits) {
      if ((have.get(k) || 0) >= max) return reply(429, { message });
    }
    // Count before asking Cloudflare, so failing retries cannot hammer it.
    const exp = Math.floor(now.getTime() / 1000) + 40 * 86400;
    await env.DB.batch(
      keys.map((k) => env.DB.prepare('INSERT INTO uses (k, n, exp) VALUES (?, 1, ?) ON CONFLICT(k) DO UPDATE SET n = n + 1').bind(k, exp)),
    );

    const ttl = num(env, 'TTL_SECONDS', 3600);
    const r = await fetch(`https://rtc.live.cloudflare.com/v1/turn/keys/${env.TURN_KEY_ID}/credentials/generate-ice-servers`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${env.TURN_KEY_API_TOKEN}`, 'Content-Type': 'application/json' },
      body: JSON.stringify({ ttl }),
    });
    if (!r.ok) return reply(502, { message: `Cloudflare did not give a relay login (${r.status}).` });
    const iceServers = cleanServers(await r.json());
    return reply(200, {
      iceServers,
      ttl,
      used: (have.get(keys[0]) || 0) + 1,
      limit: limits[0][1],
    });
  },

  // Daily: forget counters older than 40 days.
  async scheduled(_event, env) {
    await env.DB.prepare('DELETE FROM uses WHERE exp < ?').bind(Math.floor(Date.now() / 1000)).run();
  },
};
