'use strict';

// Test double for `SC_MODE=sidecar node scripts/node.js` (rust/docs/sidecar.md).
// Speaks the same loopback routes and records what it saw, one JSON object
// per line, in <SC_SETTINGS_DIR>/fake-record.jsonl.
//
// Test-only routes: POST /__crash (exit 3), POST /__hang (stop answering).
// Env: FAKE_EXIT_IMMEDIATELY=1, FAKE_IGNORE_SHUTDOWN=1 (also ignores SIGTERM).

const fs = require('fs');
const http = require('http');
const os = require('os');
const path = require('path');

const dir = process.env.SC_SETTINGS_DIR;
fs.mkdirSync(dir, { recursive: true });
const recordFile = path.join(dir, 'fake-record.jsonl');
const launchFile = path.join(dir, 'fake-launches');
const launch = (fs.existsSync(launchFile) ? Number(fs.readFileSync(launchFile, 'utf8')) : 0) + 1;
fs.writeFileSync(launchFile, String(launch));
const record = (event, extra) => {
  fs.appendFileSync(recordFile, JSON.stringify(Object.assign({ launch, event }, extra)) + '\n');
};

const token = process.env.SC_SIDECAR_TOKEN || '';
const ignoreShutdown = process.env.FAKE_IGNORE_SHUTDOWN === '1';
let identity = null;
let hung = false;
let offline = false;

record('start', {
  mode: process.env.SC_MODE,
  watchStdin: process.env.SC_SIDECAR_WATCH_STDIN,
  fabric: process.env.SC_FABRIC || null,
  inheritedXprv: !!process.env.FABRIC_XPRV,
  tokenLength: token.length,
  history: process.env.SC_SIDECAR_HISTORY === '1' && fs.existsSync(path.join(dir, 'gooncitizen', 'history.json')),
  nice: os.getPriority()
});
process.on('exit', (code) => record('exit', { code }));
if (process.env.FAKE_EXIT_IMMEDIATELY === '1') {
  console.error('fake sidecar: told to fail');
  process.exit(4);
}

const base = '/services/star-citizen';
const server = http.createServer((req, res) => {
  if (hung) return; // never answer
  if (req.headers['x-sidecar-token'] !== token || !token) {
    record('unauthorized', { path: req.url });
    res.writeHead(401, { 'Content-Type': 'application/json' });
    return res.end(JSON.stringify({ error: 'sidecar token required' }));
  }
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    const send = (code, obj) => {
      res.writeHead(code, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(obj));
    };
    let body = {};
    try { body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString()) : {}; } catch (_) { return send(400, { error: 'json' }); }
    const route = `${req.method} ${req.url}`;
    if (route === `GET ${base}/sidecar/health`) {
      return send(200, { ok: true, status: 'STARTED', identityLocked: !identity, fabricReady: false, fabricConnected: 0 });
    }
    if (route === 'GET /settings') {
      // A route the web dashboard uses (gc-server's web allowlist).
      return send(200, { fake: true, settings: {}, runtime: { offlineMode: offline } });
    }
    if (route === 'PUT /settings/offlineMode') {
      offline = body.value === true;
      record('offline', { value: offline });
      return send(200, { success: true, runtime: { offlineMode: offline } });
    }
    if (route === `POST ${base}/identity/session`) {
      if (body.lock) { identity = null; record('lock'); return send(200, { ok: true, locked: true }); }
      identity = body.xprv;
      record('unlock', { xprv: body.xprv, account: body.account, network: body.network });
      return send(200, { ok: true, pubkey: `pub-of-${body.xprv}` });
    }
    if (route === `POST ${base}/ingest/lines`) {
      const lines = body.lines || [];
      if (lines.length > 500) return send(413, { error: 'too many' });
      record('ingest', { count: lines.length, restart: body.restart === true, first: lines[0] || null });
      return send(200, { type: 'IngestLines', data: { accepted: lines.length, errors: 0 } });
    }
    if (route === `POST ${base}/sidecar/shutdown`) {
      record('shutdown');
      send(202, { ok: true });
      if (!ignoreShutdown) setImmediate(() => server.close(() => process.exit(0)));
      return;
    }
    if (route === 'POST /__crash') { send(200, {}); return setImmediate(() => process.exit(3)); }
    if (route === 'POST /__hang') { send(200, {}); hung = true; return; }
    return send(404, { error: 'not found' });
  });
});

if (ignoreShutdown) process.on('SIGTERM', () => record('sigterm-ignored'));
else process.on('SIGTERM', () => { record('sigterm'); process.exit(0); });
if (process.env.SC_SIDECAR_WATCH_STDIN === '1') {
  process.stdin.on('end', () => { if (!ignoreShutdown) process.exit(0); });
  process.stdin.resume();
}

// Like the real relay: PORT unset or 0 gives an ephemeral port, and the
// port actually bound is printed in the relay's own `listening on` line.
// A relay that loses its port exits, but only after its slow start.
server.on('error', (e) => {
  console.error(`fake sidecar could not listen: ${e.code}`);
  setTimeout(() => process.exit(5), 300);
});
server.listen(Number(process.env.PORT || 0), '127.0.0.1', () => {
  const port = server.address().port;
  console.log(`[STAR-CITIZEN] listening on http://127.0.0.1:${port}/services/star-citizen (bind 127.0.0.1)`);
});
