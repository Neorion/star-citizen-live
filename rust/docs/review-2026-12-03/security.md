# Security, integration, packaging and rule review: GoonCitizen Rust rebuild

Reviewed: `rust-rebuild` at commit 9bd3225 (frozen copy). Reviewer slice: security, integration, packaging, project-rule compliance.
Labels: **verified** means I ran something that showed it. **inferred** means I read it in the code but did not run it.

## Summary in plain words

The Rust app is mostly well defended. Its local web server only listens on this computer and checks two things on each request: the Host header, which blocks DNS rebinding (a trick that makes a website look like it is on your own machine), and the Origin header, which blocks cross-site request forgery (CSRF: a website quietly sending commands to your local app). The sensitive Node sidecar routes for keys, signing and unlocking are blocked at the web port, and I could not get around that block with 13 URL tricks. The updater turns down every update until a real release key exists (the tests pass). History, fixtures and screenshots contain no personal game data, secrets or signing keys, and nothing pushes or publishes anywhere.

There is no critical or high issue. The two medium issues both come down to the same point: a program on the same computer is trusted more than it needs to be.

1. **The bridge trusts whatever answers on the sidecar's port.** Another local program that grabs that port, for example while the sidecar restarts after a crash, receives the per-launch token and the identity's private key. **verified**
2. **The web port still forwards some routes that act as your identity.** The worst one is "accept a device link", which signs approval for a device and hub that the caller chooses. It is an Android-only route that Electron never exposed. The forwarding is **verified**. What the JS then does is **inferred**.

Smaller items: websites can still trigger the sidecar's read-only (GET) routes, the weekly upstream-drift check has never run, CI actions are pinned by tag rather than by exact commit, and the app-folder search falls back to parent folders.

## Findings, most severe first

### 1. Medium: the sidecar bridge hands the key and token to whatever is listening on the sidecar port

- **Where:** `rust/crates/gc-bridge/src/sidecar.rs:286-339` (`launch` accepts any healthy reply on the port), `:392-418` (a restart reuses the same port and then calls `reunlock`), `:465-478` (`reunlock` re-sends the stored key), `rust/crates/gc-bridge/src/process.rs:118-126` (`pick_free_port` finds a free port and then releases it).
- **What goes wrong:** The bridge decides the sidecar is up when *something* on `127.0.0.1:<port>` answers the health route with `ok:true`. It never checks that the answer came from the Node process it just started. Every request, health checks included, carries the per-launch token. After a restart the bridge automatically re-sends the stored identity key (the `xprv`, meaning the extended private key) to the same port.
- **Scenario:** The sidecar crashes or hangs. The bridge waits at least 0.5 s and then restarts it on the **same** port. In that gap, another program on the PC binds the port. That could be another Windows account on the same machine (loopback is shared by every account) or a low-privilege or sandboxed process. The new Node process fails to bind and exits, but the squatter has already answered "healthy". The bridge then sends it the token and, with no user action, the private key. With the token, the squatter can also call the real sidecar's key and sign routes directly later.
- **Evidence: verified.** I wrote a scratch test (not committed) with a fake listener on the configured port and a stand-in sidecar script that exits after 300 ms, as a Node process that lost the port would. `Sidecar::start` succeeded, `unlock` returned the squatter's reply, and the squatter received both the `X-Sidecar-Token` header and the key text ("key leaked=true; token sent=true").
- **Fix options:**
  - (a) Start Node with `PORT=0` and read the real port from the child's own stdout line, `listening on http://127.0.0.1:<port>`. The JS already prints it and docs/sidecar.md already documents it. Only the child can write to that pipe. Pick a new port on every restart. **Recommended.** Size S.
  - (b) Also make the sidecar prove who it is: the bridge sends a random challenge to health, and the sidecar answers with an HMAC (a keyed hash) of the challenge using the token. Send the token itself only after that proof. Size S-M.
  - (c) Check that the listening socket belongs to the child's process ID (process ID lookup by port on each operating system). Fragile across systems. Size M.

### 2. Medium: the web port still forwards identity-acting sidecar routes, including the Android-only device-link "accept"

- **Where:** `rust/crates/gc-server/src/proxy.rs:21-38` (a blocklist of 8 exact paths, with everything else forwarded with the token added), `functions/fabricDeviceLinkLocalHttp.js:155-287` (`/services/star-citizen/device-links/{offer,tick,accept,pending,cancel}`, enabled because `_isAndroidMode()` is true in sidecar mode, `services/LiveRelay.js:4906-4910`), `functions/fabricDeviceLinkClient.js:74-125`, `services/LiveRelay.js:9101-9130` (`identity/cross-sign`).
- **What goes wrong:** gc-server is meant to keep "keys, signing, unlock" away from anything except the Rust app (docs/sidecar.md, DECISIONS item 12). It does this with a blocklist, though, and every route not on the list is forwarded with the token added. In sidecar mode that includes the Android-only device-link API. `POST …/device-links/accept` takes `hubBase`, `sessionId`, `nonce`, `label` and `initiator.id` from the request body. It then signs a device-link message with the **unlocked identity** for that chosen initiator and posts it to the chosen hub. Electron mode answers 404 for these routes, so this exposure is new. `identity/cross-sign` (publish a cross-signature for a chosen `peerPubkey`) is also reachable, but Electron had that too.
- **Who can reach it:** Any program on the PC, including other Windows accounts, by sending a POST with no Origin header. A browser page from another site cannot, because the Origin check blocks it. A script-injection (XSS) bug in the dashboard page served from 127.0.0.1:3041 could, because that page counts as the same site.
- **Evidence:** **Verified** that gc-server forwards `POST /services/star-citizen/device-links/accept` to a real sidecar process with the token: the reply came from the Node relay itself, not a 404 or 401 from gc-server. **Inferred** that the JS then signs. I could not run it end to end because the local `node_modules` hold a different `@fabric/http` version than this branch pins, and I was not allowed to install anything.
- **Fix options:**
  - (a) Add `/services/star-citizen/device-links/` (as a prefix) and `identity/cross-sign` (both spellings) to the gc-server block, and drive device linking from the Rust app over its own client. **Recommended now.** Size S.
  - (b) Turn the blocklist into an allowlist of the routes the dashboard actually uses (port-specs/bridge.md section 2 already lists them). New sensitive routes from upstream would then be closed until someone allows them. **Recommended next**, especially before the Passport sync, which adds identity routes. Size M.
  - (c) Keep `_isAndroidMode()` false for the device-link local API in sidecar mode (one line in a patched JS file). Size S, but it only covers this route.

### 3. Low: websites can trigger the sidecar's GET routes

- **Where:** `rust/crates/gc-server/src/guard.rs:87-103` (GET, HEAD and OPTIONS skip the Origin check).
- **What goes wrong:** Any website the user visits can make the browser send `GET http://127.0.0.1:3041/…`. The Host header is still correct, so the request passes and gc-server forwards it with the token. The page cannot *read* the answer, because no cross-origin (CORS) headers come back. Any GET that *does* something still runs, though. One example: `GET …/device-links/pending?hub=<any URL>` makes the sidecar fetch a URL the website chooses from the user's machine (blind request forgery). Newer Chrome versions ask before a public site talks to the local network, but other browsers do not.
- **Evidence:** **Verified** that a GET with `Origin: https://evil.example` and `Sec-Fetch-Site: cross-site` was forwarded to the real sidecar. **Inferred** that the `pending` route fetches the given hub.
- **Fix options:**
  - (a) Refuse `Sec-Fetch-Site: cross-site` on every method, except top-level page loads of the dashboard paths (where `Sec-Fetch-Mode` is `navigate`). **Recommended.** Size S.
  - (b) Also refuse any request whose Origin header is present and not allowed, whatever the method. Size S.

### 4. Low (integration): the weekly upstream-drift check has never run

- **Where:** `.github/workflows/upstream-drift.yml:17-18`, and PICKUP.md line 197 ("When `master` moves, the weekly `upstream-drift` workflow reports it").
- **What goes wrong:** GitHub runs scheduled workflows only from the repository's default branch. The fork's default branch is `master`, which has no `.github/workflows` folder. GitHub's workflow list for the fork shows only `rust`. So the weekly report never runs, and the "Run workflow" button is not offered either.
- **Evidence: verified** with read-only GitHub API calls: the default branch is `master`, `.github/workflows` on `master` returns 404, and the registered workflows are only `rust`.
- **Latent risk if it is moved to `master` as written:** it runs upstream's code (tests, and `cargo test` on the synced tree) in the fork's CI and **saves** a Rust build cache. Code running in a job can write cache entries that other jobs restore. A compromised upstream or dependency could then try to slip altered build output into the `windows-msi` artifact. `npm ci --ignore-scripts`, `contents: read` and `persist-credentials: false` already reduce this.
- **Fix options:**
  - (a) Neo decides whether to put this one workflow file on `master`. That is a change to `master`, so it needs his ok. Add `save-if: false` to its rust-cache step, or drop the cache. **Recommended.** Size S.
  - (b) Run it by hand from an agent session with `sync.py --dry-run` and correct PICKUP.md to say so. Size S.

### 5. Low (supply chain): CI actions pinned by tag, not by commit

- **Where:** `.github/workflows/rust.yml:24-28, 57-65, 86-104, 160-173`, and `upstream-drift.yml:31-44, 68`.
- **What goes wrong:** `dtolnay/rust-toolchain@stable`, `Swatinem/rust-cache@v2` and `actions/*@v4/v5` follow whatever their maintainers point the tag at. A hijacked third-party action runs in the job that builds the MSI and the exe that Neo would install for testing. The token is read-only and no secrets are used, so the risk is a tampered artifact, not a repository takeover.
- **Evidence: inferred** (read).
- **Fix options:**
  - (a) Pin each action to a full commit SHA, with the tag in a comment, and let Dependabot propose bumps. **Recommended.** Size S.
  - (b) Pin only the two third-party actions. Size S.

### 6. Low: the app-folder search falls back to parent folders and the working folder

- **Where:** `rust/crates/gc-bridge/src/process.rs:80-112`, also used for the web assets in `gc-app/src/runtime.rs:128-137`.
- **What goes wrong:** If `<install>\app\scripts\node.js` is missing (for example after a broken install or uninstall), the search climbs the parent folders up to the drive root and then tries the folder the app was started from. It runs the first `scripts/node.js` it finds as the user. On a default Windows setup any account can create `C:\app\scripts\node.js`, so another user on a shared PC could plant code that runs as Neo.
- **Evidence: inferred** (read). The normal installed layout finds `app\` first and is not affected.
- **Fix options:**
  - (a) In a packaged build (the bundled `node\node.exe` exists next to the exe), accept only `<exe dir>\app` and fail otherwise. Keep the climbing search for development builds. **Recommended.** Size S.
  - (b) Stop the climb at the user's profile folder or the repository root. Size S.

## Checked and fine

- **Binding:** the web server binds 127.0.0.1 and refuses other addresses unless `allow_non_loopback` is set. The sidecar always binds 127.0.0.1 (`LiveRelay._httpListenHost`). **inferred**
- **DNS rebinding and cross-site POSTs:** Host must be a loopback name with the bound port, and POST, PUT and DELETE from foreign origins are refused. Covered by the existing gc-server tests, which pass. **inferred from code and tests**
- **Blocklist robustness:** 13 path tricks (fragment, query, `%73ign`, trailing slash, `//`, `%00`, `;`, `%2F`, `.%2E`, absolute URL, `*` and others) either stay blocked or reach Node as a path that matches no sensitive route. Checked against Node 24's own URL parser. **verified**
- **Header handling:** incoming `X-Sidecar-Token`, `Origin` and `Host` are stripped before forwarding, so the sidecar adds no CORS headers. Hop-by-hop headers are dropped, which means no WebSocket upgrade. **verified** (the echo showed `origin: null`)
- **Limits and file serving:** request body capped at 4 MiB with a JSON content type. Map and asset files are an exact allowlist, snapshot ids are validated, and `rescan` accepts only already-known log files. **inferred**
- **Auth parity with `functions/httpRemoteAuth.js`:** that file only enforces a session for hosted or LAN-shared modes, and loopback was always trusted. The Rust server is loopback-only and adds Host and Origin checks, so it is stricter than the JS. **inferred**
- **Token handling:** 32 random bytes from the operating system, compared in constant time in JS, deleted from `process.env` after reading, redacted in Debug output, and zeroized (wiped from memory) on the Rust side. **inferred** (the unit tests pass)
- **Sidecar environment:** `FABRIC_XPRV/SEED/MNEMONIC/PASSWORD` are removed before spawning. The sidecar stops when the app dies (stdin end-of-file), so no orphan processes are left. Restarts back off from 0.5 s to 30 s. The client has timeouts and a 16 MiB reply cap. **inferred**
- **Updater:** the placeholder key refuses every update before any download (25 gc-update tests pass, including `shipped_key_is_still_the_placeholder`; **verified**). Ed25519 uses strict verification, and the signature binds the version, so a signed old MSI cannot be relabelled. Downgrades, pre-releases, drafts, non-https addresses, foreign hosts, redirects off GitHub's content delivery hosts and oversize downloads are all refused. The MSI is re-verified before `msiexec` runs, and `msiexec` is called by its full path. **inferred**
- **sign-release:** keygen will not overwrite a key file, writes it with owner-only permissions (0600) on Unix, and no key is in the repository. **inferred**
- **Installer:** the Node zip is checked against both a pinned SHA-256 and nodejs.org's SHASUMS file. App files come only from `git ls-files`, so `.env` and other untracked files cannot slip in. `npm ci` uses the committed lockfile. The MSI is per-user and asks for no elevation. **inferred**
- **CI:** `permissions: contents: read`, no `pull_request_target` trigger, no secrets, no publish or push steps. The drift workflow checks its `ref` input before use. `sync.py` never pushes and uses `npm --ignore-scripts`. **inferred**
- **Rule 5 (no personal data) and no secrets:** I checked the 98 commits since the upstream base. Every commit is authored by the Claude noreply address. Added lines contain only placeholder pilots (`TestPilot`, `TestPilotTwo`, `Outlaw-Joe`), placeholder ids (`9000000000xx`), documentation-range IP addresses, and no user folder paths. The only key material is the public BIP39 test vector ("abandon … about"). The screenshots I opened (game log, seed backup, identity) show synthetic paths, hidden seed words and a throwaway demo key. **verified** (pattern search over `git log -p` and an image check)
- **No upstream pushes:** the `upstream` remote's push URL is disabled, and no workflow or tool creates releases, pull requests or issues. **verified** (grep and `git remote -v`)
- **Screen capture:** off by default. It captures the whole primary monitor, the same as Electron's `screenshot-desktop`. That is a privacy note for the settings text, not a regression. **inferred**
- **Known and already tracked:** the Fabric peer listens on all network interfaces on port 7777 by default (DECISIONS open item 6). The MSI and exe are not code-signed (Wave 3 note).

## Notes on method

- The probes ran in a throwaway copy of `rust/` under the review-scratch-sec folder, using the shared cargo target. Nothing in the review tree or the main checkout was changed.
- The real-sidecar run used the main checkout's `node_modules` read-only through `NODE_PATH`. Its `@fabric/http` is a different version than this branch pins, so the routes that need it failed with an export error. That is why finding 2 is only partly verified.
