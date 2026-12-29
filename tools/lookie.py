#!/usr/bin/env python3
"""Puts files on the site at Lookie Sites that computers with astraOS ask (assets/files.txt).

    python3 tools/lookie.py COOKIES FOLDER TO [NAME...]     what is in FOLDER goes to TO/ on the site (NAME: only these)

COOKIES is a file with a session of the owner of the site (as curl -c writes it). What is there
already in the same length is left alone, except lists (.json, .manifest, .sig, Packages, .html),
which are always sent, and last: nobody is told of a file before it can be fetched.
"""
import concurrent.futures as cf, html, os, re, subprocess, sys, tempfile, threading, time, urllib.parse
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); FILES = open(ROOT + "/assets/files.txt").read().strip()
SLUG = FILES.rsplit("/", 1)[1]; AT = "https://lookie.me.uk/lookiesites/"; LISTS = (".json", ".manifest", ".sig", "Packages", ".html")
MOST = 10**9  # what the site takes as one file

def curl(*a): return subprocess.run(["curl", "-sS", "--retry", "3", "--connect-timeout", "20", *a], capture_output=True, text=True)
def key(jar):
    t = curl("-b", jar, f"{AT}manage.php?slug={SLUG}").stdout
    m = re.search(r'name="csrf[^"]*" value="([^"]+)"', t); n = re.search(r'name="(csrf[^"]*)"', t)
    if not m or 'action="upload.php"' not in t: sys.exit("not signed in at Lookie Sites")
    return n[1], html.unescape(m[1])
def there(rel):
    r = curl("-I", FILES + "/" + urllib.parse.quote(rel)).stdout; m = re.findall(r"(?im)^content-length: *(\d+)", r)
    return int(m[-1]) if re.search(r"(?m)^HTTP/\S+ 200", r) and m else -1

if __name__ == "__main__":
    if len(sys.argv) < 4: sys.exit(__doc__)
    jar, folder, to, only = sys.argv[1], sys.argv[2], sys.argv[3].strip("/"), set(sys.argv[4:])
    all_ = sorted(os.path.relpath(os.path.join(d, f), folder) for d, _, l in os.walk(folder) for f in l if not f.endswith(".part"))
    if only: all_ = [f for f in all_ if f in only]
    big = [f for f in all_ if os.path.getsize(f"{folder}/{f}") > MOST]
    if big: sys.exit("too large for the site: " + ", ".join(big))
    name, value = key(jar); one = threading.Lock(); done = [0, 0]; t0 = time.time()
    def send(f):
        rel, p = (to + "/" + f).lstrip("/"), os.path.join(folder, f); n = os.path.getsize(p)
        if not f.endswith(LISTS) and there(rel) == n: r = True
        else:
            for k in range(4):
                # (the key goes through a file: what a program is started with can be seen by others)
                with tempfile.NamedTemporaryFile("w", prefix="lookie", dir=os.path.dirname(os.path.abspath(jar))) as c:
                    c.write(value); c.flush(); a = curl("--max-time", "3600", "-b", jar, "-o", os.devnull, "-w", "%{http_code} %{redirect_url}", "-F", f"{name}=<{c.name}", "--form-string", "slug=" + SLUG, "--form-string", "path=" + rel, "-F", f'file=@"{p}";type=application/octet-stream', AT + "upload.php")
                if r := there(rel) == n: break
                print(f"again: {rel} ({a.stdout.strip()[:120]} {a.stderr.strip()[:120]})", flush=True); time.sleep(5 * (k + 1))
        with one:
            done[0] += r; done[1] += n
            if done[0] % 50 == 0 or n > 5e7: print(f"{done[0]} of {len(all_)}, {done[1] / 1e6:.0f} MB, {time.time() - t0:.0f} s", flush=True)
        return r
    lists = [f for f in all_ if f.endswith(LISTS)]; ok = True
    with cf.ThreadPoolExecutor(3) as ex: ok = all(list(ex.map(send, [f for f in all_ if f not in lists])))
    if not ok: sys.exit("something is missing there: the lists were not sent")
    ok = all([send(f) for f in lists]); print(f"{done[0]} of {len(all_)} files are there"); sys.exit(not ok)
