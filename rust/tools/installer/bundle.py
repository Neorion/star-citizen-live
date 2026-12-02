#!/usr/bin/env python3
"""Assemble the GoonCitizen-rs install tree and the WiX source for its files.

Used by the `windows-msi` job in `.github/workflows/rust.yml`. Standard
library only (Python 3.9+). Subcommands:

  version    Print the MSI ProductVersion (gc-app's Cargo version, numeric).
  assemble   Build the staging folder:
               <stage>/gc-app.exe
               <stage>/node/node.exe, LICENSE       (official Node.js, pinned)
               <stage>/app/...                       (the app's own JS files,
                                                      from git, + npm ci
                                                      --omit=dev node_modules)
  wxs        Write a WiX v4/v5 fragment (ComponentGroup "BundleFiles") for
             every file under <stage> except gc-app.exe.

gc-bridge finds `node/` and `app/` next to the exe without env vars
(`gc_bridge::bundled_node`, `gc_bridge::locate_app_dir`).

Rules kept here: the Node zip must match both the hash pinned below and the
SHASUMS256.txt that nodejs.org publishes for that release; node_modules come
only from `npm ci --omit=dev` against the committed package-lock.json, and
nothing inside them is deleted or changed (Fabric is used, never forked).
"""

import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.request
import uuid
import xml.etree.ElementTree as ET
import zipfile

# Official Node.js runtime: the exact version in package.json "engines".
NODE_VERSION = "24.15.0"
NODE_ZIP = "node-v{v}-win-x64.zip"
# sha256 of node-v24.15.0-win-x64.zip, read from
# https://nodejs.org/dist/v24.15.0/SHASUMS256.txt on 2026-12-02.
NODE_ZIP_SHA256 = "cc5149eabd53779ce1e7bdc5401643622d0c7e6800ade18928a767e940bb0e62"
NODE_DIST = "https://nodejs.org/dist/v{v}/"

# The app's own files the sidecar and the local web server need, taken from
# `git ls-files` (so nothing untracked or ignored, such as .env, gets in).
# Checked by tracing the sidecar's requires and file reads over its routes,
# and by a static scan of relative requires (rust/DECISIONS.md, Wave 3).
APP_PATHS = [
    "package.json",
    "package-lock.json",
    "LICENSE",
    "constants.js",
    "settings/local.js",
    "settings/example.js",
    "scripts/",
    "services/",
    "functions/",
    "types/",
    "components/",
    "contracts/",
    "data/",
    "assets/",
]

FABRIC_PACKAGES = ["core", "http", "hub", "discord"]

# Longest path allowed under <stage>, so that
# C:\Users\<20 chars>\AppData\Local\Programs\GoonCitizen-rs\ (about 70
# characters) plus it stays under Windows' 260-character MAX_PATH.
MAX_REL_PATH = 185

# Registry key (HKCU) holding one key-path value per installed component;
# removed on uninstall. Per-user MSI components must use an HKCU key path
# (ICE38) and remove their folders (ICE64).
REG_KEY = r"Software\GoonCitizen-rs\Installer"

# Fixed namespace for the per-folder component GUIDs, so a folder keeps its
# component GUID from one build to the next.
COMPONENT_NS = uuid.UUID("5d0f4f7e-2a52-4f8e-9a3c-6f1d2b7c9e41")

WIX_NS = "http://wixtoolset.org/schemas/v4/wxs"


def fail(msg, code=1):
    print(f"bundle.py: error: {msg}", file=sys.stderr)
    if os.environ.get("GITHUB_ACTIONS"):
        print(f"::error::{msg}")
    sys.exit(code)


# --- version ---------------------------------------------------------------


def msi_version(manifest):
    out = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1",
         "--manifest-path", manifest],
        text=True,
    )
    pkgs = [p for p in json.loads(out)["packages"] if p["name"] == "gc-app"]
    if len(pkgs) != 1:
        fail("gc-app not found in cargo metadata")
    return to_msi_version(pkgs[0]["version"])


def to_msi_version(cargo_version):
    """MSI ProductVersion: major.minor.build, each numeric (255.255.65535)."""
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", cargo_version)
    if not m:
        fail(f"version {cargo_version!r} is not plain major.minor.patch; "
             "an MSI version must be numeric (drop the pre-release part)")
    major, minor, patch = (int(x) for x in m.groups())
    if major > 255 or minor > 255 or patch > 65535:
        fail(f"version {cargo_version!r} is out of the MSI range 255.255.65535")
    return f"{major}.{minor}.{patch}"


# --- node ------------------------------------------------------------------


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def fetch(url, attempts=4):
    """GET with retries: the download host sometimes stalls mid-file."""
    for attempt in range(1, attempts + 1):
        try:
            with urllib.request.urlopen(url, timeout=120) as r:
                return r.read()
        except (OSError, TimeoutError) as e:  # URLError is an OSError
            if attempt == attempts:
                raise
            wait = 5 * attempt
            print(f"download failed ({e}); retry {attempt}/{attempts - 1} in {wait} s",
                  file=sys.stderr)
            time.sleep(wait)


def published_sha(shasums_text, name):
    for line in shasums_text.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[1] == name:
            return parts[0].lower()
    return None


def verified_node_zip(version, pinned_sha, zip_path=None, shasums_path=None):
    """The Node zip's bytes, checked against the pin and SHASUMS256.txt."""
    name = NODE_ZIP.format(v=version)
    base = NODE_DIST.format(v=version)
    shasums = (open(shasums_path, encoding="utf-8").read() if shasums_path
               else fetch(base + "SHASUMS256.txt").decode("utf-8"))
    published = published_sha(shasums, name)
    if published is None:
        fail(f"{name} is not listed in SHASUMS256.txt for v{version}")
    if published != pinned_sha:
        fail(f"SHASUMS256.txt lists {published} for {name}, "
             f"but bundle.py pins {pinned_sha}")
    data = open(zip_path, "rb").read() if zip_path else fetch(base + name)
    got = sha256_bytes(data)
    if got != pinned_sha:
        fail(f"{name} has sha256 {got}, expected {pinned_sha}")
    print(f"node: {name} sha256 {got} (pinned, matches SHASUMS256.txt)")
    return data


def extract_node(zip_bytes, version, dest):
    """node.exe and LICENSE only; npm is not needed at run time."""
    top = f"node-v{version}-win-x64/"
    wanted = {top + "node.exe": "node.exe", top + "LICENSE": "LICENSE"}
    os.makedirs(dest, exist_ok=True)
    with zipfile.ZipFile(io.BytesIO(zip_bytes)) as z:
        names = set(z.namelist())
        for src, out in wanted.items():
            if src not in names:
                fail(f"{src} missing from the Node zip")
            with z.open(src) as f, open(os.path.join(dest, out), "wb") as o:
                shutil.copyfileobj(f, o)


# --- app files -------------------------------------------------------------


def app_files(repo):
    out = subprocess.check_output(["git", "-C", repo, "ls-files", "-z"])
    files = [f for f in out.decode("utf-8").split("\0") if f]
    picked = [f for f in files
              if any(f == p or (p.endswith("/") and f.startswith(p))
                     for p in APP_PATHS)]
    for p in APP_PATHS:
        if not any(f == p or (p.endswith("/") and f.startswith(p))
                   for f in picked):
            fail(f"{p} is not tracked in {repo}")
    return picked


def copy_app(repo, files, dest):
    for rel in files:
        src = os.path.join(repo, rel)
        if os.path.islink(src) or not os.path.isfile(src):
            fail(f"{rel} is not a regular file")
        out = os.path.join(dest, *rel.split("/"))
        os.makedirs(os.path.dirname(out), exist_ok=True)
        shutil.copy2(src, out)


def npm_ci(app_dir, npm):
    # --allow-git=all: the @fabric packages are git dependencies (pinned to
    # commits in package-lock.json); say so explicitly in case a later npm
    # stops fetching git dependencies by default.
    cmd = [npm, "ci", "--omit=dev", "--allow-git=all", "--no-audit", "--no-fund"]
    print("+ " + " ".join(cmd) + f"   (in {app_dir})", flush=True)
    r = subprocess.run(cmd, cwd=app_dir)
    if r.returncode != 0:
        fail("npm ci --omit=dev failed. If the log above shows a git or "
             "codeload error for an @fabric package, the commits pinned in "
             "package-lock.json could not be fetched (rust/DECISIONS.md open "
             "item 7): the installer cannot be built without them.", 2)


def check_fabric_pins(app_dir):
    """Each @fabric package is installed, at the commit package-lock.json pins."""
    lock = json.load(open(os.path.join(app_dir, "package-lock.json"),
                          encoding="utf-8"))
    hidden_path = os.path.join(app_dir, "node_modules", ".package-lock.json")
    hidden = json.load(open(hidden_path, encoding="utf-8")) \
        if os.path.isfile(hidden_path) else {"packages": {}}
    for pkg in FABRIC_PACKAGES:
        key = f"node_modules/@fabric/{pkg}"
        pinned = lock.get("packages", {}).get(key, {}).get("resolved")
        if not pinned:
            fail(f"package-lock.json has no pin for @fabric/{pkg}")
        manifest = os.path.join(app_dir, *key.split("/"), "package.json")
        if not os.path.isfile(manifest):
            fail(f"@fabric/{pkg} is missing after npm ci (pin {pinned}); "
                 "see rust/DECISIONS.md open item 7")
        installed = hidden.get("packages", {}).get(key, {}).get("resolved")
        if installed and installed != pinned:
            fail(f"@fabric/{pkg} installed from {installed}, pinned {pinned}")
        print(f"@fabric/{pkg}: {pinned}")


# Production dependencies the desktop never loads. npm installs them because
# package.json (upstream's) lists them under dependencies; the Electron build
# leaves them out the same way. Android only: about 100 MB of the MSI.
DESKTOP_PRUNE = ("@choreruiz/capacitor-node-js",)


def prune_android(app_dir):
    for pkg in DESKTOP_PRUNE:
        path = os.path.join(app_dir, "node_modules", *pkg.split("/"))
        if os.path.islink(path):
            fail(f"node_modules/{pkg} is a link")
        if os.path.isdir(path):
            shutil.rmtree(path)
            print(f"pruned node_modules/{pkg} (Android only)")
        scope = os.path.dirname(path)
        if os.path.isdir(scope) and not os.listdir(scope):
            os.rmdir(scope)


# --- checks ----------------------------------------------------------------


def walk(stage):
    """(relative dir, [files]) for every folder, files sorted; links refused."""
    out = []
    for root, dirs, files in os.walk(stage):
        dirs.sort()
        rel = os.path.relpath(root, stage)
        rel = "" if rel == "." else rel.replace(os.sep, "/")
        for d in dirs:
            if os.path.islink(os.path.join(root, d)):
                fail(f"{rel}/{d} is a link; an MSI cannot install links")
        regular = []
        for f in sorted(files):
            p = os.path.join(root, f)
            if os.path.islink(p):
                fail(f"{rel}/{f} is a link; an MSI cannot install links")
            regular.append(f)
        out.append((rel, regular))
    return out


def check_stage(stage):
    tree = walk(stage)
    nfiles, nbytes, longest = 0, 0, ""
    for rel, files in tree:
        for f in files:
            path = f"{rel}/{f}" if rel else f
            nfiles += 1
            nbytes += os.path.getsize(os.path.join(stage, *path.split("/")))
            if len(path) > len(longest):
                longest = path
            if "$(" in path or "!(" in path:
                fail(f"{path}: '$(' and '!(' would be read as WiX variables")
    if len(longest) > MAX_REL_PATH:
        fail(f"path too long for MAX_PATH once installed ({len(longest)} > "
             f"{MAX_REL_PATH}): {longest}")
    summary = (f"stage: {nfiles} files, {len(tree)} folders, "
               f"{nbytes / 1048576:.1f} MiB; longest path {len(longest)} chars")
    print(summary)
    return summary


# --- wxs -------------------------------------------------------------------


def wix_id(prefix, rel):
    return prefix + hashlib.sha256(rel.encode("utf-8")).hexdigest()[:40]


def fragment(stage, root_dir_id="INSTALLFOLDER", skip=("gc-app.exe",)):
    """WiX fragment: the folder tree under root_dir_id and one component per
    folder (its files, an HKCU key path, a RemoveFolder)."""
    ET.register_namespace("", WIX_NS)
    q = lambda tag: f"{{{WIX_NS}}}{tag}"  # noqa: E731
    wix = ET.Element(q("Wix"))
    frag = ET.SubElement(wix, q("Fragment"))
    dref = ET.SubElement(frag, q("DirectoryRef"), Id=root_dir_id)
    group = ET.SubElement(frag, q("ComponentGroup"), Id="BundleFiles")

    tree = walk(stage)
    dir_elems = {"": dref}
    dir_ids = {"": root_dir_id}
    for rel, files in tree:
        if rel:
            parent, _, name = rel.rpartition("/")
            did = wix_id("d", rel)
            dir_ids[rel] = did
            dir_elems[rel] = ET.SubElement(dir_elems[parent], q("Directory"),
                                           Id=did, Name=name)
        files = [f for f in files if not (rel == "" and f in skip)]
        if rel == "" and not files:
            continue  # INSTALLFOLDER itself is handled in gc-app.wxs
        cid = wix_id("c", rel or ".")
        comp = ET.SubElement(group, q("Component"), Id=cid,
                             Directory=dir_ids[rel],
                             Guid=str(uuid.uuid5(COMPONENT_NS, rel or ".")).upper())
        for f in files:
            path = f"{rel}/{f}" if rel else f
            ET.SubElement(comp, q("File"), Id=wix_id("f", path), Name=f,
                          Source=os.path.join(stage, *path.split("/")),
                          KeyPath="no")
        ET.SubElement(comp, q("RegistryValue"), Root="HKCU", Key=REG_KEY,
                      Name=cid, Type="integer", Value="1", KeyPath="yes")
        if rel:
            ET.SubElement(comp, q("RemoveFolder"), Id=wix_id("r", rel),
                          Directory=dir_ids[rel], On="uninstall")
    ET.indent(wix)
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            "<!-- Generated by rust/tools/installer/bundle.py; do not edit. -->\n"
            + ET.tostring(wix, encoding="unicode") + "\n")


# --- main ------------------------------------------------------------------


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)

    v = sub.add_parser("version", help="print the MSI version")
    v.add_argument("--manifest-path", default="rust/Cargo.toml")

    a = sub.add_parser("assemble", help="build the staging folder")
    a.add_argument("--repo", required=True, help="repository root")
    a.add_argument("--exe", required=True, help="gc-app.exe to bundle")
    a.add_argument("--stage", required=True, help="output folder (emptied)")
    a.add_argument("--node-zip", help="use this local Node zip (still checked)")
    a.add_argument("--node-shasums", help="use this local SHASUMS256.txt")
    a.add_argument("--npm", default=shutil.which("npm") or "npm",
                   help="npm to run (default: from PATH)")
    a.add_argument("--skip-npm", action="store_true",
                   help="tests only: leave node_modules out")

    w = sub.add_parser("wxs", help="write the WiX fragment for <stage>")
    w.add_argument("--stage", required=True)
    w.add_argument("--out", required=True)

    args = ap.parse_args(argv)
    if args.cmd == "version":
        print(msi_version(args.manifest_path))
    elif args.cmd == "assemble":
        stage = os.path.abspath(args.stage)
        if os.path.exists(stage):
            shutil.rmtree(stage)
        os.makedirs(stage)
        shutil.copy2(args.exe, os.path.join(stage, "gc-app.exe"))
        zip_bytes = verified_node_zip(NODE_VERSION, NODE_ZIP_SHA256,
                                      args.node_zip, args.node_shasums)
        extract_node(zip_bytes, NODE_VERSION, os.path.join(stage, "node"))
        app = os.path.join(stage, "app")
        files = app_files(args.repo)
        copy_app(args.repo, files, app)
        print(f"app: {len(files)} files from git")
        if not args.skip_npm:
            npm_ci(app, args.npm)
            check_fabric_pins(app)
            prune_android(app)
        summary = check_stage(stage)
        step = os.environ.get("GITHUB_STEP_SUMMARY")
        if step:
            with open(step, "a", encoding="utf-8") as s:
                s.write(f"Installer bundle: Node v{NODE_VERSION}; {summary}\n")
    elif args.cmd == "wxs":
        check_stage(args.stage)
        text = fragment(os.path.abspath(args.stage))
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text)
        print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
