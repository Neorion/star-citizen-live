# Upstream base

The non-Rust part of this branch is exactly the upstream tree named
below, plus the fork's JS sidecar patch series
(`rust/tools/upstream-sync/patches/`). The Rust tree (`rust/`) and
`.github/workflows/rust.yml` are fork-only. `rust/tools/upstream-sync/sync.py`
reads this file to diff the next upstream ref against this base. Written
by the tool; edit only the prose, never the block.

```
repo: GoonCitizen/star-citizen-live
ref: feature/rsi
commit: b9c88e6855b674cd2a438fb012acf0a43d95e5b0
tree: 9af2eaf51f5e2c4c859b0ed5ec35bc147cc0fc52
date: 2026-10-13T22:56:01-04:00
synced-at: 2026-12-02T09:22:47+00:00
fork-commit: -
```
