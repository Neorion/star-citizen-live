'use strict';

/**
 * LiveRelay settings for a local-first Android node (D-010 / threat model).
 *
 * HTTP stays on loopback. The Fabric Peer is the only remote plane. No Game.log,
 * Discord bot, Hub Bitcoin proxy, or document HTTPS.
 */

const path = require('path');
const { Store } = require('../types/Store');
const { storeRoot, registerPath } = require('./storePaths');

function csv (value) {
  return String(value || '').split(',').map((s) => s.trim()).filter(Boolean);
}

function resolveAndroidSettingsDir (opts = {}) {
  const env = opts.env || process.env;
  if (env.SC_SETTINGS_DIR) return storeRoot(env.SC_SETTINGS_DIR);
  if (opts.settingsDir) return storeRoot(opts.settingsDir);
  if (opts.dataPath) return storeRoot(path.join(opts.dataPath, 'stores'));
  return storeRoot(path.join(__dirname, '..', 'stores'));
}

/**
 * @param {Object} [opts]
 * @param {NodeJS.ProcessEnv} [opts.env]
 * @param {string} [opts.settingsDir]
 * @param {string} [opts.dataPath] nodejs-mobile writable dir (`bridge.getDataPath()`)
 * @param {import('../types/Store')} [opts.store]
 * @returns {Promise<Object>}
 */
async function buildAndroidRelaySettings (opts = {}) {
  const env = opts.env || process.env;
  const settingsDir = resolveAndroidSettingsDir(opts);
  const registerDir = env.SC_REGISTER_DIR || registerPath(settingsDir);
  const store = opts.store || new Store({ path: registerDir, json: true });
  // LiveRelay.start() opens the store after loopback HTTP is bound. Starting
  // it here would hide JSON-collection load behind the wait screen.

  const fabricPort = Number(env.FABRIC_PORT);
  const httpPort = Number(env.PORT);
  return {
    port: (Number.isFinite(httpPort) && httpPort > 0) ? httpPort : 3041,
    mode: 'android',
    logfile: null,
    seed: null,
    channel: null,
    httpSharedMode: false,
    httpHost: '127.0.0.1',
    settingsDir,
    historyFile: path.join(settingsDir, 'history.json'),
    cursorsFile: path.join(settingsDir, 'log-cursors.json'),
    store,
    missions: {
      enable: true,
      dir: registerDir,
      officers: csv(env.SC_OFFICERS)
    },
    discord: { enable: false },
    uplink: { intervalMs: 5000 },
    fabric: {
      enable: env.SC_FABRIC === '0' ? false : true,
      listen: true,
      port: (Number.isFinite(fabricPort) && fabricPort > 0) ? fabricPort : 7777,
      interface: env.FABRIC_INTERFACE || env.FABRIC_PEER_INTERFACE || '0.0.0.0'
    },
    payouts: { enable: true, ledger: true, network: env.SC_BTC_NETWORK || 'regtest' },
    bitcoin: { enable: false },
    documents: { enable: false },
    ingest: { httpEnable: false }
  };
}

/**
 * `SC_MODE=sidecar`: the Android local-node settings on a desktop, for the
 * Rust app's Node sidecar (rust/docs/sidecar.md). Differences from Android:
 * HTTP port 0 (ephemeral) unless PORT is set; a per-launch token
 * (SC_SIDECAR_TOKEN, required, removed from the environment after reading);
 * Bitcoin proxy and Document Exchange follow settings/local.js and env
 * instead of being forced off; Fabric seeds from settings/local.js; history
 * kept in memory unless SC_SIDECAR_HISTORY=1 (the Rust app owns history).
 *
 * @param {Object} [opts] as buildAndroidRelaySettings, plus `localSettings`
 * @returns {Promise<Object>}
 */
async function buildSidecarRelaySettings (opts = {}) {
  const env = opts.env || process.env;
  const local = opts.localSettings || {};
  const token = String(env.SC_SIDECAR_TOKEN || '').trim();
  if (token.length < 16) throw new Error('SC_MODE=sidecar needs SC_SIDECAR_TOKEN (16+ characters)');
  if (env === process.env) delete process.env.SC_SIDECAR_TOKEN;
  const base = await buildAndroidRelaySettings(opts);
  const httpPort = Number(env.PORT);
  const persistHistory = env.SC_SIDECAR_HISTORY === '1';
  const bitcoinEnv = env.SC_BITCOIN === '1' ? { enable: true } : {};
  const documentsEnv = env.SC_DOCUMENTS === '1' ? { enable: true } : {};
  const { fabricPeerSeeds } = require('./fabricRelayBoot');
  const seeds = fabricPeerSeeds({ localSettings: local });
  if (seeds) base.peers = seeds;
  return Object.assign(base, {
    port: (env.PORT !== undefined && String(env.PORT).trim() !== '' && Number.isFinite(httpPort) && httpPort >= 0) ? httpPort : 0,
    mode: 'sidecar',
    httpHost: '127.0.0.1',
    sidecar: { token },
    historyFile: persistHistory ? base.historyFile : false,
    cursorsFile: false,
    bitcoin: Object.assign({
      enable: false,
      hub: env.SC_BITCOIN_HUB || 'http://127.0.0.1:8080',
      network: env.SC_BTC_NETWORK || 'regtest',
      adminToken: env.FABRIC_HUB_ADMIN_TOKEN || null,
      adminTokenFile: env.FABRIC_HUB_ADMIN_TOKEN_FILE || null
    }, local.bitcoin || {}, bitcoinEnv),
    documents: Object.assign({ enable: false }, local.documents || {}, documentsEnv)
  });
}

module.exports = {
  buildAndroidRelaySettings,
  buildSidecarRelaySettings,
  resolveAndroidSettingsDir
};
