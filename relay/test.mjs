// Runs the Worker against a fake database and a fake Cloudflare: node relay/test.mjs
import assert from 'node:assert/strict';
import worker, { cleanServers } from './worker.js';

function fakeDb() {
  const rows = new Map();
  const stmt = (sql) => ({
    bind: (...args) => ({
      sql, args,
      all: async () => ({ results: args.filter((k) => rows.has(k)).map((k) => ({ k, n: rows.get(k) })) }),
      run: async () => {},
    }),
  });
  return {
    rows,
    prepare: stmt,
    batch: async (list) => { for (const s of list) rows.set(s.args[0], (rows.get(s.args[0]) || 0) + 1); },
  };
}

let calls = 0;
globalThis.fetch = async (url, init) => {
  calls++;
  assert.match(url, /\/turn\/keys\/KEYID\/credentials\/generate-ice-servers$/);
  assert.equal(init.headers.Authorization, 'Bearer TOKEN');
  return new Response(JSON.stringify({ iceServers: [
    { urls: ['stun:stun.cloudflare.com:3478', 'stun:stun.cloudflare.com:53'] },
    { urls: ['turn:turn.cloudflare.com:3478?transport=udp', 'turn:turn.cloudflare.com:53?transport=udp', 'turns:turn.cloudflare.com:5349?transport=tcp'], username: 'u', credential: 'c' },
  ] }), { status: 201 });
};

const env = { ENABLED: 'yes', TURN_KEY_ID: 'KEYID', TURN_KEY_API_TOKEN: 'TOKEN', SALT: 's', PER_PC_DAY: '2', DB: fakeDb() };
const ask = (id, ip = '198.51.100.1', path = '/ice') => worker.fetch(new Request(`https://relay.test${path}`, {
  method: 'POST', headers: { 'CF-Connecting-IP': ip }, body: JSON.stringify({ id }),
}), env);
const id = 'a'.repeat(32);

let r = await ask(id);
assert.equal(r.status, 200);
let b = await r.json();
assert.deepEqual(b.iceServers[1].urls, ['turn:turn.cloudflare.com:3478?transport=udp', 'turns:turn.cloudflare.com:5349?transport=tcp']);
assert.deepEqual(b.iceServers[0].urls, ['stun:stun.cloudflare.com:3478']);
assert.equal(b.used, 1); assert.equal(b.limit, 10); assert.equal(b.ttl, 3600); assert.equal(b.maxMbps, undefined);
assert.equal((await ask(id, '198.51.100.2')).status, 200);
r = await ask(id, '198.51.100.3');
assert.equal(r.status, 429, 'per-PC daily limit');
assert.match((await r.json()).message, /today/);
assert.equal(calls, 2, 'no Cloudflare call over the limit');
for (const c of 'bde') assert.equal((await ask(c.repeat(32), '198.51.100.9')).status, 200);
assert.equal((await ask('c'.repeat(32), '198.51.100.9')).status, 429, 'per-address limit');
assert.equal((await ask('not-an-id')).status, 400);
assert.equal((await ask(id, '1.1.1.1', '/other')).status, 404);
assert.equal((await worker.fetch(new Request('https://relay.test/ice', { method: 'POST', body: '{}' }), { ...env, ENABLED: 'no' })).status, 503);
assert.ok([...env.DB.rows.keys()].every((k) => !k.includes('198.51.100')), 'addresses are hashed');
assert.deepEqual(cleanServers({ iceServers: { urls: 'turn:x:53' } }), []);
console.log('relay worker: all tests passed');
