'use strict';
// Heat buckets use local-time getters in the JS, so pin the zone for stable output.
process.env.TZ = 'UTC';
// Regenerates the golden files the Rust port is tested against.
// Run from the repo root:  node rust/golden/gen.js
// Inputs:  rust/golden/fixtures/*.log
// Outputs: rust/golden/expected/<name>.parse.jsonl  (one parseLine() object per non-empty line)
//          rust/golden/expected/<name>.history.json (cumulative history + counts after ingesting that file alone)
// Never hand-edit the outputs: change the JS or the fixture, then re-run this script.
const fs = require('fs');
const path = require('path');
const root = path.resolve(__dirname, '..', '..');
const { parseLine } = require(path.join(root, 'functions', 'parser.js'));
const ch = require(path.join(root, 'functions', 'cumulativeHistory.js'));

const fixtures = path.join(__dirname, 'fixtures');
const expected = path.join(__dirname, 'expected');
fs.mkdirSync(expected, { recursive: true });

// Keys are sorted so output is stable regardless of JS insertion order.
function stable (v) {
  if (Array.isArray(v)) return v.map(stable);
  if (v && typeof v === 'object') {
    const o = {};
    for (const k of Object.keys(v).sort()) o[k] = stable(v[k]);
    return o;
  }
  return v;
}

async function main () {
  // syncFiles resolves symlinks before hashing, and on macOS /tmp links to
  // /private/tmp, so the ids would differ from CI's. Refuse rather than
  // write golden files that only match this machine.
  if (fs.realpathSync('/tmp') !== '/tmp') {
    throw new Error('/tmp is a symlink here (macOS): run gen.js on Linux, e.g. in CI, so session ids match.');
  }
  const files = fs.readdirSync(fixtures).filter((f) => f.endsWith('.log')).sort();
  for (const f of files) {
    const base = f.replace(/\.log$/, '');
    const lines = fs.readFileSync(path.join(fixtures, f), 'utf8').split(/\r?\n/);
    const out = [];
    lines.forEach((line, i) => {
      if (!line.trim()) return;
      out.push(JSON.stringify(stable(Object.assign({ line: i + 1 }, parseLine(line)))));
    });
    fs.writeFileSync(path.join(expected, `${base}.parse.jsonl`), out.join('\n') + '\n');

    // Cumulative history for this one file, ingested from a copy at a FIXED path:
    // session ids hash the absolute file path, so the path must be the same on
    // every run, and it must not leak a real user path into the golden file.
    const tmp = '/tmp/gc-golden';
    fs.rmSync(tmp, { recursive: true, force: true });
    fs.mkdirSync(tmp, { recursive: true });
    const copy = path.posix.join(tmp, 'Game.log');
    fs.copyFileSync(path.join(fixtures, f), copy);
    const history = ch.emptyHistory();
    await ch.syncFiles([copy], history, {}, () => {});
    const norm = ch.normalizeHistory ? ch.normalizeHistory(history) : history;
    delete norm.meta;
    const doc = { counts: ch.cumulativeCounts(history), history: norm, ingestPath: copy, tz: 'UTC' };
    fs.writeFileSync(path.join(expected, `${base}.history.json`), JSON.stringify(stable(doc), null, 2) + '\n');
    fs.rmSync(tmp, { recursive: true, force: true });
    console.log(`${f}: ${out.length} parsed lines`);
  }
}
main().catch((e) => { console.error(e); process.exit(1); });
