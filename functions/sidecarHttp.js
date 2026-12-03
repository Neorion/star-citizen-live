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
 *   POST /services/star-citizen/identity/derive
 *        body { create: true } | { mnemonic } | { xprv } | { seed }
 *             | { vault: { passphrase, extraDevices } }
 *        -> { type: 'IdentityKeys', data: { mnemonic, xprv, xpub, pubkey, network } }
 *           or { type: 'MasterSeedVault', data: vault }
 *        Key generation and Fabric derivation for the Rust app's onboarding,
 *        by the app's own helpers (functions/identity.js, masterSeedVault.js).
 *        Nothing is stored, unlocked or logged here: the Rust app encrypts
 *        the key in its own data folder and unlocks with identity/session.
 *   POST /services/star-citizen/fabric-login/open   body { url: 'fabric://login?…' }
 *        -> { type: 'FabricLoginPrompt', data: { kind, sessionId, hubBase, origin, message, nonce, error? } }
 *   POST /services/star-citizen/fabric-login/resolve body { sessionId, approve }
 *        -> { ok, approved, identity?, signer? }   (Electron: fabric-login:* IPC)
 *   POST /services/star-citizen/identity/sign   body { kind: 'mission.accept', claimId }
 *        -> { type: 'IdentitySignature', data: { kind, message, pubkey, signature } }
 *        BIP340 Schnorr by the unlocked identity, as Electron's
 *        identity:sign-message does for the Missions tab, but over a message
 *        the sidecar builds itself from its own register
 *        (MissionManager.acceptanceMessage). Caller-supplied messages are
 *        refused, so this is not a general signing oracle. 409 while locked
 *        or when the claim is not pending, 404 unknown claim, 403 when this
 *        identity is not one of the contract's authorities.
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
 * Key material for onboarding (create, restore, master-seed vault). Uses the
 * same helpers as Electron's identity:create / identity:restore IPC.
 */
function deriveIdentity (d) {
  const identityLib = require('./identity');
  const body = d && typeof d === 'object' ? d : {};
  const pick = (ident) => ({
    mnemonic: ident.mnemonic || null,
    xprv: ident.xprv,
    xpub: ident.xpub,
    pubkey: ident.pubkey,
    network: ident.network
  });
  try {
    if (body.vault && typeof body.vault === 'object') {
      const vaultLib = require('./masterSeedVault');
      const passphrase = String(body.vault.passphrase || '');
      if (passphrase.length < 8) return { code: 400, body: { error: 'Derivation password must be at least 8 characters.' } };
      const vault = vaultLib.deriveMasterSeedVault({
        mnemonic: vaultLib.generateVaultMnemonic(),
        passphrase,
        extraDevices: body.vault.extraDevices
      });
      return { code: 200, body: { type: 'MasterSeedVault', data: vault } };
    }
    if (body.create === true) {
      return { code: 200, body: { type: 'IdentityKeys', data: pick(identityLib.createIdentity()) } };
    }
    const input = body.xprv ? { xprv: String(body.xprv).trim() }
      : body.seed ? { seed: String(body.seed).trim() }
        : body.mnemonic ? { mnemonic: String(body.mnemonic).trim().replace(/\s+/g, ' ') }
          : null;
    if (!input) return { code: 400, body: { error: 'body must be { create: true }, { mnemonic }, { xprv }, { seed } or { vault }' } };
    return { code: 200, body: { type: 'IdentityKeys', data: pick(identityLib.restoreIdentity(input)) } };
  } catch (e) {
    // Never echo the input back: it may hold a seed.
    return { code: 400, body: { error: 'Could not derive an identity from that input.' } };
  }
}

async function openFabricLogin (relay, d) {
  const { parseFabricLoginUrl } = require('./fabricProtocolLogin');
  const { fetchPendingLoginSession } = require('./fabricLoginClient');
  const parsed = parseFabricLoginUrl(d && d.url);
  if (!parsed.ok) return { code: 400, body: { error: parsed.error || 'not a fabric://login link' } };
  const { sessionId, hubBase } = parsed;
  const pending = await fetchPendingLoginSession(hubBase, sessionId);
  const prompt = pending.ok
    ? { kind: 'login', sessionId, hubBase, origin: pending.origin || hubBase, message: pending.message, nonce: pending.nonce || '' }
    : { kind: 'login', sessionId, hubBase, origin: hubBase, message: '', nonce: '', error: pending.error };
  if (!relay._sidecarLoginPrompts) relay._sidecarLoginPrompts = new Map();
  relay._sidecarLoginPrompts.set(sessionId, prompt);
  return { code: 200, body: { type: 'FabricLoginPrompt', data: prompt } };
}

async function resolveFabricLogin (relay, d) {
  const sid = d && d.sessionId != null ? String(d.sessionId).trim() : '';
  const prompts = relay._sidecarLoginPrompts || new Map();
  const prompt = sid ? prompts.get(sid) : null;
  if (!prompt) return { code: 404, body: { error: 'No pending request.' } };
  if (d.approve !== true) {
    prompts.delete(sid);
    return { code: 200, body: { ok: true, approved: false } };
  }
  if (!relay._identity) return { code: 409, body: { error: 'Identity is locked — unlock it, then try the link again.' } };
  if (!prompt.message) return { code: 400, body: { error: prompt.error || 'No challenge message to sign.' } };
  const { completeClientSignedLogin } = require('./fabricLoginClient');
  const result = await completeClientSignedLogin(relay._identity, prompt.hubBase, sid, prompt.message);
  if (!result.ok) return { code: 502, body: { error: result.error || 'Sign-in failed.' } };
  prompts.delete(sid);
  return { code: 200, body: { ok: true, approved: true, identity: result.identity, signer: result.signer } };
}

const SIGN_KINDS = ['mission.accept'];

/**
 * Sign a message of a known kind with the unlocked identity. Only kinds whose
 * message the sidecar can build from its own state are accepted.
 */
function signForIdentity (relay, d) {
  const kind = d && typeof d.kind === 'string' ? d.kind : '';
  if (!SIGN_KINDS.includes(kind)) {
    return { code: 400, body: { error: `kind must be one of: ${SIGN_KINDS.join(', ')}` } };
  }
  if (!relay._identity) return { code: 409, body: { error: 'Identity is locked — unlock it to sign.' } };
  const mm = relay.missionManager;
  if (!mm) return { code: 503, body: { error: 'Mission system not available' } };
  const claimId = d.claimId != null ? String(d.claimId) : '';
  const claim = claimId ? mm.store.get('claims', claimId) : null;
  if (!claim) return { code: 404, body: { error: 'claim not found' } };
  if (claim.status !== 'pending') return { code: 409, body: { error: `claim already ${claim.status}` } };
  const mission = mm.store.get('missions', claim.missionId);
  if (!mission) return { code: 404, body: { error: 'mission not found' } };
  const identityLib = require('./identity');
  let key;
  try {
    key = identityLib.keyFromIdentity(relay._identity);
  } catch (_) {
    return { code: 409, body: { error: 'The unlocked identity cannot sign.' } };
  }
  const keys = (mission.authorities && Array.isArray(mission.authorities.keys)) ? mission.authorities.keys : [];
  // Key the signature by the authority entry itself, as the register checks it.
  const authority = keys.find((k) => identityLib.pubkeysMatch(k, key.pubkey));
  if (!authority) {
    return { code: 403, body: { error: 'This identity is not one of the contract\'s authorities.' } };
  }
  const message = mm.acceptanceMessage(mission, claim);
  const signature = Buffer.from(key.signSchnorr(Buffer.from(message))).toString('hex');
  return { code: 200, body: { type: 'IdentitySignature', data: { kind, message, pubkey: String(authority), signature } } };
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
  const posts = {
    [`${base}/identity/derive`]: (d) => deriveIdentity(d),
    [`${base}/identity/sign`]: (d) => signForIdentity(relay, d),
    [`${base}/fabric-login/open`]: (d) => openFabricLogin(relay, d),
    [`${base}/fabric-login/resolve`]: (d) => resolveFabricLogin(relay, d)
  };
  if (posts[pathname]) {
    if (req.method !== 'POST') { send(405, { error: 'POST' }); return true; }
    let d;
    try { d = await body(); } catch (_) { send(400, { error: 'invalid JSON' }); return true; }
    const out = await posts[pathname](d || {});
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
  deriveIdentity,
  signForIdentity,
  SIGN_KINDS,
  tryHandleSidecarRoute
};
