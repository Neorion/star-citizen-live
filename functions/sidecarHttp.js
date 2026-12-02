'use strict';

/**
 * Sidecar mode (`SC_MODE=sidecar`): the relay runs headless next to the Rust
 * desktop app, which owns Game.log reading and forwards raw lines here.
 *
 * Every request must carry the per-launch token in `X-Sidecar-Token`, so
 * other local processes and browser pages cannot act as the unlocked
 * identity. Routes added here (loopback only, sidecar mode only):
 *
 *   GET  /services/star-citizen/sidecar/health
 *        -> { ok, status, identityLocked, fabricReady, fabricConnected }
 *   POST /services/star-citizen/sidecar/shutdown
 *        -> 202 { ok: true }, then the boot script stops the relay
 *   POST /services/star-citizen/ingest/lines
 *        body { lines: [string], restart?: boolean }
 *        -> { type: 'IngestLines', data: { accepted, errors } }
 *
 * See rust/docs/sidecar.md.
 */

const crypto = require('crypto');
const { isLoopbackRequest } = require('./isLoopbackRequest');

const SIDECAR_TOKEN_HEADER = 'x-sidecar-token';
const INGEST_MAX_LINES = 500;
const INGEST_MAX_LINE_CHARS = 64 * 1024;

/**
 * Constant-time check of the per-launch token.
 * @param {string} expected token from settings.sidecar.token
 * @param {http.IncomingMessage} req
 * @returns {boolean}
 */
function sidecarTokenOk (expected, req) {
  const want = Buffer.from(String(expected || ''), 'utf8');
  if (!want.length) return false;
  const raw = req && req.headers ? req.headers[SIDECAR_TOKEN_HEADER] : null;
  const got = Buffer.from(String(Array.isArray(raw) ? raw[0] : (raw || '')), 'utf8');
  if (got.length !== want.length) return false;
  return crypto.timingSafeEqual(got, want);
}

/**
 * Reject the request (401) unless it is loopback and carries the token.
 * Runs before any other route, CORS preflight included.
 * @returns {boolean} true when the request may continue
 */
function sidecarGate (relay, req, res) {
  const token = relay.settings.sidecar && relay.settings.sidecar.token;
  if (isLoopbackRequest(req) && sidecarTokenOk(token, req)) return true;
  res.writeHead(401, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify({ error: 'sidecar token required' }));
  return false;
}

function sidecarHealth (relay) {
  const status = relay.state && relay.state.status;
  const fabric = relay.fabricNetwork && typeof relay.fabricNetwork.status === 'function'
    ? relay.fabricNetwork.status()
    : null;
  return {
    ok: status === 'STARTED',
    status: status || null,
    identityLocked: !relay._identity,
    fabricReady: !!(fabric && fabric.ready),
    fabricConnected: Number((fabric && fabric.fabricConnected) || 0)
  };
}

/**
 * Feed raw Game.log lines into the relay's own line handling, as if it had
 * tailed the log itself (parse, presence detection, uplink queue).
 */
function ingestLines (relay, d) {
  const lines = d && Array.isArray(d.lines) ? d.lines : null;
  if (!lines) return { code: 400, body: { error: 'body must be { lines: [string] }' } };
  if (lines.length > INGEST_MAX_LINES) {
    return { code: 413, body: { error: `at most ${INGEST_MAX_LINES} lines per request` } };
  }
  if (d.restart === true) relay.emit('session:restart', { at: new Date().toISOString() });
  let accepted = 0;
  let errors = 0;
  for (const raw of lines) {
    if (typeof raw !== 'string' || raw.length > INGEST_MAX_LINE_CHARS) { errors++; continue; }
    const line = raw.replace(/\r?\n$/, '').replace(/\r$/, '');
    if (!line.trim()) continue;
    try {
      relay.handleLogChange(line);
      accepted++;
    } catch (e) {
      errors++;
      relay.emit('error', e);
    }
  }
  return { code: 200, body: { type: 'IngestLines', data: { accepted, errors } } };
}

/**
 * @returns {Promise<boolean>} true when the route was handled
 */
async function tryHandleSidecarRoute (relay, req, pathname, body, send) {
  const base = '/services/star-citizen';
  if (pathname === `${base}/sidecar/health`) {
    if (req.method !== 'GET') { send(405, { error: 'GET' }); return true; }
    send(200, sidecarHealth(relay));
    return true;
  }
  if (pathname === `${base}/sidecar/shutdown`) {
    if (req.method !== 'POST') { send(405, { error: 'POST' }); return true; }
    send(202, { ok: true });
    // Let the reply flush before the boot script closes the server.
    setImmediate(() => relay.emit('sidecar:shutdown', { via: 'http' }));
    return true;
  }
  if (pathname === `${base}/ingest/lines`) {
    if (req.method !== 'POST') { send(405, { error: 'POST' }); return true; }
    let d;
    try { d = await body(); } catch (_) { send(400, { error: 'invalid JSON' }); return true; }
    const out = ingestLines(relay, d);
    send(out.code, out.body);
    return true;
  }
  return false;
}

module.exports = {
  SIDECAR_TOKEN_HEADER,
  INGEST_MAX_LINES,
  sidecarTokenOk,
  sidecarGate,
  sidecarHealth,
  ingestLines,
  tryHandleSidecarRoute
};
