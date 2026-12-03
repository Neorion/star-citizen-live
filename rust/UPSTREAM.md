# Upstream base

The non-Rust part of this branch is exactly the upstream tree named
below, plus the fork's JS sidecar patch series
(`rust/tools/upstream-sync/patches/`). The Rust tree (`rust/`) and the
fork's workflows (`rust.yml`, `upstream-drift.yml`) and the root `README.md`
are fork-only. `sync.py`
reads this file to diff the next upstream ref against this base. Written
by the tool; edit only the prose, never the block.

```
repo: GoonCitizen/star-citizen-live
ref: feature/passport
commit: dfbe14d782170c1fa3fa42879c588fe6e0370343
tree: be5ce128e58486baa6ffe793735e7723793f6537
date: 2026-11-20T14:05:57-05:00
synced-at: 2026-12-03T00:43:27+00:00
fork-commit: 9bd3225071b5134efde145eb818110d00014f6a1
```

Patch series applied at this sync:

- `0001-functions-androidRelaySettings.js.patch`: applied cleanly
- `0002-functions-sidecarHttp.js.patch`: applied cleanly
- `0003-scripts-node.js.patch`: applied with a 3-way merge (no conflict)
- `0004-services-LiveRelay.js.patch`: CONFLICT (1 conflict regions in services/LiveRelay.js; not applied) U services/LiveRelay.js
- `0005-tests-relay-sidecar-mode.test.js.patch`: applied cleanly
