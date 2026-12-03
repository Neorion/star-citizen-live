# upstream-sync

Brings an upstream GoonCitizen ref (`GoonCitizen/star-citizen-live`) into the
Rust rebuild and reports what it costs. Python 3 standard library only, so it
runs anywhere git, Node and cargo already run (CI included) without adding a
crate to the workspace or a build step before it can read a git tree. It
drives `git`, `node` and `cargo`; it never pushes, never writes to a remote,
and never touches the current branch or working tree.

## Why trees, not merges

`rust-rebuild` is based on upstream `feature/rsi` b9c88e6, a squashed root
commit. Upstream `master` shares no history with it, so `git merge` cannot
work there. The tool does not need shared history: it composes the new tree
directly.

- Non-Rust files: exactly the upstream ref's tree.
- `rust/`, `.github/workflows/rust.yml`, `.github/workflows/upstream-drift.yml`
  and the root `README.md` (which describes the Rust app): the fork's,
  unchanged.
- The fork's JS sidecar delta (sidecar mode, `rust/docs/sidecar.md`):
  re-applied from `patches/`, one patch per file.
- `rust/UPSTREAM.md`: the upstream commit the result came from, so the next
  sync diffs from it.

The first commit of a sync branch has two parents (the fork commit and the
upstream commit), so git records where both sides came from and later syncs
to a ref that does share history can also use ordinary git tools.

## Commands

```
python3 rust/tools/upstream-sync/sync.py export-patches      # after changing the fork's JS delta
python3 rust/tools/upstream-sync/sync.py check-patches       # CI: patches/ still match the branch
python3 rust/tools/upstream-sync/sync.py sync upstream/feature/passport \
    --label feature/passport --report /tmp/passport.md \
    [--dry-run] [--npm-ci | --node-modules DIR] [--cargo 'cargo +1.100.1'] [--offline] \
    [--cargo-target-dir rust/target] [--notes notes.md] [--keep-worktree] [--strict]
```

`--cargo-target-dir DIR` builds in `DIR/upstream-sync`, never in `DIR` itself:
test binaries embed their source folder, so sharing a target folder with the
repo's own build would hand stale binaries back to it.

The upstream ref must already be fetched (read-only), for example
`git fetch https://github.com/GoonCitizen/star-citizen-live.git +refs/heads/master:refs/remotes/upstream/master`.

Without `--dry-run`, `sync` leaves a local branch `upstream-sync/<ref>-<commit>`
with up to three commits: upstream tree plus fork Rust tree; the re-applied
patch series plus `rust/UPSTREAM.md`; regenerated golden files when the new JS
parses the fixtures differently. Nothing is merged; merging the branch into
`rust-rebuild` is a separate, reviewed step.

## The report

1. Header: how the ref relates to our base (newer, older, diverged,
   unrelated), files changed, whether the patch series applied, test results.
2. Patch series: each patch applied cleanly, with a 3-way merge, or
   conflicted (with the conflict excerpt).
3. Changed files by effect, sorted with `port-map.json`: carried by the
   sidecar, served as is, packaging (Node engine and `@fabric/*` pins, which
   the installer must follow), or needing a Rust port (parser, history store,
   tail, local routes, Electron shell behaviour).
4. `services/LiveRelay.js` split by method and route block (inferred), with
   the parts the Rust log engine mirrors marked for review.
5. Golden check (verified): `rust/golden/gen.js` run against the new JS,
   compared line by line with the Rust parser's own output
   (`cargo run -p gc-parse --example golden_dump`) and with the old JS output;
   history files compared by key path.
6. UI components mapped to their Rust crate and module, with a size estimate
   from the diff (an estimate, not a measured effort).
7. Routes added and removed (inferred by pattern from the JS), who serves each
   in the Rust build (gc-server natively, or passed through to the sidecar),
   and Rust screens that call a removed route.
8. Tests on the synced tree: the sidecar Node test and `cargo test --workspace`.

Reports carry no machine paths (replaced by placeholders); the fixtures they
quote are the placeholder golden fixtures.

## When a patch conflicts

1. Run `sync` without `--dry-run` (optionally `--keep-worktree`).
2. Check out the new branch, apply the conflicting patch with
   `git apply --3way rust/tools/upstream-sync/patches/<name>`, resolve, commit.
3. On that branch run `sync.py export-patches` (it diffs against the new base
   in `rust/UPSTREAM.md`) and commit the refreshed `patches/`.
4. Run the gate and review the report before merging into `rust-rebuild`.

## Keeping the port map current

`port-map.json` says where each JS file and component lives in Rust and
which routes gc-server answers itself. Update it when a screen or a route
moves into Rust, or the report will sort that change wrongly.

## Limits (inferred parts)

- Routes are found by pattern (`pathname === …`, `new RegExp(…)`, sub-routers
  matching `rest` under a `BASE` constant). Routes built another way are missed.
- LiveRelay hunks are attributed to the enclosing method, or inside `_handle`
  to the nearest route above; a hunk between two route blocks can be
  attributed to the wrong one.
- Rust call sites of removed routes are found from string literals; a path
  built at run time is missed, and a page route with the same name can match.
