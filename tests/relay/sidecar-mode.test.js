'use strict';

// SC_MODE=sidecar: headless relay for the Rust desktop app (rust/docs/sidecar.md).
// Spawns the real boot script on an ephemeral port and drives it over loopback.

const { describe, it, before, after } = require('node:test');
const assert = require('node:assert/strict');
const { spawn } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const { buildSidecarRelaySettings } = require('../../functions/androidRelaySettings');
const { sidecarTokenOk } = require('../../functions/sidecarHttp');
const { createIdentity, restoreIdentity } = require('../../functions/identity');

// Published BIP39 test vector (all-zero entropy); never a real key.
const TEST_MNEMONIC = 'abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about';

const ROOT = path.join(__dirname, '..', '..');
const TOKEN = 'test-token-0123456789abcdef';
const KILL_LINE = "<2026-07-19T13:00:00.000Z> [Notice] <Actor Death> CActor::Kill: 'V' [1] in zone 'Z' killed by 'K' [2] using 'G' [Class R] with damage type 'B' from direction x: 0.1, y: 0.2, z: 0.3";

function startSidecar (dataDir, extraEnv = {}) {
  const env = Object.assign({}, process.env, extraEnv, {
    SC_MODE: 'sidecar',
    SC_SIDECAR_TOKEN: TOKEN,
    PORT: '0',
    SC_FABRIC: '0',
    SC_SETTINGS_DIR: path.join(dataDir, 'stores'),
    NODE_ENV: 'test'
  });
  delete env.FABRIC_XPRV;
  delete env.FABRIC_SEED;
  delete env.FABRIC_MNEMONIC;
  const child = spawn(process.execPath, [path.join(ROOT, 'scripts', 'node.js')], {
    cwd: ROOT,
    env,
    stdio: [extraEnv.SC_SIDECAR_WATCH_STDIN === '1' ? 'pipe' : 'ignore', 'pipe', 'pipe']
  });
  let out = '';
  const port = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`sidecar did not listen:\n${out}`)), 30000);
    child.stdout.on('data', (chunk) => {
      out += chunk;
      const m = /listening on http:\/\/127\.0\.0\.1:(\d+)\//.exec(out);
      if (m) { clearTimeout(timer); resolve(Number(m[1])); }
    });
    child.stderr.on('data', (chunk) => { out += chunk; });
    child.once('exit', (code) => { clearTimeout(timer); reject(new Error(`sidecar exited ${code}:\n${out}`)); });
  });
  const exited = new Promise((resolve) => child.once('exit', (code, signal) => resolve({ code, signal })));
  return { child, port, exited, log: () => out };
}

async function call (port, method, route, { token = TOKEN, body } = {}) {
  const headers = { Accept: 'application/json' };
  if (token) headers['X-Sidecar-Token'] = token;
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  const res = await fetch(`http://127.0.0.1:${port}/services/star-citizen${route}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body)
  });
  const j = await res.json().catch(() => null);
  return { status: res.status, j };
}

async function waitHealthy (port) {
  for (let i = 0; i < 100; i++) {
    const r = await call(port, 'GET', '/sidecar/health').catch(() => null);
    if (r && r.status === 200 && r.j.ok) return r.j;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error('sidecar never became healthy');
}

describe('sidecar settings builder', () => {
  it('requires a token and keeps Android behaviour without forced disables', async () => {
    await assert.rejects(() => buildSidecarRelaySettings({ env: {} }), /SC_SIDECAR_TOKEN/);
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'gc-sidecar-settings-'));
    const s = await buildSidecarRelaySettings({
      env: { SC_SIDECAR_TOKEN: TOKEN, SC_SETTINGS_DIR: dir, SC_DOCUMENTS: '1' },
      localSettings: { bitcoin: { enable: true }, fabric: { peers: ['198.51.100.7:7777'] } }
    });
    assert.equal(s.mode, 'sidecar');
    assert.equal(s.port, 0);
    assert.equal(s.httpHost, '127.0.0.1');
    assert.equal(s.logfile, null);
    assert.equal(s.sidecar.token, TOKEN);
    assert.equal(s.historyFile, false);
    assert.equal(s.bitcoin.enable, true);
    assert.equal(s.documents.enable, true);
    assert.equal(s.discord.enable, false);
    assert.deepEqual(s.peers, [{ address: '198.51.100.7:7777', enabled: true }]);
  });

  it('compares tokens exactly', () => {
    const req = (v) => ({ headers: { 'x-sidecar-token': v } });
    assert.equal(sidecarTokenOk(TOKEN, req(TOKEN)), true);
    assert.equal(sidecarTokenOk(TOKEN, req(`${TOKEN}x`)), false);
    assert.equal(sidecarTokenOk(TOKEN, req(undefined)), false);
    assert.equal(sidecarTokenOk('', req('')), false);
  });
});

describe('SC_MODE=sidecar process', () => {
  let dataDir;
  let sc;
  let port;

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'gc-sidecar-'));
    sc = startSidecar(dataDir);
    port = await sc.port;
    await waitHealthy(port);
  });

  after(async () => {
    if (sc && sc.child.exitCode === null) sc.child.kill('SIGKILL');
  });

  it('rejects requests without the per-launch token', async () => {
    assert.equal((await call(port, 'GET', '/sidecar/health', { token: null })).status, 401);
    assert.equal((await call(port, 'GET', '/sidecar/health', { token: 'wrong-token-0123456789ab' })).status, 401);
    assert.equal((await call(port, 'GET', '', { token: null })).status, 401);
    const unlock = await call(port, 'POST', '/identity/session', { token: null, body: { xprv: 'x' } });
    assert.equal(unlock.status, 401);
  });

  it('reports health', async () => {
    const h = await waitHealthy(port);
    assert.deepEqual(Object.keys(h).sort(), ['fabricConnected', 'fabricReady', 'identityLocked', 'ok', 'status']);
    assert.equal(h.identityLocked, true);
    assert.equal(h.fabricReady, false);
    assert.equal(h.fabricConnected, 0);
  });

  it('unlocks and locks the identity over loopback with the token', async () => {
    const ident = createIdentity();
    const r = await call(port, 'POST', '/identity/session', { body: { xprv: ident.xprv } });
    assert.equal(r.status, 200);
    assert.equal(r.j.pubkey, ident.pubkey);
    assert.equal((await waitHealthy(port)).identityLocked, false);
    const l = await call(port, 'POST', '/identity/session', { body: { lock: true } });
    assert.equal(l.status, 200);
    assert.equal((await waitHealthy(port)).identityLocked, true);
  });

  it('feeds raw Game.log lines into the relay line handling', async () => {
    const before = await call(port, 'GET', '');
    const r = await call(port, 'POST', '/ingest/lines', { body: { lines: [KILL_LINE, '   ', 42], restart: true } });
    assert.equal(r.status, 200);
    assert.deepEqual(r.j, { type: 'IngestLines', data: { accepted: 1, errors: 1 } });
    const afterIngest = await call(port, 'GET', '');
    assert.equal(afterIngest.j.data.kills, before.j.data.kills + 1);
    assert.equal(afterIngest.j.data.logs, before.j.data.logs + 1);
    const tooMany = await call(port, 'POST', '/ingest/lines', { body: { lines: new Array(501).fill('x') } });
    assert.equal(tooMany.status, 413);
    assert.equal((await call(port, 'POST', '/ingest/lines', { body: {} })).status, 400);
  });

  it('derives identity keys for the Rust onboarding without unlocking', async () => {
    assert.equal((await call(port, 'POST', '/identity/derive', { token: null, body: { create: true } })).status, 401);
    const made = await call(port, 'POST', '/identity/derive', { body: { create: true } });
    assert.equal(made.status, 200);
    assert.equal(made.j.type, 'IdentityKeys');
    assert.ok(made.j.data.mnemonic.split(' ').length >= 12);
    assert.match(made.j.data.xprv, /^[xt]prv/);
    const again = await call(port, 'POST', '/identity/derive', { body: { xprv: made.j.data.xprv } });
    assert.equal(again.j.data.pubkey, made.j.data.pubkey);
    const fromWords = await call(port, 'POST', '/identity/derive', { body: { mnemonic: `  ${TEST_MNEMONIC.replace(/ /g, '   ')} ` } });
    assert.equal(fromWords.status, 200);
    assert.equal(fromWords.j.data.pubkey, restoreIdentity({ mnemonic: TEST_MNEMONIC }).pubkey);
    assert.equal(fromWords.j.data.mnemonic, TEST_MNEMONIC);
    assert.equal((await waitHealthy(port)).identityLocked, true);
    const bad = await call(port, 'POST', '/identity/derive', { body: {} });
    assert.equal(bad.status, 400);
    assert.equal((await call(port, 'GET', '/identity/derive')).status, 405);
  });

  it('builds a master-seed vault through the sidecar', async () => {
    const short = await call(port, 'POST', '/identity/derive', { body: { vault: { passphrase: 'short' } } });
    assert.equal(short.status, 400);
    const v = await call(port, 'POST', '/identity/derive', { body: { vault: { passphrase: 'test-only-passphrase', extraDevices: 1 } } });
    assert.equal(v.status, 200);
    assert.equal(v.j.type, 'MasterSeedVault');
    assert.equal(v.j.data.devices.length, 2);
    const d0 = v.j.data.devices[0];
    assert.equal(restoreIdentity({ xprv: d0.xprv }).pubkey, d0.pubkey);
  });

  it('validates fabric://login links and refuses to sign while locked', async () => {
    const bad = await call(port, 'POST', '/fabric-login/open', { body: { url: 'https://example.invalid/' } });
    assert.equal(bad.status, 400);
    assert.ok(bad.j.error);
    const none = await call(port, 'POST', '/fabric-login/resolve', { body: { sessionId: 'ab'.repeat(16), approve: true } });
    assert.equal(none.status, 404);
  });

  it('signs a contract acceptance with the unlocked identity, and nothing else', async () => {
    const sign = (body, opts = {}) => call(port, 'POST', '/identity/sign', Object.assign({ body }, opts));
    assert.equal((await sign({ kind: 'mission.accept', claimId: 'x' }, { token: null })).status, 401);
    assert.equal((await call(port, 'GET', '/identity/sign')).status, 405);
    assert.equal((await sign({ kind: 'raw', message: 'anything' })).status, 400);
    assert.equal((await sign({ message: 'anything' })).status, 400);

    const ident = createIdentity();
    const other = createIdentity();
    const mission = await call(port, 'POST', '/missions', {
      body: { title: 'Sidecar sign test', createdBy: ident.pubkey, authorities: { keys: [ident.pubkey], threshold: 1 } }
    });
    assert.equal(mission.status, 200, JSON.stringify(mission.j));
    const mid = mission.j.data.id;
    const claim = await call(port, 'POST', `/missions/${mid}/claim`, { body: { claimantId: ident.pubkey, note: 'done' } });
    assert.equal(claim.status, 200, JSON.stringify(claim.j));
    const cid = claim.j.data.id;

    // Locked: refuse.
    assert.equal((await sign({ kind: 'mission.accept', claimId: cid })).status, 409);
    // Not an authority: refuse.
    assert.equal((await call(port, 'POST', '/identity/session', { body: { xprv: other.xprv } })).status, 200);
    assert.equal((await sign({ kind: 'mission.accept', claimId: cid })).status, 403);
    // The authority signs; the register accepts the signature.
    assert.equal((await call(port, 'POST', '/identity/session', { body: { xprv: ident.xprv } })).status, 200);
    assert.equal((await sign({ kind: 'mission.accept', claimId: 'claim-missing' })).status, 404);
    const sig = await sign({ kind: 'mission.accept', claimId: cid });
    assert.equal(sig.status, 200, JSON.stringify(sig.j));
    assert.equal(sig.j.type, 'IdentitySignature');
    assert.equal(sig.j.data.pubkey, ident.pubkey);
    assert.match(sig.j.data.signature, /^[0-9a-f]{128}$/);
    assert.equal(JSON.parse(sig.j.data.message).claimId, cid);
    const ok = await call(port, 'POST', `/claims/${cid}/validate`, {
      body: { decision: 'approve', officerId: ident.pubkey, signatures: { [sig.j.data.pubkey]: sig.j.data.signature } }
    });
    assert.equal(ok.status, 200, JSON.stringify(ok.j));
    assert.equal(ok.j.data.decision, 'approve');
    // Once decided, no more signatures for it.
    assert.equal((await sign({ kind: 'mission.accept', claimId: cid })).status, 409);
    assert.equal((await call(port, 'POST', '/identity/session', { body: { lock: true } })).status, 200);
  });

  it('opens a private group it created as the unlocked identity (no Bearer)', async () => {
    const ident = createIdentity();
    assert.equal((await call(port, 'POST', '/identity/session', { body: { xprv: ident.xprv } })).status, 200);
    const made = await call(port, 'POST', '/groups', {
      body: { name: 'Sidecar Wing', members: [], threshold: 1, visibility: 'private', creator: ident.pubkey }
    });
    assert.equal(made.status, 200, JSON.stringify(made.j));
    const gid = made.j.data.id;
    const view = await call(port, 'GET', `/groups/${gid}`);
    assert.equal(view.status, 200, JSON.stringify(view.j));
    assert.equal(view.j.data.role, 'creator');
    assert.equal((await call(port, 'GET', `/groups/${gid}/proposals`)).status, 200);
    assert.equal((await call(port, 'GET', `/groups/${gid}/applications`)).status, 200);
    // Locked again: no identity to read as, so the private group stays closed.
    assert.equal((await call(port, 'POST', '/identity/session', { body: { lock: true } })).status, 200);
    assert.equal((await call(port, 'GET', `/groups/${gid}`)).status, 403);
  });

  it('shuts down cleanly via the loopback route without writing history', async () => {
    const r = await call(port, 'POST', '/sidecar/shutdown');
    assert.equal(r.status, 202);
    const { code } = await sc.exited;
    assert.equal(code, 0, sc.log());
    assert.match(sc.log(), /sidecar stopped/);
    assert.equal(fs.existsSync(path.join(dataDir, 'stores', 'gooncitizen', 'history.json')), false);
  });

  it('stops cleanly on SIGTERM', { skip: process.platform === 'win32' }, async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'gc-sidecar-term-'));
    const other = startSidecar(dir);
    const p = await other.port;
    await waitHealthy(p);
    other.child.kill('SIGTERM');
    const { code } = await other.exited;
    assert.equal(code, 0, other.log());
    assert.match(other.log(), /sidecar stopping \(SIGTERM\)/);
  });

  it('stops cleanly when the parent closes stdin', async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'gc-sidecar-stdin-'));
    const other = startSidecar(dir, { SC_SIDECAR_WATCH_STDIN: '1' });
    const p = await other.port;
    await waitHealthy(p);
    other.child.stdin.end();
    const { code } = await other.exited;
    assert.equal(code, 0, other.log());
    assert.match(other.log(), /sidecar stopping \(parent-exit\)/);
  });
});
