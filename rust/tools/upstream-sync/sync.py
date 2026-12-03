#!/usr/bin/env python3
"""Bring an upstream GoonCitizen ref into the Rust rebuild, and report what it costs.

Python 3 standard library only. Read rust/tools/upstream-sync/README.md first.

  sync.py export-patches          regenerate patches/ (the fork's JS sidecar delta)
  sync.py check-patches           fail if patches/ no longer matches the branch
  sync.py sync <ref> [options]    build a sync branch for <ref> and write a report

The sync never pushes, never writes to a remote and never touches the current
branch or working tree: it composes trees with git plumbing, checks the result
out in a temporary worktree, and either leaves a local branch (default) or
throws everything away (--dry-run).
"""

import argparse
import datetime as _dt
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PATCH_DIR_REL = "rust/tools/upstream-sync/patches"
PORT_MAP_REL = "rust/tools/upstream-sync/port-map.json"
UPSTREAM_MD_REL = "rust/UPSTREAM.md"
FORK_KEEP = ("rust", ".github/workflows/rust.yml", ".github/workflows/upstream-drift.yml", "README.md")
SIDECAR_TEST = "tests/relay/sidecar-mode.test.js"
CO_AUTHOR = "Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
MAX_LIST = 40


# --------------------------------------------------------------------- git

class Git:
    def __init__(self, cwd, index=None):
        self.cwd = cwd
        self.index = index

    def run(self, *args, check=True, input=None, env_extra=None):
        env = dict(os.environ)
        if self.index:
            env["GIT_INDEX_FILE"] = self.index
        if env_extra:
            env.update(env_extra)
        p = subprocess.run(["git", *args], cwd=self.cwd, env=env, input=input,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        if check and p.returncode != 0:
            raise SystemExit("git %s failed:\n%s" % (" ".join(args), p.stderr.decode("utf-8", "replace")))
        return p

    def out(self, *args, **kw):
        return self.run(*args, **kw).stdout.decode("utf-8", "replace").strip()

    def ok(self, *args):
        return self.run(*args, check=False).returncode == 0

    def show(self, spec):
        p = self.run("show", spec, check=False)
        return p.stdout.decode("utf-8", "replace") if p.returncode == 0 else None


def ident_env(git):
    """Commit identity: the repo's own, else a neutral one (CI has none)."""
    env = {}
    if not git.out("config", "user.name", check=False):
        env.update(GIT_AUTHOR_NAME="upstream-sync", GIT_COMMITTER_NAME="upstream-sync")
    if not git.out("config", "user.email", check=False):
        env.update(GIT_AUTHOR_EMAIL="upstream-sync@localhost", GIT_COMMITTER_EMAIL="upstream-sync@localhost")
    return env


def is_fork_path(path):
    return any(path == k or path.startswith(k + "/") for k in FORK_KEEP)


def non_fork_pathspec():
    return ["--", "."] + [":(exclude)%s" % k for k in FORK_KEEP]


# ------------------------------------------------------------ UPSTREAM.md

def read_upstream_md(git, rev="HEAD"):
    if rev is None:
        fp = os.path.join(git.cwd, UPSTREAM_MD_REL)
        text = open(fp, encoding="utf-8").read() if os.path.exists(fp) else None
    else:
        text = git.show("%s:%s" % (rev, UPSTREAM_MD_REL))
    if text is None:
        raise SystemExit("%s missing at %s: run `sync.py export-patches --init-base <commit> --ref <name>` once." % (UPSTREAM_MD_REL, rev))
    info = {}
    for key in ("commit", "ref", "tree", "date", "synced-at", "fork-commit"):
        m = re.search(r"^%s:\s*(\S+)\s*$" % re.escape(key), text, re.M)
        if m:
            info[key] = m.group(1)
    if not re.fullmatch(r"[0-9a-f]{40}", info.get("commit", "")):
        raise SystemExit("%s has no `commit: <40 hex>` line" % UPSTREAM_MD_REL)
    return info


def upstream_md_text(info, patch_results=None):
    lines = [
        "# Upstream base",
        "",
        "The non-Rust part of this branch is exactly the upstream tree named",
        "below, plus the fork's JS sidecar patch series",
        "(`rust/tools/upstream-sync/patches/`). The Rust tree (`rust/`) and the",
        "fork's workflows (`rust.yml`, `upstream-drift.yml`) and the root `README.md`",
        "are fork-only. `sync.py`",
        "reads this file to diff the next upstream ref against this base. Written",
        "by the tool; edit only the prose, never the block.",
        "",
        "```",
        "repo: GoonCitizen/star-citizen-live",
        "ref: %s" % info["ref"],
        "commit: %s" % info["commit"],
        "tree: %s" % info["tree"],
        "date: %s" % info["date"],
        "synced-at: %s" % info["synced-at"],
        "fork-commit: %s" % info.get("fork-commit", "-"),
        "```",
        "",
    ]
    if patch_results:
        lines += ["Patch series applied at this sync:", ""]
        lines += ["- `%s`: %s" % (name, res) for name, res in patch_results]
        lines.append("")
    return "\n".join(lines)


# ------------------------------------------------------------ patch series

def delta_files(git, base):
    out = git.out("diff", "--name-only", base, "HEAD", *non_fork_pathspec())
    return [f for f in out.splitlines() if f]


def patch_name(i, path):
    return "%04d-%s.patch" % (i, re.sub(r"[^A-Za-z0-9._-]+", "-", path).strip("-"))


def build_patches(git, base):
    """{name: text} for one patch per changed file, plus the series order."""
    files = delta_files(git, base)
    patches, order = {}, []
    for i, path in enumerate(files, 1):
        diff = git.run("diff", "--binary", "--full-index", base, "HEAD", "--", path).stdout.decode("utf-8", "replace")
        commits = git.out("log", "--format=%h %s", "%s..HEAD" % base, "--", path).splitlines()
        header = ["Fork delta for %s over upstream %s." % (path, base[:12]),
                  "Generated by rust/tools/upstream-sync/sync.py export-patches; do not edit by hand.",
                  "Commits on the fork that shaped it (newest first):"]
        header += ["  %s" % c for c in commits[:20]]
        name = patch_name(i, path)
        patches[name] = "\n".join(header) + "\n\n" + diff
        order.append(name)
    return patches, order


def cmd_export_patches(args):
    git = Git(repo_root())
    if args.init_base:
        commit = git.out("rev-parse", "%s^{commit}" % args.init_base)
        info = {"ref": args.ref or args.init_base, "commit": commit,
                "tree": git.out("rev-parse", "%s^{tree}" % commit),
                "date": git.out("show", "-s", "--format=%cI", commit),
                "synced-at": git.out("show", "-s", "--format=%cI", "HEAD"),
                "fork-commit": "-"}
        with open(os.path.join(git.cwd, UPSTREAM_MD_REL), "w", encoding="utf-8") as f:
            f.write(upstream_md_text(info))
        base = commit
    else:
        base = read_upstream_md(git, None)["commit"]
    patches, order = build_patches(git, base)
    pdir = os.path.join(git.cwd, PATCH_DIR_REL)
    os.makedirs(pdir, exist_ok=True)
    for f in os.listdir(pdir):
        if f.endswith(".patch") or f == "series":
            os.remove(os.path.join(pdir, f))
    for name in order:
        with open(os.path.join(pdir, name), "w", encoding="utf-8", newline="\n") as f:
            f.write(patches[name])
    with open(os.path.join(pdir, "series"), "w", encoding="utf-8", newline="\n") as f:
        f.write("".join(n + "\n" for n in order))
    print("wrote %d patches over %s" % (len(order), base[:12]))


def stored_patches(root):
    pdir = os.path.join(root, PATCH_DIR_REL)
    series = os.path.join(pdir, "series")
    if not os.path.exists(series):
        return []
    names = [l.strip() for l in open(series, encoding="utf-8") if l.strip() and not l.startswith("#")]
    return [(n, os.path.join(pdir, n)) for n in names]


def cmd_check_patches(args):
    root = repo_root()
    git = Git(root)
    base = read_upstream_md(git, None)["commit"]
    want, order = build_patches(git, base)
    have = {n: open(p, encoding="utf-8").read() for n, p in stored_patches(root)}
    stale = [n for n in order if have.get(n) != want[n]] + [n for n in have if n not in want]
    if stale:
        print("patch series is stale (run sync.py export-patches): " + ", ".join(stale))
        return 1
    print("patch series matches the branch (%d patches over %s)" % (len(order), base[:12]))
    return 0


# ------------------------------------------------------------ port map

def load_port_map(root):
    with open(os.path.join(root, PORT_MAP_REL), encoding="utf-8") as f:
        return json.load(f)


def classify(path, pm):
    for rule in pm["file_rules"]:
        if fnmatch.fnmatchcase(path, rule["glob"]):
            return rule
    return {"category": "none"}


# ------------------------------------------------------------ routes

_ROUTE_PATTERNS = [
    re.compile(r"pathname\s*===\s*(`[^`\n]*`|'[^'\n]*'|base\b)"),
    re.compile(r"pathname\.startsWith\(\s*(`[^`\n]*`|'[^'\n]*')\s*\)"),
    re.compile(r"new\s+RegExp\(\s*`(\^[^`]*)`"),
    re.compile(r"/(\^\\/[^\n]*?)/[gimsuy]*\.test\(\s*pathname"),
    re.compile(r"pathname\.match\(\s*/(\^\\/[^\n]*?)/[gimsuy]*\s*\)"),
]


def _norm_route(raw, prefix_match=False):
    s = raw.strip()
    if s == "base":
        return "P"
    if s[:1] in "`'":
        s = s[1:-1]
    s = s.replace("(?:${base})?", "[P]").replace("${base}", "P")
    s = s.replace("${PREFIX}", "P").replace("${P}", "P")
    s = s.lstrip("^").rstrip("$")
    s = s.replace("\\/?", "").replace("/?", "")
    s = s.replace("\\/", "/").replace("\\.", ".")
    s = re.sub(r"\(\[\^/\]\+\)|\[\^/\]\+", ":id", s)
    s = re.sub(r"\(\.[+*]\)|\.\*|\.\+", "*", s)
    s = re.sub(r"\(\?:([^()]*)\)", r"{\1}", s)
    s = re.sub(r"\(([a-z0-9_|-]+)\)", r"{\1}", s)
    if s.startswith("/services/star-citizen"):
        s = "P" + s[len("/services/star-citizen"):]
    if len(s) > 1 and s.endswith("/"):
        s = s.rstrip("/") if not prefix_match else s
    if prefix_match:
        s = s.rstrip("/") + "/*"
    if "${" in s or not (s.startswith("/") or s.startswith("P") or s.startswith("[P]")):
        return None
    if s not in ("P", "[P]") and not re.fullmatch(r"(\[P\]|P)?(/[A-Za-z0-9_.:*{}|-]*)+", s):
        return None
    return s


_MOUNT_RX = re.compile(r"^const\s+([A-Z_]*(?:BASE|PREFIX))\s*=\s*'(/[^'\n]*)'", re.M)
_REST_PATTERNS = [
    re.compile(r"\brest\s*===\s*'(/[^'\n]*)'"),
    re.compile(r"/(\^\\/[^\n]*?)/[gimsuy]*\.(?:exec|test)\(\s*rest\b"),
    re.compile(r"\brest\.match\(\s*/(\^\\/[^\n]*?)/[gimsuy]*\s*\)"),
]


def extract_routes(text):
    out = set()
    if not text or "pathname" not in text:
        return out
    for i, rx in enumerate(_ROUTE_PATTERNS):
        for m in rx.finditer(text):
            r = _norm_route(m.group(1), prefix_match=(i == 1))
            if r:
                out.add(r)
    # Sub-routers that match a `rest` path below a mount constant.
    mounts = {v for _, v in _MOUNT_RX.findall(text)}
    mount = mounts.pop() if len(mounts) == 1 else "<mount>"
    for rx in _REST_PATTERNS:
        for m in rx.finditer(text):
            r = _norm_route(m.group(1))
            if r and r.startswith("/"):
                full = _norm_route("'" + mount.rstrip("/") + r + "'") if mount != "<mount>" else None
                out.add(full or (mount + r))
    return out


def routes_at(git, tree):
    files = [f for f in git.out("ls-tree", "-r", "--name-only", tree, "--", "services", "functions").splitlines()
             if f.endswith(".js")]
    routes = {}
    for f in files:
        for r in extract_routes(git.show("%s:%s" % (tree, f))):
            routes.setdefault(r, set()).add(f)
    return routes


def expand_route(r):
    if r.startswith("[P]"):
        rest = r[3:]
        return {"P" + rest, rest or "/"}
    return {r}


def _route_match(r, patterns):
    for e in expand_route(r):
        for p in patterns:
            if p == e:
                return True
            if p.endswith("/*") and (e == p[:-2] or e.startswith(p[:-1])):
                return True
            if fnmatch.fnmatchcase(e.replace(":id", "x"), p.replace(":id", "*")):
                return True
    return False


_RS_LIT = re.compile(r'"((?:/services/star-citizen)?/[A-Za-z][A-Za-z0-9_/{}.:-]*)')
RUST_CALLER_DIRS = ("rust/crates/gc-screens-", "rust/crates/gc-app/src/", "rust/crates/gc-insights/src/",
                    "rust/crates/gc-ledger/src/", "rust/crates/gc-screen/src/")


def rust_route_literals(git, rev):
    """{normalised tail: [file:line]} for path-like string literals in the
    Rust screens (test code skipped). Tails have no /services/star-citizen."""
    files = [f for f in git.out("ls-tree", "-r", "--name-only", rev, "--", "rust/crates").splitlines()
             if f.endswith(".rs") and f.startswith(RUST_CALLER_DIRS) and "/tests/" not in f
             and not f.endswith(("tests.rs", "ui_tests.rs"))]
    out = {}
    for f in files:
        text = git.show("%s:%s" % (rev, f)) or ""
        for n, line in enumerate(text.splitlines(), 1):
            if line.strip().startswith("#[cfg(test)]"):
                break
            if line.strip().startswith("//"):
                continue
            for m in _RS_LIT.finditer(line):
                t = m.group(1)
                if t.startswith("/services/star-citizen"):
                    t = t[len("/services/star-citizen"):] or "/"
                t = re.sub(r"\{[^}]*\}", ":id", t).rstrip("/") or "/"
                out.setdefault(t, []).append("%s:%d" % (f[len("rust/crates/"):], n))
    return out


def route_tail(r):
    for pre in ("[P]", "P"):
        if r.startswith(pre):
            return r[len(pre):] or "/"
    return r


def rust_callers(route, lits):
    tail = route_tail(route)
    if tail in ("/", "") or tail.startswith("/services/"):
        return []
    rx = re.compile("^" + re.escape(tail).replace(":id", "[^/]+").replace("\\*", ".*").replace("/\\*", "(/.*)?") + "$")
    hits = []
    for lit, where in lits.items():
        probe = lit.replace(":id", "x")
        if rx.match(probe) or rx.match(lit):
            hits += where
    return sorted(set(hits))


def route_owner(r, pm):
    nr = pm["rust_native_routes"]
    for key, label in (("sidecar_only", "sidecar-only (app's own Remote)"),
                       ("log", "Rust native (gc-server/gc-core)"),
                       ("fork_features", "Rust native fork feature"),
                       ("statics", "Rust static (gc-server statics.rs)"),
                       ("degraded_when_sidecar_down", "sidecar, with a Rust fallback")):
        if key == "statics" and r.startswith("[P]"):
            continue
        if _route_match(r, nr[key]):
            return key, label
    return "proxied", "sidecar (web port: only if on gc-server's WEB_ALLOWED list)"


# ------------------------------------------------------------ LiveRelay

_METHOD_RX = re.compile(r"^  (?:static\s+)?(?:async\s+)?(?:get\s+|set\s+)?([A-Za-z_$][\w$]*)\s*\([^)]*\)\s*\{\s*$")


def method_spans(text):
    """[(start_line, name)] for class methods at two-space indent, 1-based."""
    spans = []
    for i, line in enumerate(text.splitlines(), 1):
        m = _METHOD_RX.match(line)
        if m and m.group(1) not in ("if", "for", "while", "switch", "catch", "function"):
            spans.append((i, m.group(1)))
    return spans


def enclosing(spans, line):
    name = None
    for start, n in spans:
        if start <= line:
            name = n
        else:
            break
    return name


def nearest_route_above(text_lines, line, floor):
    for i in range(min(line, len(text_lines)) - 1, max(floor, 0) - 1, -1):
        rs = extract_routes(text_lines[i])
        if rs:
            return sorted(rs)[0]
    return None


def liverelay_breakdown(git, old_tree, new_tree, pm):
    path = "services/LiveRelay.js"
    old, new = git.show("%s:%s" % (old_tree, path)), git.show("%s:%s" % (new_tree, path))
    if old is None or new is None or old == new:
        return None
    diff = git.out("diff", "-U0", old_tree, new_tree, "--", path)
    old_spans, new_spans = method_spans(old), method_spans(new)
    new_lines = new.splitlines()
    old_lines = old.splitlines()
    handle_start_new = next((s for s, n in new_spans if n == "_handle"), 0)
    handle_start_old = next((s for s, n in old_spans if n == "_handle"), 0)
    native = set(pm["liverelay_native_methods"]["methods"])
    touched = {}
    for m in re.finditer(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@.*\n((?:[-+\\].*\n?)*)", diff, re.M):
        o, oc, n, nc = int(m.group(1)), int(m.group(2) or 1), int(m.group(3)), int(m.group(4) or 1)
        size = max(oc, nc)
        where = set()
        own = sorted(extract_routes(m.group(5)))
        for side_line, spans, lines, hstart in ((n, new_spans, new_lines, handle_start_new),
                                                 (o, old_spans, old_lines, handle_start_old)):
            meth = enclosing(spans, max(side_line, 1))
            if meth == "_handle":
                # A hunk that adds or removes a route block belongs to that
                # route; otherwise to the nearest route above it.
                r = own[0] if own else nearest_route_above(lines, side_line, hstart)
                where.add("_handle " + (r or "(dispatcher top)"))
            elif meth:
                where.add(meth)
        for w in where:
            t = touched.setdefault(w, [0, 0])
            t[0] += 1
            t[1] += size
    rows = []
    for w, (hunks, lines) in sorted(touched.items()):
        if w.startswith("_handle "):
            route = w[len("_handle "):]
            key, label = route_owner(route, pm) if route.startswith(("/", "P", "[P]")) else ("proxied", "dispatcher")
            needs = key in ("log", "statics", "fork_features")
        else:
            needs = w in native
            label = "Rust log engine re-implements it" if needs else "sidecar only"
        rows.append((w, hunks, lines, label, needs))
    added = sorted(set(n for _, n in new_spans) - set(n for _, n in old_spans))
    removed = sorted(set(n for _, n in old_spans) - set(n for _, n in new_spans))
    return {"rows": rows, "added": added, "removed": removed}


# ------------------------------------------------------------ golden check

def _jsonl(path):
    rows = {}
    if not os.path.exists(path):
        return rows
    for raw in open(path, encoding="utf-8"):
        raw = raw.strip()
        if raw:
            v = json.loads(raw)
            rows[v.get("line")] = v
    return rows


def _field_diff(a, b):
    keys = sorted(set(a or {}) | set(b or {}))
    return [k for k in keys if (a or {}).get(k) != (b or {}).get(k)]


def _short(v, n=90):
    s = json.dumps(v, sort_keys=True)
    return s if len(s) <= n else s[: n - 3] + "..."


def compare_parse(js_dir, other_dir, other_label):
    res = []
    for f in sorted(os.listdir(js_dir)):
        if not f.endswith(".parse.jsonl"):
            continue
        js, other = _jsonl(os.path.join(js_dir, f)), _jsonl(os.path.join(other_dir, f))
        diffs = []
        for ln in sorted(set(js) | set(other), key=lambda x: (x is None, x)):
            a, b = js.get(ln), other.get(ln)
            if a != b:
                fields = _field_diff(a, b)
                kind = (a or b or {}).get("kind") or (a or b or {}).get("type") or "?"
                diffs.append({"line": ln, "kind": kind, "fields": fields,
                              "js": {k: (a or {}).get(k) for k in fields},
                              other_label: {k: (b or {}).get(k) for k in fields}})
        res.append({"file": f, "lines": len(js), "diffs": diffs})
    return res


def json_paths_diff(a, b, prefix="", out=None, cap=60):
    out = [] if out is None else out
    if len(out) >= cap:
        return out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a:
                out.append(("%s.%s" % (prefix, k), "only in the new JS"))
            elif k not in b:
                out.append(("%s.%s" % (prefix, k), "only in our golden file (missing from the new JS)"))
            else:
                json_paths_diff(a[k], b[k], "%s.%s" % (prefix, k), out, cap)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append((prefix or ".", "length %d -> %d" % (len(a), len(b))))
        else:
            for i, (x, y) in enumerate(zip(a, b)):
                json_paths_diff(x, y, "%s[%d]" % (prefix, i), out, cap)
    elif a != b:
        out.append((prefix or ".", "%s -> %s" % (_short(a, 40), _short(b, 40))))
    return out


# ------------------------------------------------------------ test parsing

def parse_tap(text):
    def get(k):
        found = re.findall(r"^# %s (\d+)$" % k, text, re.M)
        return int(found[-1]) if found else None
    failed = re.findall(r"^\s*not ok \d+ - (.+)$", text, re.M)
    hooks = re.findall(r"failureType: 'hookFailed'\s*\n\s*error: '([^'\n]{0,160})'", text)
    return {"tests": get("tests"), "pass": get("pass"), "fail": get("fail"), "cancelled": get("cancelled"),
            "failed": failed, "hooks": hooks}


def tap_line(t):
    s = "%s pass, %s fail" % (t["pass"], t["fail"])
    if t.get("cancelled"):
        s += ", %s cancelled" % t["cancelled"]
    if t.get("hooks"):
        s += " (setup failed: %s)" % t["hooks"][0]
    return s


def parse_cargo(text):
    passed = sum(int(x) for x in re.findall(r"test result: \w+\. (\d+) passed", text))
    failed = sum(int(x) for x in re.findall(r"test result: \w+\. \d+ passed; (\d+) failed", text))
    ignored = sum(int(x) for x in re.findall(r"(\d+) ignored", text))
    names = re.findall(r"^test (\S+) \.\.\. FAILED$", text, re.M)
    panics = {}
    for m in re.finditer(r"^---- (\S+) stdout ----\n(.*?)(?=^---- |\Z|^failures:$)", text, re.M | re.S):
        panics[m.group(1)] = "\n".join(m.group(2).strip().splitlines()[:12])
    build_error = bool(re.search(r"^error(\[E\d+\])?:", text, re.M)) and not passed
    return {"passed": passed, "failed": failed, "ignored": ignored, "names": names,
            "panics": panics, "build_error": build_error}


# ------------------------------------------------------------ helpers

def repo_root():
    return subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=HERE, check=True,
                          stdout=subprocess.PIPE).stdout.decode().strip()


class Scrubber:
    """Replaces machine paths with placeholders so reports carry no user paths."""

    def __init__(self):
        self.pairs = []

    def add(self, path, label):
        if path:
            for p in {os.path.abspath(path), os.path.realpath(path)}:
                self.pairs.append((p, label))
        self.pairs.sort(key=lambda x: -len(x[0]))

    def __call__(self, text):
        for p, label in self.pairs:
            text = text.replace(p, label)
        text = re.sub(r"/(?:home|Users)/[^/\s:'\"]+", "<home>", text)
        text = re.sub(r"\b(127\.0\.0\.1|localhost|\[::1\]):\d{2,5}\b", r"\1:<port>", text)
        text = re.sub(r"[A-Za-z]:\\Users\\[^\\\s:'\"]+", "<home>", text)
        return text


def run_cmd(cmd, cwd, env_extra=None, timeout=None):
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    try:
        p = subprocess.run(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           timeout=timeout)
        return p.returncode, p.stdout.decode("utf-8", "replace")
    except FileNotFoundError as e:
        return 127, str(e)
    except subprocess.TimeoutExpired as e:
        return 124, (e.stdout or b"").decode("utf-8", "replace") + "\n(timed out)"


def est(lines):
    if lines == 0:
        return "none"
    if lines < 60:
        return "S"
    if lines < 400:
        return "M"
    return "L"


def md_escape(s):
    return str(s).replace("|", "\\|")


# ------------------------------------------------------------ sync

def cmd_sync(args):
    root = repo_root()
    git = Git(root)
    pm = load_port_map(root)
    scrub = Scrubber()
    scrub.add(root, "<repo>")
    if args.node_modules:
        scrub.add(args.node_modules, "<node_modules>")
    if args.cargo_target_dir:
        scrub.add(args.cargo_target_dir, "<target>")
    scrub.add(tempfile.gettempdir(), "<tmp>")

    fork = git.out("rev-parse", "HEAD")
    dirty = git.out("status", "--porcelain", "--untracked-files=no")
    base = read_upstream_md(git)
    old = base["commit"]
    new = git.out("rev-parse", "%s^{commit}" % args.ref)
    old_tree, new_tree = git.out("rev-parse", old + "^{tree}"), git.out("rev-parse", new + "^{tree}")
    old_date = git.out("show", "-s", "--format=%cI", old)
    new_date = git.out("show", "-s", "--format=%cI", new)
    ref_label = args.label or re.sub(r"^(refs/remotes/|refs/heads/)", "", args.ref)
    report = {"ref": ref_label, "new": new, "old": old, "old_ref": base.get("ref", "?"),
              "old_date": old_date, "new_date": new_date, "fork": fork, "dirty": bool(dirty)}

    # Relationship between the two upstream commits.
    if old == new:
        rel = "same"
    elif git.ok("merge-base", "--is-ancestor", old, new):
        rel = "descendant"
    elif git.ok("merge-base", "--is-ancestor", new, old):
        rel = "ancestor"
    elif git.run("merge-base", old, new, check=False).returncode == 0:
        rel = "diverged"
    else:
        rel = "unrelated"
    report["relation"] = rel
    if rel in ("descendant", "diverged"):
        report["ahead"] = int(git.out("rev-list", "--count", "%s..%s" % (old, new)))
        report["behind"] = int(git.out("rev-list", "--count", "%s..%s" % (new, old)))
    elif rel == "ancestor":
        report["ahead"], report["behind"] = 0, int(git.out("rev-list", "--count", "%s..%s" % (new, old)))

    # Changed files, base tree to new tree.
    ns = git.out("diff", "--name-status", "--no-renames", old_tree, new_tree)
    changes = []
    for line in ns.splitlines():
        st, path = line.split("\t", 1)
        rule = classify(path, pm)
        changes.append({"status": st[0], "path": path, "category": rule["category"], "rule": rule})
    nums = {}
    for line in git.out("diff", "--numstat", "--no-renames", old_tree, new_tree).splitlines():
        parts = line.split("\t", 2)
        if len(parts) == 3:
            nums[parts[2]] = (int(parts[0]) if parts[0].isdigit() else 0, int(parts[1]) if parts[1].isdigit() else 0)
    cat_lines = {}
    for c in changes:
        c["numstat"] = nums.get(c["path"], (0, 0))
        t = cat_lines.setdefault(c["category"], [0, 0])
        t[0] += c["numstat"][0]
        t[1] += c["numstat"][1]
    report["changes"] = changes
    report["cat_lines"] = {k: "+%d/-%d" % tuple(v) for k, v in cat_lines.items()}
    report["upstream_has_fork_paths"] = [c["path"] for c in changes if is_fork_path(c["path"])] + \
        [p for p in git.out("ls-tree", "-r", "--name-only", new_tree, "--", *FORK_KEEP).splitlines() if p]
    report["upstream_has_fork_paths"] = sorted(set(report["upstream_has_fork_paths"]))
    delta = set(delta_files(git, old))
    report["delta_overlap"] = sorted(c["path"] for c in changes if c["path"] in delta)

    # Routes.
    r_old, r_new = routes_at(git, old_tree), routes_at(git, new_tree)
    report["routes_added"] = sorted(set(r_new) - set(r_old))
    report["routes_removed"] = sorted(set(r_old) - set(r_new))
    report["routes_count"] = (len(r_old), len(r_new))
    report["routes_src"] = {r: sorted(r_new.get(r) or r_old.get(r) or []) for r in
                            report["routes_added"] + report["routes_removed"]}
    natives = pm["rust_native_routes"]
    report["native_missing_upstream"] = sorted(
        n for n in natives["log"] if not any(_route_match(r, [n]) for r in r_new))
    lits = rust_route_literals(git, fork)
    report["rust_callers"] = {r: c for r in report["routes_removed"]
                              if route_owner(r, pm)[0] != "statics" and (c := rust_callers(r, lits))}
    report["liverelay"] = liverelay_breakdown(git, old_tree, new_tree, pm)

    # Packaging facts.
    def pkg(tree):
        t = git.show("%s:package.json" % tree)
        try:
            return json.loads(t) if t else {}
        except ValueError:
            return {}
    po, pn = pkg(old_tree), pkg(new_tree)
    report["engines"] = ((po.get("engines") or {}).get("node"), (pn.get("engines") or {}).get("node"))
    report["fabric_pins"] = [(k, (po.get("dependencies") or {}).get(k), (pn.get("dependencies") or {}).get(k))
                             for k in sorted(set(po.get("dependencies") or {}) | set(pn.get("dependencies") or {}))
                             if k.startswith("@fabric/")]

    # ---- Build the sync commit (plumbing, temporary index).
    env_id = ident_env(git)
    tmp = tempfile.mkdtemp(prefix="gc-upstream-sync-")
    scrub.add(tmp, "<sync-worktree>")
    idx = os.path.join(tmp, "index")
    gi = Git(root, index=idx)
    gi.run("read-tree", new_tree)
    stale = [p for p in gi.out("ls-files", "--", *FORK_KEEP).splitlines() if p]
    if stale:
        gi.run("update-index", "--force-remove", "--", *stale)
    gi.run("read-tree", "--prefix=rust/", git.out("rev-parse", "%s:rust" % fork))
    for keep in FORK_KEEP[1:]:
        blob = git.run("rev-parse", "--verify", "--quiet", "%s:%s" % (fork, keep), check=False)
        if blob.returncode == 0:
            gi.run("update-index", "--add", "--cacheinfo",
                   "100644,%s,%s" % (blob.stdout.decode().strip(), keep))
    tree1 = gi.out("write-tree")
    msg1 = ("Sync to upstream %s (%s): upstream tree, fork Rust tree\n\n"
            "Non-Rust files are exactly upstream %s; rust/ and the fork's own workflows\n"
            "come from fork %s. Built by rust/tools/upstream-sync/sync.py.\n\n%s\n"
            % (ref_label, new[:12], new, fork[:12], CO_AUTHOR))
    c1 = git.out("commit-tree", tree1, "-p", fork, "-p", new, input=msg1.encode(), env_extra=env_id)
    report["commits"] = [("upstream tree + fork Rust tree", c1)]

    wt = os.path.join(tmp, "wt")
    git.run("worktree", "add", "--detach", wt, c1)
    gw = Git(wt)
    try:
        # ---- Re-apply the sidecar patch series.
        results = []
        for name, p in stored_patches(root):
            if gw.ok("apply", "--index", "--check", p):
                gw.run("apply", "--index", p)
                results.append((name, "applied cleanly"))
                continue
            r = gw.run("apply", "--index", "--3way", p, check=False)
            unmerged = [f for f in gw.out("diff", "--name-only", "--diff-filter=U").splitlines() if f]
            if r.returncode == 0 and not unmerged:
                results.append((name, "applied with a 3-way merge (no conflict)"))
                continue
            detail = scrub(r.stderr.decode("utf-8", "replace").strip().splitlines()[-1] if r.stderr else "")
            conflicts = 0
            for f in unmerged:
                fp = os.path.join(wt, f)
                if os.path.exists(fp):
                    flines = open(fp, encoding="utf-8", errors="replace").read().splitlines()
                    starts = [i for i, l in enumerate(flines) if l.startswith("<<<<<<< ")]
                    conflicts += len(starts)
                    for st in starts[:3]:
                        end = next((j for j in range(st, len(flines)) if flines[j].startswith(">>>>>>> ")), st)
                        chunk = flines[max(0, st - 3): min(end + 1, st + 60)]
                        report.setdefault("conflict_regions", []).append(
                            (f, st + 1, scrub("\n".join(x[:160] for x in chunk))))
                gw.run("checkout", "HEAD", "--", f, check=False)
                gw.run("reset", "-q", "--", f, check=False)
            results.append((name, "CONFLICT (%d conflict regions in %s; not applied) %s"
                            % (conflicts, ", ".join(unmerged) or "-", detail)))
        report["patches"] = results
        clean = all(not r.startswith("CONFLICT") for _, r in results)
        report["patch_clean"] = clean

        info = {"ref": ref_label, "commit": new, "tree": new_tree, "date": new_date,
                "synced-at": _dt.datetime.now(_dt.timezone.utc).replace(microsecond=0).isoformat(),
                "fork-commit": fork}
        with open(os.path.join(wt, UPSTREAM_MD_REL), "w", encoding="utf-8") as f:
            f.write(upstream_md_text(info, results))
        gw.run("add", UPSTREAM_MD_REL)
        title = "Re-apply the sidecar patch series" if clean else "Re-apply the sidecar patch series (PARTIAL: conflicts)"
        gw.run("commit", "-q", "--no-verify", "-m", "%s for upstream %s\n\n%s\n" % (title, new[:12], CO_AUTHOR),
               env_extra=env_id)
        report["commits"].append((title.lower(), gw.out("rev-parse", "HEAD")))

        # ---- Golden files: new JS vs committed (old JS, pinned to Rust) vs Rust.
        g = {"ran": False}
        if shutil.which("node") and not args.skip_golden:
            code, out = run_cmd(["node", "rust/golden/gen.js"], wt, {"TZ": "UTC"}, timeout=600)
            g.update(ran=True, code=code, output=scrub(out.strip())[-3000:])
            exp = os.path.join(wt, "rust/golden/expected")
            old_dir = os.path.join(tmp, "golden-old")
            os.makedirs(old_dir)
            for f in git.out("ls-tree", "--name-only", "%s:rust/golden/expected" % fork).splitlines():
                with open(os.path.join(old_dir, f), "w", encoding="utf-8") as fh:
                    fh.write(git.show("%s:rust/golden/expected/%s" % (fork, f)) or "")
            if code == 0:
                g["vs_old"] = compare_parse(exp, old_dir, "old_js")
                hist = []
                for f in sorted(os.listdir(exp)):
                    if f.endswith(".history.json"):
                        a = json.load(open(os.path.join(old_dir, f), encoding="utf-8")) if os.path.exists(os.path.join(old_dir, f)) else {}
                        b = json.load(open(os.path.join(exp, f), encoding="utf-8"))
                        hist.append((f, json_paths_diff(a, b)))
                g["history"] = hist
                if gw.out("status", "--porcelain", "--", "rust/golden/expected"):
                    gw.run("add", "rust/golden/expected")
                    gw.run("commit", "-q", "--no-verify", "-m",
                           "Regenerate the golden files from upstream %s JS\n\n"
                           "rust/golden/gen.js run against the synced JS; the Rust tests now\n"
                           "check the port against the new parser.\n\n%s\n" % (new[:12], CO_AUTHOR),
                           env_extra=env_id)
                    report["commits"].append(("regenerate golden files", gw.out("rev-parse", "HEAD")))
            if not args.skip_cargo:
                rust_out = os.path.join(tmp, "golden-rust")
                cmd = args.cargo.split() + ["run", "-q", "-p", "gc-parse", "--example", "golden_dump"]
                if args.offline:
                    cmd.insert(len(args.cargo.split()) + 1, "--offline")
                cmd += ["--", os.path.join(wt, "rust/golden/fixtures"), rust_out]
                env = {"CARGO_TARGET_DIR": args.cargo_target_dir} if args.cargo_target_dir else {}
                rc, rout = run_cmd(cmd, os.path.join(wt, "rust"), env, timeout=3600)
                g["rust_dump_code"] = rc
                if rc == 0 and code == 0:
                    g["vs_rust"] = compare_parse(exp, rust_out, "rust")
                elif rc != 0:
                    g["rust_dump_output"] = scrub(rout.strip())[-2000:]
        report["golden"] = g

        # ---- Sidecar Node test.
        nt = {"ran": False}
        if not args.skip_node and shutil.which("node"):
            nt["node"] = run_cmd(["node", "--version"], wt)[1].strip()
            env = {"NODE_ENV": "test"}
            if args.npm_ci:
                rc, out = run_cmd(["npm", "ci", "--ignore-scripts", "--no-audit", "--no-fund"], wt, timeout=1800)
                nt["npm_ci"] = (rc, scrub(out.strip())[-4000:])
                if rc != 0:
                    # A lock file out of step with package.json fails `npm ci`; the
                    # installer build would fail the same way. Install anyway so the
                    # test still says something, and report both.
                    rc2, out2 = run_cmd(["npm", "install", "--ignore-scripts", "--no-audit", "--no-fund", "--no-save"],
                                        wt, timeout=1800)
                    nt["npm_install"] = (rc2, scrub(out2.strip())[-800:])
            elif not os.path.isdir(os.path.join(wt, "node_modules")) and args.node_modules:
                env["NODE_PATH"] = args.node_modules
                nt["node_path"] = True
            if os.path.exists(os.path.join(wt, SIDECAR_TEST)):
                rc, out = run_cmd(["node", "--test", "--test-reporter=tap", SIDECAR_TEST], wt, env, timeout=900)
                nt.update(ran=True, code=rc, tap=parse_tap(out), tail=scrub(out.strip())[-1500:] if rc else "")
            else:
                nt["missing"] = True
        report["node"] = nt

        # ---- Rust tests.
        ct = {"ran": False}
        if not args.skip_cargo:
            cmd = args.cargo.split() + ["test", "--workspace", "--no-fail-fast"]
            if args.offline:
                cmd.append("--offline")
            env = {"RUST_BACKTRACE": "0"}
            if args.cargo_target_dir:
                env["CARGO_TARGET_DIR"] = args.cargo_target_dir
            rc, out = run_cmd(cmd, os.path.join(wt, "rust"), env, timeout=7200)
            ct = dict(ran=True, code=rc, **parse_cargo(out))
            ct["panics"] = {k: scrub(v) for k, v in ct["panics"].items()}
            if ct["build_error"]:
                ct["tail"] = scrub(out.strip())[-2500:]
        report["cargo"] = ct

        head = gw.out("rev-parse", "HEAD")
        if args.dry_run:
            report["branch"] = None
        else:
            branch = args.branch or "upstream-sync/%s-%s" % (re.sub(r"[^A-Za-z0-9._-]+", "-", ref_label).strip("-"), new[:8])
            if git.ok("rev-parse", "--verify", "--quiet", "refs/heads/" + branch) and not args.force:
                raise SystemExit("branch %s exists (use --force or --branch)" % branch)
            git.run("branch", "-f", branch, head)
            report["branch"] = branch
        report["head"] = head
    finally:
        if args.keep_worktree:
            print("worktree kept at", wt)
        else:
            git.run("worktree", "remove", "--force", wt, check=False)
            shutil.rmtree(tmp, ignore_errors=True)
            git.run("worktree", "prune", check=False)

    notes = open(args.notes, encoding="utf-8").read().strip() if args.notes else None
    text = scrub(render(report, pm, notes))
    if args.report:
        os.makedirs(os.path.dirname(os.path.abspath(args.report)), exist_ok=True)
        with open(args.report, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        print("report:", os.path.relpath(args.report))
    else:
        sys.stdout.write(text)
    if report.get("branch"):
        print("branch:", report["branch"], report["head"][:12])
    if args.strict and not (report["patch_clean"] and report["cargo"].get("code", 0) == 0
                            and report["node"].get("code", 0) == 0):
        return 1
    return 0


# ------------------------------------------------------------ report

def render(r, pm, notes):
    L = []
    w = L.append
    rel_text = {
        "same": "the same commit as our base",
        "descendant": "newer than our base: it builds on it (%s commits ahead)" % r.get("ahead"),
        "ancestor": "OLDER than our base: our base already contains it (%s commits behind)" % r.get("behind"),
        "diverged": "diverged from our base (%s commits ahead, %s behind)" % (r.get("ahead"), r.get("behind")),
        "unrelated": "UNRELATED to our base: no shared git history",
    }[r["relation"]]
    older = r["new_date"] < r["old_date"] and r["relation"] in ("ancestor", "unrelated", "diverged")
    ch = r["changes"]
    by_cat = {}
    for c in ch:
        by_cat.setdefault(c["category"], []).append(c)
    counts = {s: sum(1 for c in ch if c["status"] == s) for s in "AMD"}

    w("# Upstream sync report: %s" % r["ref"])
    w("")
    w("Generated by `rust/tools/upstream-sync/sync.py`. Verified = the tool ran it; "
      "inferred = read from code or a heuristic, marked as such.")
    w("")
    w("| | |")
    w("|---|---|")
    w("| Upstream ref | `%s` at `%s` (%s) |" % (r["ref"], r["new"][:12], r["new_date"][:10]))
    w("| Our base (rust/UPSTREAM.md) | `%s` at `%s` (%s) |" % (r["old_ref"], r["old"][:12], r["old_date"][:10]))
    w("| Fork commit | `%s`%s |" % (r["fork"][:12], " (working tree had uncommitted changes; only committed files were used)" if r["dirty"] else ""))
    w("| History | %s |" % rel_text)
    w("| Files changed (non-Rust) | %d (added %d, modified %d, deleted %d) |" % (len(ch), counts["A"], counts["M"], counts["D"]))
    w("| Sidecar patch series | %s |" % ("applied cleanly" if r.get("patch_clean") else "**did not apply cleanly**"))
    g, nt, ct = r.get("golden", {}), r.get("node", {}), r.get("cargo", {})
    if g.get("vs_rust") is not None:
        nd = sum(len(x["diffs"]) for x in g["vs_rust"])
        w("| Parser vs Rust port (golden) | %s |" % ("identical on every fixture line" if nd == 0 else "**%d lines differ**" % nd))
    elif g.get("ran"):
        w("| Parser vs Rust port (golden) | gen.js exit %s; no line comparison |" % g.get("code"))
    if nt.get("ran"):
        t = nt["tap"]
        w("| Sidecar Node test | %s (%s) |" % (md_escape(tap_line(t)), nt.get("node", "")))
    if ct.get("ran"):
        w("| Rust tests | %s |" % ("build failed" if ct["build_error"] else "%d passed, %d failed" % (ct["passed"], ct["failed"])))
    if r.get("branch"):
        w("| Local branch | `%s` (not pushed, not merged) |" % r["branch"])
    else:
        w("| Local branch | none (dry run; commits were built in a temporary worktree and discarded) |")
    w("")

    # Plain summary.
    w("## Summary")
    w("")
    if older:
        w("**This ref is older than our base.** It was last changed %s; our base is from %s. "
          "Syncing to it today would replace the newer upstream code our base already has with older "
          "code: %d files would be deleted and %d changed back. Do not sync to it until it moves past "
          "our base." % (r["new_date"][:10], r["old_date"][:10], counts["D"], counts["M"]))
        w("")
    if r["relation"] == "unrelated":
        w("The ref shares no git history with our base, so `git merge` cannot be used. The tool "
          "works on trees instead: it takes the ref's tree as is and re-applies our patch series.")
        w("")
    need = [c for c in ch if c["category"] in ("parser", "history", "tail", "local-route", "shell")]
    ui = by_cat.get("ui", [])
    carried = by_cat.get("sidecar", []) + by_cat.get("web-asset", []) + by_cat.get("packaging", [])
    w("- Carried automatically by the sidecar or served as is: %d files." % len(carried))
    w("- Rust port or review needed (parser, history, tail, local routes, shell): %d files." % len(need))
    lr = r.get("liverelay")
    if lr:
        w("- `services/LiveRelay.js`: %d methods or route blocks changed, %d of them mirrored in Rust (inferred)."
          % (len(lr["rows"]), sum(1 for x in lr["rows"] if x[4])))
    w("- UI components changed: %d (see the component table)." % len(ui))
    if r.get("rust_callers"):
        w("- Rust screens call %d routes the ref removed (inferred, see the routes section)." % len(r["rust_callers"]))
    w("- Routes: %d added, %d removed (heuristic extraction, below)." % (len(r["routes_added"]), len(r["routes_removed"])))
    if r["engines"][0] != r["engines"][1]:
        w("- Node engine changes %s -> %s: the installer's pinned Node (`rust/tools/installer/bundle.py` "
          "NODE_VERSION and its sha256) and `rust.yml` node-version must follow." % r["engines"])
    w("")
    if notes:
        w("## Notes")
        w("")
        w(notes)
        w("")

    # Patch series.
    w("## Sidecar patch series (verified)")
    w("")
    w("Our JS delta (sidecar mode) is kept as one patch per file in `rust/tools/upstream-sync/patches/`. "
      "Each is applied with `git apply --index`, then `--3way` if that fails.")
    w("")
    w("| Patch | Result |")
    w("|---|---|")
    for name, res in r.get("patches", []):
        w("| `%s` | %s |" % (name, md_escape(res)))
    for f, line, chunk in r.get("conflict_regions", []):
        w("")
        w("Conflict in `%s` near line %d of the upstream file (ours = upstream, theirs = our patch):" % (f, line))
        w("")
        w("```")
        w(chunk)
        w("```")
    if r["delta_overlap"]:
        w("")
        w("Upstream also changed these files our patches touch: %s." % ", ".join("`%s`" % p for p in r["delta_overlap"]))
    if r["upstream_has_fork_paths"]:
        w("")
        w("**Upstream now has files under fork-only paths** (replaced by ours in the sync; check them): %s"
          % ", ".join("`%s`" % p for p in r["upstream_has_fork_paths"][:MAX_LIST]))
    w("")

    # Changed files by category.
    w("## Changed files by effect")
    w("")
    w("Sorted with `rust/tools/upstream-sync/port-map.json` (first matching glob).")
    w("")
    w("| Effect | Files | Lines +/- |")
    w("|---|---|---|")
    for cat, label in pm["categories"].items():
        items = by_cat.get(cat, [])
        if items:
            w("| %s | %d | %s |" % (label, len(items), r.get("cat_lines", {}).get(cat, "")))
    w("")
    for cat in ("parser", "history", "tail", "local-route", "shell", "packaging"):
        items = by_cat.get(cat, [])
        if not items:
            continue
        w("### %s" % pm["categories"][cat])
        w("")
        for c in items:
            rule = c["rule"]
            extra = "; ".join(x for x in (rule.get("rust") and "Rust: " + rule["rust"], rule.get("spec") and "spec: " + rule["spec"]) if x)
            w("- `%s` (%s)%s" % (c["path"], {"A": "added", "M": "modified", "D": "deleted"}[c["status"]], " — " + extra if extra else ""))
        w("")
    sc = by_cat.get("sidecar", [])
    if sc:
        w("### Carried by the sidecar (%d files)" % len(sc))
        w("")
        w(", ".join("`%s`%s" % (c["path"], "" if c["status"] == "M" else " (%s)" % {"A": "new", "D": "deleted"}[c["status"]])
                    for c in sc[:120]) + (" … and %d more" % (len(sc) - 120) if len(sc) > 120 else ""))
        w("")

    # Packaging details.
    if r["engines"][0] != r["engines"][1] or any(a != b for _, a, b in r["fabric_pins"]):
        w("### Node and Fabric pins")
        w("")
        w("| Package | Our base | Upstream ref |")
        w("|---|---|---|")
        w("| node (engines) | %s | %s |" % r["engines"])
        for k, a, b in r["fabric_pins"]:
            w("| %s | %s | %s |" % (k, a or "-", b or "-"))
        w("")

    # LiveRelay.
    lr = r.get("liverelay")
    if lr:
        w("## services/LiveRelay.js by method (inferred: hunks mapped to methods and routes)")
        w("")
        needs = [x for x in lr["rows"] if x[4]]
        w("%d methods or route blocks changed; %d of them are re-implemented in Rust and need a port review."
          % (len(lr["rows"]), len(needs)))
        w("")
        w("| Method or route block | Hunks | Lines | Owner | Rust review |")
        w("|---|---|---|---|---|")
        for name, hunks, lines, label, need in sorted(lr["rows"], key=lambda x: (not x[4], -x[2])):
            w("| `%s` | %d | %d | %s | %s |" % (md_escape(name), hunks, lines, label, "**yes**" if need else "no"))
        if lr["added"]:
            w("")
            w("New methods: %s." % ", ".join("`%s`" % m for m in lr["added"][:MAX_LIST]))
        if lr["removed"]:
            w("")
            w("Removed methods: %s." % ", ".join("`%s`" % m for m in lr["removed"][:MAX_LIST]))
        w("")

    # Golden.
    w("## Log parser: golden check (verified)")
    w("")
    if not g.get("ran"):
        w("Not run (no Node or `--skip-golden`).")
    else:
        w("`rust/golden/gen.js` run against the synced JS: exit %s." % g.get("code"))
        if g.get("code") != 0:
            w("")
            w("```")
            w(g.get("output", ""))
            w("```")
        for label, key, other in (("New JS parser vs the Rust port (`gc-parse --example golden_dump`)", "vs_rust", "rust"),
                                  ("New JS parser vs the JS our golden files came from", "vs_old", "old_js")):
            res = g.get(key)
            if res is None:
                continue
            w("")
            w("### %s" % label)
            w("")
            w("| Fixture | Lines | Differ |")
            w("|---|---|---|")
            for x in res:
                w("| %s | %d | %d |" % (x["file"], x["lines"], len(x["diffs"])))
            shown = 0
            for x in res:
                for d in x["diffs"]:
                    if shown >= MAX_LIST:
                        break
                    if shown == 0:
                        w("")
                        w("| Fixture:line | Kind | Fields | New JS | %s |" % ("Rust" if other == "rust" else "Old JS"))
                        w("|---|---|---|---|---|")
                    w("| %s:%s | %s | %s | `%s` | `%s` |" % (x["file"].split(".")[0], d["line"], d["kind"],
                                                         ", ".join(d["fields"]), md_escape(_short(d["js"])),
                                                         md_escape(_short(d[other]))))
                    shown += 1
            total = sum(len(x["diffs"]) for x in res)
            if total > shown:
                w("")
                w("… %d more differing lines not listed." % (total - shown))
        if g.get("rust_dump_code") not in (None, 0):
            w("")
            w("The Rust dump failed (exit %s):" % g["rust_dump_code"])
            w("```")
            w(g.get("rust_dump_output", ""))
            w("```")
        hist = g.get("history") or []
        changed = [(f, d) for f, d in hist if d]
        w("")
        w("### History files (new JS vs the files gc-store is tested against)")
        w("")
        if not hist:
            w("Not compared.")
        elif not changed:
            w("Identical for every fixture.")
        else:
            for f, d in changed:
                w("- `%s`: %d differences, first: %s" % (f, len(d), "; ".join("`%s` %s" % (p, md_escape(v)) for p, v in d[:6])))
    w("")

    # Components.
    w("## UI components (port map)")
    w("")
    comps = pm["components"]
    if not ui:
        w("No component changed.")
    else:
        w("Size is an estimate from the diff (S under 60 changed lines, M under 400, L above), not a measured effort.")
        w("")
        w("| Component | Change | Lines +/- | Rust crate / module | Status | Estimate |")
        w("|---|---|---|---|---|---|")
        for c in ui:
            name = c["path"].split("/")[-1]
            m = comps.get(name)
            a, d = c.get("numstat", (0, 0))
            st = {"A": "new", "M": "modified", "D": "deleted"}[c["status"]]
            if m:
                where = "%s %s" % (m.get("crate") or "-", m.get("module") or "")
                status = m["status"]
            else:
                where, status = "not in the port map", "new: needs a port decision" if c["status"] == "A" else "unmapped"
            if c["status"] == "D":
                size = "n/a: removed upstream" + ("; the Rust screen loses its JS counterpart" if status in ("ported", "partial") else "")
            elif status in ("skip", "web-only"):
                size = "-"
            else:
                size = est(a + d)
            w("| `%s` | %s | +%d/-%d | %s | %s | %s |" % (name, st, a, d, where.strip(), status, size))
    w("")

    # Routes.
    w("## HTTP routes (inferred: extracted from the JS by pattern, not by running it)")
    w("")
    w("%d route patterns in our base, %d in the ref. `P` = `/services/star-citizen`, `[P]` = with or "
      "without it. Routes the JS builds another way (device links, peering) are not seen." % r["routes_count"])
    w("")
    for label, key in (("Added upstream", "routes_added"), ("Removed upstream", "routes_removed")):
        rs = r[key]
        w("### %s (%d)" % (label, len(rs)))
        w("")
        if not rs:
            w("None.")
            w("")
            continue
        w("| Route | Where in the JS | In the Rust build |")
        w("|---|---|---|")
        for x in rs[:120]:
            key2, owner = route_owner(x, pm)
            if label.startswith("Added") and key2 == "proxied":
                owner += " (carried)"
            elif label.startswith("Added") and key2 in ("log", "statics", "fork_features", "sidecar_only"):
                owner = "**%s: clashes with or needs a Rust route**" % owner
            elif label.startswith("Removed") and key2 in ("log", "statics", "fork_features"):
                owner = "**%s: Rust still serves it**" % owner
            w("| `%s` | %s | %s |" % (md_escape(x), ", ".join(r["routes_src"].get(x, [])[:3]), owner))
        if len(rs) > 120:
            w("")
            w("… %d more." % (len(rs) - 120))
        w("")
    rc = r.get("rust_callers") or {}
    w("### Rust screens that call a removed route (inferred: string literals in the Rust code)")
    w("")
    if not rc:
        w("None found.")
    else:
        w("These calls would get a 404 from the new sidecar until the screen is ported to the new route.")
        w("")
        w("| Removed route | Rust call sites |")
        w("|---|---|")
        for route, sites in sorted(rc.items()):
            w("| `%s` | %s |" % (md_escape(route), ", ".join("`%s`" % x for x in sites[:6]) + (" …" if len(sites) > 6 else "")))
    w("")
    if r["native_missing_upstream"]:
        w("Rust-native log routes the ref no longer has (the Rust build keeps serving them): %s."
          % ", ".join("`%s`" % x for x in r["native_missing_upstream"]))
        w("")

    # Tests.
    w("## Tests on the synced tree (verified)")
    w("")
    if not r.get("patch_clean"):
        w("The conflicting patches were left out of this tree, so sidecar-mode failures below are expected "
          "until the conflict is resolved by hand.")
        w("")
    if nt.get("ran"):
        t = nt["tap"]
        how = ("with `npm install --no-save` after `npm ci` failed" if nt.get("npm_install") else "with `npm ci`") if nt.get("npm_ci") else ("with NODE_PATH pointing at an existing node_modules (may not match the ref's package.json)" if nt.get("node_path") else "with the tree's own node_modules")
        w("- Sidecar Node test `%s` on Node %s, %s: %s tests, %s." % (SIDECAR_TEST, nt.get("node"), how, t["tests"], md_escape(tap_line(t))))
        for f in t["failed"][:MAX_LIST]:
            w("  - not ok: %s" % md_escape(f))
        if nt.get("npm_ci") and nt["npm_ci"][0] != 0:
            err = re.findall(r"npm error (.*(?:in sync|Missing:|ERESOLVE|EBADENGINE).*)", nt["npm_ci"][1])
            w("  - `npm ci` failed (exit %s)%s. The installer build runs `npm ci` too, so it would fail the same way."
              % (nt["npm_ci"][0], ": " + md_escape(err[0]) if err else ""))
        if nt.get("npm_install") and nt["npm_install"][0] != 0:
            w("  - `npm install` failed too (exit %s)." % nt["npm_install"][0])
    elif nt.get("missing"):
        w("- Sidecar Node test not run: `%s` is missing (its patch did not apply)." % SIDECAR_TEST)
    else:
        w("- Sidecar Node test not run.")
    if ct.get("ran"):
        if ct["build_error"]:
            w("- Rust: the workspace did not build.")
            w("")
            w("```")
            w(ct.get("tail", ""))
            w("```")
        else:
            w("- Rust `cargo test --workspace`: %d passed, %d failed, %d ignored." % (ct["passed"], ct["failed"], ct["ignored"]))
            for n in ct["names"][:MAX_LIST]:
                w("  - failed: `%s`" % n)
                p = ct["panics"].get(n)
                if p:
                    w("")
                    w("    ```")
                    for line in p.splitlines():
                        w("    " + line[:200])
                    w("    ```")
    else:
        w("- Rust tests not run.")
    w("")
    w("## Commits built")
    w("")
    for label, c in r.get("commits", []):
        w("- `%s` %s" % (c[:12], label))
    w("")
    return "\n".join(L) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("export-patches", help="regenerate the patch series from the current branch")
    e.add_argument("--init-base", help="first run only: the upstream commit this branch is based on")
    e.add_argument("--ref", help="with --init-base: the upstream ref name to record")
    sub.add_parser("check-patches", help="exit 1 if the patch series is stale")
    s = sub.add_parser("sync", help="build a sync branch for an upstream ref and report")
    s.add_argument("ref", help="upstream ref or commit, e.g. upstream/master")
    s.add_argument("--label", help="name to show for the ref (default: the ref)")
    s.add_argument("--report", help="write the Markdown report here (default: stdout)")
    s.add_argument("--notes", help="Markdown file with hand-written notes to include")
    s.add_argument("--dry-run", action="store_true", help="build and test, then keep no branch")
    s.add_argument("--branch", help="branch name (default upstream-sync/<ref>-<commit>)")
    s.add_argument("--force", action="store_true", help="overwrite an existing branch of that name")
    s.add_argument("--keep-worktree", action="store_true")
    s.add_argument("--node-modules", help="node_modules to use via NODE_PATH when the tree has none")
    s.add_argument("--npm-ci", action="store_true", help="run npm ci in the synced tree (network)")
    s.add_argument("--skip-node", action="store_true")
    s.add_argument("--skip-golden", action="store_true")
    s.add_argument("--skip-cargo", action="store_true")
    s.add_argument("--cargo", default="cargo", help="cargo command, e.g. 'cargo +1.100.1'")
    s.add_argument("--offline", action="store_true", help="pass --offline to cargo")
    s.add_argument("--cargo-target-dir", help="CARGO_TARGET_DIR to share builds between runs")
    s.add_argument("--strict", action="store_true", help="exit 1 when the patch or any test fails")
    args = ap.parse_args(argv)
    if args.cmd == "export-patches":
        return cmd_export_patches(args) or 0
    if args.cmd == "check-patches":
        return cmd_check_patches(args)
    if args.cargo_target_dir:
        # A subfolder of its own: test binaries embed their source folder
        # (env!("CARGO_MANIFEST_DIR")), and cargo would hand a binary built in
        # the temporary worktree back to the repo's own build as fresh.
        args.cargo_target_dir = os.path.join(os.path.abspath(args.cargo_target_dir), "upstream-sync")
    if args.node_modules:
        args.node_modules = os.path.abspath(args.node_modules)
    return cmd_sync(args)


if __name__ == "__main__":
    sys.exit(main())
