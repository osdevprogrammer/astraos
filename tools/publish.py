#!/usr/bin/env python3
"""Signs a version that lies in build/image and makes it the newest one at the server of the updates.

    python3 tools/publish.py COOKIES            (COOKIES: tools/lookie.py)
    python3 tools/publish.py --only-make        nothing is sent: it lies in build/updates

Computers ask FILES/updates (assets/files.txt) for stable.manifest and believe it only with a
signature of keys/astraos-ota.key. versions.json there names every version (Recovery Tool); each
has a folder of its own, v27.0.9. The bundle comes from image/build.py --bundle.
"""
import datetime, glob, json, os, re, shutil, subprocess, sys, urllib.error, urllib.request
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); FILES = open(ROOT + "/assets/files.txt").read().strip(); OUT = ROOT + "/build/updates"
V = re.search(r'^version = "(\d+\.\d+)\.(\d+)"', open(ROOT + "/Cargo.toml").read(), re.M); V = V[1] if V[2] == "0" else f"{V[1]}.{V[2]}"

if __name__ == "__main__":
    if len(sys.argv) != 2: sys.exit(__doc__)
    try:
        with urllib.request.urlopen(FILES + "/updates/versions.json", timeout=30) as r: known = json.load(r)
    except urllib.error.HTTPError as e:
        if e.code != 404: raise
        known = []
    new = f"{OUT}/v{V}"; shutil.rmtree(OUT, ignore_errors=True); os.makedirs(new)
    for arch, tail in (("x86_64", ""), ("aarch64", "-aarch64")):
        f = f"{ROOT}/build/image{tail}/astraOS-{V}{tail}"
        if not os.path.exists(f + ".tnuup"): print(f"{arch}: there is no bundle, left out"); continue
        iso = subprocess.run(["sha256sum", f + ".iso"], capture_output=True, text=True, check=True).stdout.split()[0]
        subprocess.run([ROOT + "/target/release/astra-release", "make", "--version", V, "--arch", arch, "--bundle", f + ".tnuup", "--iso", f"{os.path.getsize(f + '.iso')}:{iso}", "--notes", f"docs/releases/{V}.txt", "--out", new], cwd=ROOT, check=True)
    files = sorted(os.listdir(new))
    if not files: sys.exit("nothing to make known: python3 image/build.py --iso --bundle")
    for f in files: os.link(f"{new}/{f}", f"{OUT}/{f}")
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    known = [k for k in known if k["tag_name"] != "v" + V] + [{"tag_name": "v" + V, "published_at": now, "assets": [{"name": f, "size": os.path.getsize(f"{new}/{f}")} for f in files]}]
    json.dump(known, open(OUT + "/versions.json", "w"), indent=1)
    if sys.argv[1] != "--only-make": sys.exit(subprocess.run([sys.executable, ROOT + "/tools/lookie.py", os.path.abspath(sys.argv[1]), OUT, "updates"]).returncode)
