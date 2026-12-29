#!/usr/bin/env python3
"""Copies the apps of the Market into a folder that any web server can give out (assets/files.txt says where it is).

    python3 tools/market.py FOLDER [--below 27.1]      --below: without what needs this version or a later one

FOLDER gets apps.json (all of them), home.json (what the first page shows), the apps, their icons and
their pictures. Every app is compared with the sum that the server says. Reviews are not copied: the
Market asks the server for them.
"""
import concurrent.futures as cf, hashlib, json, os, re, sys, urllib.parse, urllib.request
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); SITE = open(ROOT + "/assets/site.txt").read().strip()
CATS = "games create work media internet learn develop tools system".split()
OUT = sys.argv[1] if len(sys.argv) > 1 else sys.exit(__doc__); BELOW = sys.argv[sys.argv.index("--below") + 1] if "--below" in sys.argv else ""

def nums(v): return [int(x) for x in re.findall(r"\d+", v)]
def get(p):
    with urllib.request.urlopen(urllib.request.Request(urllib.parse.urljoin(SITE, p), headers={"User-Agent": "astraOS-market"}), timeout=120) as r: return r.read()
def ask(p): return json.loads(get(p))
def put(rel, data):
    p = os.path.normpath(os.path.join(OUT, rel))
    if not p.startswith(os.path.abspath(OUT) + os.sep): sys.exit(f"{rel}?")
    os.makedirs(os.path.dirname(p), exist_ok=True); open(p, "wb").write(data); return "/" + rel
def kind(d): return ".png" if d[:4] == b"\x89PNG" else ".jpg" if d[:3] == b"\xff\xd8\xff" else ".webp" if d[8:12] == b"WEBP" else ".svg" if b"<svg" in d[:500] else ".bin"

def one(a):
    i = a["id"]
    if not re.fullmatch(r"[A-Za-z0-9._-]+", i) or i.startswith("."): sys.exit(f"{i}: not a name")
    a = {**a, **ask("/api/market/app/" + i)}
    for k in ("said", "mine", "each"): a.pop(k, None)
    d = get(a["file"])
    if hashlib.sha256(d).hexdigest() != a["sum"] or len(d) != a["size"]: sys.exit(f"{i}: this is not what the server says it is")
    v = re.sub(r"[^A-Za-z0-9._-]", "_", a["version"]); a["file"] = put(f"apps/{i}-{v}.apkg", d)
    if a.get("icon"):
        d = get(a["icon"])
        # (icons under /common/ have their shape already: iconOf in the Market)
        a["icon"] = put(a["icon"].lstrip("/").split("?")[0], d) if a["icon"].startswith("/common/") else put(f"icons/{i}{kind(d)}", d)
    shots = []
    for n, s in enumerate(a.get("shots") or []): d = get(s); shots.append(put(f"shots/{i}-{n + 1}{kind(d)}", d))
    a["shots"] = shots; return a

if __name__ == "__main__":
    OUT = os.path.abspath(OUT); all_ = {a["id"]: a for c in CATS for a in ask("/api/market/apps?cat=" + c)}
    left = sorted(i for i, a in all_.items() if BELOW and nums(a["needs"]) >= nums(BELOW))
    with cf.ThreadPoolExecutor(4) as ex: apps = list(ex.map(one, [a for i, a in sorted(all_.items()) if i not in left]))
    known = {a["id"] for a in apps}; home = ask("/api/market/home")
    put("apps.json", json.dumps(apps, ensure_ascii=False).encode()); put("home.json", json.dumps({k: [a["id"] for a in home[k] if a["id"] in known] for k in ("first", "new", "top")}).encode())
    print(f"{len(apps)} apps, {sum(a['size'] for a in apps) / 1e6:.1f} MB"); print("left out:", ", ".join(left) or "none")
