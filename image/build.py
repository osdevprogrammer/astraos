#!/usr/bin/env python3
"""Makes astraOS: the whole system as a tree and as an archive, the USB stick,
and the bundle for updates.

    image/build.py [--iso] [--net URL] [--bundle] [--options "..."] [--test]

Needs a checkout of FreeTNU in ./freetnu or beside this one (FREETNU=path) with
its kernel, its programs and drivers built, the packages (tools/universe.py) and
our own programs (tools/build.sh): see docs/building.md. The version comes from
one place: Cargo.toml. --test: a console on the serial port
and a password for root ("freetnu"), for the test machine only.

ASTRA_ARCH=aarch64 makes the one for 64-bit ARM (computers and virtual machines
with UEFI), in build/image-aarch64: astraOS-VERSION-aarch64.iso and .tnuup.
"""
import argparse, glob, os, re, shutil, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
FREETNU = os.path.abspath(os.environ.get("FREETNU") or next((p for p in (ROOT + "/freetnu", ROOT + "/../freetnu") if os.path.isdir(p)), ""))
ARCH = os.environ.get("ASTRA_ARCH", "x86_64")
PC = ARCH == "x86_64"
if not PC and ARCH != "aarch64": sys.exit(f"ASTRA_ARCH={ARCH}?")
SUFFIX = "" if PC else "-" + ARCH
OUT = os.path.join(ROOT, "build/image" + SUFFIX)
STAGE = os.path.join(OUT, "root")
OURS = os.path.join(ROOT, f"target/{ARCH}-unknown-linux-musl/release")
KERNEL = os.path.join(FREETNU, f"kernel/target/{ARCH}-unknown-none{'' if PC else '-softfloat'}/release/freetnu")
EFI = "BOOTX64.EFI" if PC else "BOOTAA64.EFI"
sys.path[:0] = [os.path.join(FREETNU, "tools"), HERE]
os.environ.update(FREETNU_EDITION="minimal", FREETNU_ARCH=ARCH)
import build_rootfs as base, packs

VERSION = re.search(r'^version = "(\d+\.\d+)\.(\d+)"', open(ROOT + "/Cargo.toml").read(), re.M)
VERSION = VERSION[1] if VERSION[2] == "0" else f"{VERSION[1]}.{VERSION[2]}"
VERSION = os.environ.get("ASTRA_VERSION") or VERSION  # (only to try an update out)
SITE = open(ROOT + "/assets/site.txt").read().strip()
SOURCE = open(ROOT + "/assets/source.txt").read().strip()
# new versions, the packages and the apps of the Market (tools/lookie.py puts them there)
FILES = open(ROOT + "/assets/files.txt").read().strip()
UPDATES = f"# where new versions of astraOS come from\nChannel=stable\nServer={FILES}/updates\nMirror=\nAutoCheck=no\n"
# (those for 64-bit ARM are not there yet: they stay where FreeTNU has them from)
PACKAGES = f"# repo <name> <url> [suite] [options]\n#\n# universev2, a copy of it. The list is signed (keys: /etc/tpkg/keys), and it has the\n# sum of every package.\nrepo universe {FILES}/universe stable\n\n# Packages that came with the system.\nrepo local file:///var/tpkg/repo stable [trusted]\n"
# where FreeTNU, the ground of it all, has its own from (tnu-update)
GROUND = "# where new versions of FreeTNU come from (those of astraOS: astra-update.conf)\nChannel=stable\nServer=https://github.com/tnuproject/freetnu/releases/latest/download\nAutoCheck=no\n"

# services of FreeTNU that are not for us: its own updates and login, the text consoles
GONE = ["36-updated", "60-update-check", "70-firstboot", "80-sddm", "90-getty-tty0", "92-getty-tty2", "93-getty-tty3", "94-getty-tty4", "95-getty-tty5", "96-getty-tty6"]
GROUPS = {"netdev": 105, "bluetooth": 106}

def path(rel): return os.path.join(STAGE, rel)
def write(rel, text, mode=0o644):
    p = path(rel); os.makedirs(os.path.dirname(p), exist_ok=True)
    if os.path.lexists(p): os.remove(p)
    with open(p, "wb" if isinstance(text, bytes) else "w") as f: f.write(text)
    os.chmod(p, mode)
def read(rel): return open(path(rel)).read()
def packages(): return packs.names(ARCH)

def licences(idx):
    """Everything in the system that is not ours, and under what terms."""
    o = ["astraOS contains programs by many others. This is what they are called, who", "keeps them and under which licence they are. Their sources:", f"{SITE}/licences", ""]
    for n in sorted(os.listdir(path("var/tpkg/installed"))):
        m = idx.get(n, {})
        if m: o.append(f"{n} {m['Version']}\n    {m.get('License', '')}\n    {m.get('Homepage', '')}")
    r = subprocess.run(["cargo", "metadata", "--format-version", "1", "--offline", "--locked", "--filter-platform", ARCH + "-unknown-linux-musl"], capture_output=True, text=True, cwd=ROOT)
    if r.returncode: sys.exit("cargo metadata: " + r.stderr.strip()[-400:])
    import json
    o += ["", "Libraries within our own programs", ""]
    for p in sorted(json.loads(r.stdout)["packages"], key=lambda p: p["name"]):
        if p.get("source"): o.append(f"{p['name']} {p['version']}\n    {p.get('license') or 'see its sources'}\n    {p.get('repository') or ''}")
    o += ["", "What Miria is made of", "", "llama.cpp\n    MIT\n    https://github.com/ggml-org/llama.cpp", "whisper.cpp\n    MIT\n    https://github.com/ggml-org/whisper.cpp", "(fetched when wanted)", "Qwen 3.5\n    Apache-2.0\n    https://huggingface.co/Qwen", "Whisper\n    MIT\n    https://github.com/openai/whisper", "Piper\n    MIT, with eSpeak NG (GPL-3.0-or-later)\n    https://github.com/rhasspy/piper", "Voices: LJ Speech (public domain), Paola, DaveFX, Thorsten, Faber (CC0), SIWIS (CC BY 4.0)\n    https://huggingface.co/rhasspy/piper-voices", "", "Pictures and letters", "", "Phosphor Icons\n    MIT\n    https://phosphoricons.com"]
    o += [f"{n}\n    OFL-1.1\n    {u}" for n, u, _ in (l.strip().split(" | ") for l in open(ROOT + "/assets/fonts/SOURCES.txt") if l.strip())]
    return "\n".join(o) + "\n"

# programs of others that ours start: without one of them something would wait for ever
NEEDED = "curl nmcli tpkg wpctl pw-play pw-record mpv ffmpeg gsettings flatpak bwrap Xwayland unsquashfs 7z unzip zip pdftoppm heif-dec useradd usermod userdel gpasswd ps sha256sum tnu-update astra-update invidio dbus-update-activation-environment mkfs.ext4 mkfs.exfat mkfs.ntfs mkfs.vfat ntfsresize ntfsfix resize2fs dumpe2fs e2fsck fsck.vfat fsck.exfat xdg-open firefox".split()
NEEDED_FILES = (["usr/share/limine/limine", "usr/share/limine/limine-bios.sys"] if PC else []) + ["usr/share/limine/" + EFI, "System/Library/Astra/boot/limine.conf", "System/Library/Astra/boot/start.png", "System/Library/Astra/boot/start.splash", "System/Library/Astra/boot/startup.efi", "System/Library/Astra/boot/art"]
if not PC: NEEDED.remove("invidio")
def needed():
    there = {f for d in ("bin", "sbin", "usr/bin", "usr/sbin", "usr/libexec") if os.path.isdir(path(d)) for f in os.listdir(path(d))}
    gone = [n for n in NEEDED if n not in there]
    if gone: sys.exit("not in the image: " + " ".join(gone))
    # what the installer looks for before it touches a disk (astrad/src/install.rs, files())
    gone = [f for f in NEEDED_FILES if not os.path.isfile(path(f)) or not os.path.getsize(path(f))]
    if gone: sys.exit("nobody could install this image, it has no " + ", ".join(gone))

def pack_apps():
    """Our apps, packed anew each time and signed with the key they keep (an app
    in the Market with another key would not count as the same)."""
    import json
    have = set(os.listdir(ROOT + "/assets/icons/png"))
    for f in glob.glob(ROOT + "/apps/*/app.json"):
        i = json.load(open(f))["icon"]
        if "." not in i and i + ".png" not in have: sys.exit(f"{f}: there is no icon {i}")
    key = ROOT + "/keys/astraos-apps.key"
    if not os.path.exists(key): key = ROOT + "/build/stub.key"; print("  warning: keys/astraos-apps.key is missing: the apps are signed for trying out only")
    to = ROOT + "/build/apps"; shutil.rmtree(to, ignore_errors=True)
    subprocess.run([ROOT + "/tools/apps.sh", to, key], check=True)
    return sorted(glob.glob(to + "/*.apkg"))

def dress(test):
    """From the tree of FreeTNU to ours. Runs when it is nearly done, before
    the sums of /etc are written down and it is packed."""
    idx = base.universe_index(); ours = pack_apps()
    for n in GONE:
        for f in glob.glob(path(f"etc/bootd/services/{n}.service")): os.remove(f)
    # our programs and what they show
    for n in ["sysboard", "astrad", "astra-link", "astra-run", "astra-guest"]:
        os.makedirs(path("System/Core"), exist_ok=True)
        shutil.copyfile(f"{OURS}/{n}", path(f"System/Core/{n}")); os.chmod(path(f"System/Core/{n}"), 0o755)
    # what Miria thinks and listens with (tools/miria.sh)
    for l in ["v2", "v3", "v4"] if PC else ["a80", "a82"]:
        for n in ["llama-server", "whisper-cli"]:
            f = f"{ROOT}/build/miria/{l}/{n}"
            if not os.path.exists(f): sys.exit("Miria has no engine: sh tools/miria.sh")
            write(f"System/Core/miria/{l}/{n}", open(f, "rb").read(), 0o755)
    shutil.copytree(ROOT + "/assets", path("System/Library/Astra"), dirs_exist_ok=True, ignore=shutil.ignore_patterns(".DS_Store", "*.svg", "release", "legal", "site.txt", "source.txt", "licences.json"))
    write("System/Library/Astra/site", SITE + "\n")
    # (what the Market has for one kind of processor only: Steam, Wine, NVIDIA's driver)
    import json; write("System/Library/Astra/linux/packs.json", json.dumps([p for p in json.loads(read("System/Library/Astra/linux/packs.json")) if p.get("only", ARCH) == ARCH], ensure_ascii=False))
    # our letters, for the browser and the programs of Linux too; the large ones lie only there
    f = path("usr/share/fonts/astra"); os.makedirs(f, exist_ok=True); shutil.move(path("System/Library/Astra/fonts/more"), f + "/more")
    for x in glob.glob(ROOT + "/assets/fonts/*.ttf"):
        if not os.path.basename(x).startswith("Noto"): shutil.copyfile(x, f + "/" + os.path.basename(x))
    # the clothes of the browser: its own pages and looks, and how its engine behaves
    b, e = ROOT + "/apps/browser/src/", "usr/lib/firefox/"
    if not os.path.isdir(path(e)): sys.exit("the engine of the browser is not where it was: " + e)
    for f, to in [("chrome.css", "System/Library/Astra/browser/chrome.css"), ("start.html", "System/Library/Astra/browser/start.html"), ("planet.cfg", e + "planet.cfg"), ("autoconfig.js", e + "defaults/pref/autoconfig.js"), ("policies.json", e + "distribution/policies.json")]: write(to, open(b + f).read())
    v = re.search(r"^Version=(\d+)([\d.]*)$", read(e + "application.ini"), re.M); write("System/Library/Astra/browser/engine.js", f'engine["{v[1]}"] = "{v[1]}{v[2]}";\n')
    # how it starts from a disk (astrad puts this there: astrad/src/install.rs)
    b = path("System/Library/Astra/boot"); os.makedirs(b, exist_ok=True); pics = art()
    for f in ["start.png", "start.splash", "art"]: shutil.copyfile(f"{pics}/{f}", f"{b}/{f}")
    chooser(b + "/startup.efi")
    write("System/Library/Astra/boot/limine.conf", limine("root=PARTUUID=@ROOT@ " + OPTIONS, ["start.splash"]))
    apps = path("System/Applications"); os.makedirs(apps, exist_ok=True)
    for f in ours: shutil.copyfile(f, os.path.join(apps, os.path.basename(f)))
    sys.path.insert(0, HERE); import icons; icons.put(ROOT + "/assets/icons/png", path("usr/share/icons/Astra"))
    if os.path.isdir(HERE + "/root"): shutil.copytree(HERE + "/root", STAGE, dirs_exist_ok=True, symlinks=True)
    # who we are
    write("etc/os-release", f'NAME="astraOS"\nID=astraos\nID_LIKE=freetnu\nVERSION="{VERSION}"\nVERSION_ID={VERSION}\nPRETTY_NAME="astraOS {VERSION}"\nVARIANT_ID=astra\nHOME_URL="{SITE}"\nSUPPORT_URL="{SITE}"\nBUILD_ID={time.strftime("%Y%m%d")}\n')
    write("etc/hostname", "astra\n"); write("etc/issue", ""); write("etc/motd", "")
    # two commands, one program: astra-update brings astraOS up to date, tnu-update FreeTNU below it
    if os.path.lexists(path("usr/sbin/astra-update")): os.remove(path("usr/sbin/astra-update"))
    os.symlink("tnu-update", path("usr/sbin/astra-update"))
    # (a name of its own: an update puts it on computers that have the older file beside it, and it is read after that one)
    write("etc/sysctl.d/20-astra.conf", "# Short turns, quick wake-ups: a desktop. docs/kernel-profiles.md of FreeTNU\nkernel.profile = desktop\n")
    if PC: write("etc/tpkg/sources.list", PACKAGES)
    write("etc/astra-update.conf", UPDATES); write("etc/tnu-update.conf", GROUND)
    write("etc/astra-update/keys/astraos.pub", open(ROOT + "/assets/release/astraos.pub").read())
    # nobody is here yet, and nobody can sign in as root
    for d in ["home/liveuser", "etc/freetnu"]: shutil.rmtree(path(d), ignore_errors=True)
    os.makedirs(path("etc/freetnu"), exist_ok=True); write("etc/freetnu/profile", "PROFILE=astra\nROLES=\nAPPS=\n")
    write("etc/bootd/tmpfiles.conf", "".join(l + "\n" for l in read("etc/bootd/tmpfiles.conf").splitlines() if "liveuser" not in l))
    write("etc/passwd", "".join(l + "\n" for l in read("etc/passwd").splitlines() if l.split(":")[0] not in ("liveuser", "sddm")))
    g = [l.split(":") for l in read("etc/group").splitlines() if l.split(":")[0] not in ("liveuser", "sddm")]
    for l in g: l[3] = ",".join(u for u in l[3].split(",") if u not in ("liveuser", "sddm"))
    for n, i in GROUPS.items():
        if not any(l[0] == n for l in g): g.append([n, "x", str(i), ""])
    write("etc/group", "".join(":".join(l) + "\n" for l in g))
    root = base.shadow_hash("freetnu") if test else "!"
    write("etc/shadow", f"root:{root}:{base.DAY}:0:99999:7:::\nmessagebus:!:{base.DAY}:0:99999:7:::\nnobody:!:{base.DAY}:0:99999:7:::\n")
    if test: write("etc/bootd/services/90-test.service", "[Service]\nDescription=Test console\nType=simple\nExec=/sbin/login\nRestart=always\nForeground=yes\n")
    write("usr/share/doc/astraos/LICENCES.txt", licences(idx))
    # what belongs to the system: an update installs what is new in this list
    write("usr/share/freetnu/profiles/astra.profile", f"name=astraOS\nvariant_id=astra\npackages={' '.join(packages())}\n")
    # programs of the base that make no sense without its text console
    for f in ["usr/share/applications/freetnu-installer.desktop"]:
        if os.path.exists(path(f)): os.remove(path(f))
    ground()

BASE = "usr/share/freetnu/base-release"
def freetnu():
    """The version of FreeTNU that this is made from: 0.7.0"""
    # (without a repository of its own git answers for the one around it: 27.0.8 went out with "FreeTNU 27.0.8" in it)
    own = os.path.exists(FREETNU + "/.git")
    v = os.environ.get("FREETNU_VERSION") or (own and subprocess.run(["git", "-C", FREETNU, "describe", "--tags", "--abbrev=0", "--match", "v[0-9]*"], capture_output=True, text=True).stdout) or open(HERE + "/freetnu.txt").read()
    v = re.search(r"\d+\.\d+\.\d+", v)
    return v[0] if v else sys.exit("which version of FreeTNU is this? FREETNU_VERSION=0.7.0")

def ground():
    """What of FreeTNU is here as it is, and what is not: tnu-update brings only
    the first up to date (usr/share/freetnu/derived). For that FreeTNU is laid
    out once more, by itself, as it makes its own bundle for updates."""
    import filecmp, mkota
    bare = os.path.join(OUT, "ground"); v = freetnu()
    # (27.0.8 went out with a kernel that called itself 0.1.0)
    k = open(KERNEL, "rb").read()
    if f"FreeTNU version {v} ".encode() not in k: sys.exit(f"the kernel is not of FreeTNU {v}: {re.findall(rb'FreeTNU version [0-9.]+', k)[:1]}")
    subprocess.run([sys.executable, "-c", "import sys, build_rootfs as b; b.STAGE, b.OUT, b.OFFLINE_PKGS = sys.argv[1], '/dev/null', []; b.main()", bare], check=True, stdout=subprocess.DEVNULL,
                   env={**os.environ, "PYTHONPATH": os.path.join(FREETNU, "tools"), "FREETNU_EDITION": "minimal", "FREETNU_ARCH": ARCH, "FREETNU_VERSION": v})
    here = base.STAGE; mkota.STAGE = bare; theirs = mkota.owned(); mkota.STAGE = here
    def same(a, b):
        if os.path.islink(a) or os.path.islink(b): return os.path.islink(a) and os.path.islink(b) and os.readlink(a) == os.readlink(b)
        return os.path.isfile(b) and os.stat(a).st_mode == os.stat(b).st_mode and filecmp.cmp(a, b, shallow=False)
    out = []
    for d, ds, fs in os.walk(bare):
        for f in fs + [x for x in ds if os.path.islink(os.path.join(d, x))]:
            p = os.path.join(d, f); rel = os.path.relpath(p, bare)
            if mkota.excluded(rel) or rel in theirs or rel == "usr/share/freetnu/etc.sums": continue
            # (a package of ours may lie over it: then FreeTNU's own is kept below)
            under = path("var/tpkg/base/" + rel); mine = under if os.path.lexists(under) else path(rel)
            out.append(("= " if same(p, mine) else "- ") + rel)
    write("usr/share/freetnu/derived", "tool astra-update\n" + "".join(l + "\n" for l in sorted(out, key=lambda l: l[2:])))
    write(BASE, "".join(l + "\n" for l in open(bare + "/etc/os-release").read().splitlines() if not l.startswith(("VARIANT", "BUILD_ID"))))
    shutil.rmtree(bare); print(f"FreeTNU {v}: {sum(l[0] == '=' for l in out)} files as they are, {sum(l[0] == '-' for l in out)} of our own or left out")

def stage(test):
    if not os.path.exists(f"{OURS}/sysboard"): sys.exit(f"our programs are not built{'' if PC else ' for ' + ARCH}: tools/build.sh")
    os.makedirs(OUT, exist_ok=True)
    base.STAGE, base.OUT, base.DESKTOP, base.SERVER = STAGE, os.path.join(OUT, "initrd.tar"), True, False
    base.DESKTOP_PKGS, base.LIVE_DESKTOP_PKGS, base.OFFLINE_PKGS, base.VERSION = packages(), [], [], VERSION
    base.desktop_config = lambda: base.hardlink(f"{STAGE}/usr/bin/tnu-auth", f"{STAGE}/usr/libexec/tnu-checkpass")
    base.edition_config = lambda idx: None
    base.stamp_version = lambda: dress(test)
    base.main()

def chooser(to):
    """what asks for the system where there are several (startup/startup.c)"""
    if not shutil.which("zig"): sys.exit("zig is missing: it builds startup/startup.c")
    subprocess.run(["zig", "cc", "-target", ARCH + "-uefi", "-O2", "-ffreestanding", "-fno-stack-protector", "-fshort-wchar", *(["-mno-red-zone"] if PC else []), "-nostdlib", "-Wall", "-Wextra", "-Wl,-e,EfiMain", "-o", to, ROOT + "/startup/startup.c"], check=True)
    for x in glob.glob(os.path.splitext(to)[0] + ".*"):
        if x != to: os.remove(x)

def art():
    d = os.path.join(OUT, "art")
    subprocess.run(["cargo", "run", "-q", "--release", "-p", "gfx", "--example", "bootart", "--", d], cwd=ROOT, check=True)
    return d

LOOK = """timeout: 0
quiet: no
verbose: no
editor_enabled: no
interface_help_hidden: yes
interface_branding:
wallpaper: boot():/boot/limine/start.png
wallpaper_style: centered
backdrop: 000000
term_margin: 0
term_margin_gradient: 0
term_background: ff000000
term_background_bright: ff000000
term_foreground: 000000
term_foreground_bright: 000000
term_palette: 000000;000000;000000;000000;000000;000000;000000;000000
term_palette_bright: 000000;000000;000000;000000;000000;000000;000000;000000
"""
def limine(options, modules):
    """The boot loader shows our picture and starts; its own words are black
    on black. In no place does it ask anything."""
    return LOOK + "\n/astraOS\n    protocol: limine\n    path: boot():/boot/freetnu\n" + "".join(f"    module_path: boot():/boot/{m}\n" for m in modules) + f"    cmdline: {options}\n"
OPTIONS = "init=/sbin/bootd quiet splash vt=off panic=30"

def beside(to):
    """The packages that lie beside the system on the stick (image/packs.py)."""
    want = packs.beside(ARCH)
    idx = base.universe_index(); have = set(os.listdir(path("var/tpkg/installed"))); os.makedirs(to); o = []
    for n in want:
        if n not in idx: sys.exit(f"{n} is not in universev2")
    for n in reversed([n for n in base.closure(want, idx) if n not in have] if want else []):
        f = os.path.basename(idx[n]["Filename"]); shutil.copyfile(os.path.join(base.UNIVERSE_OUT, idx[n]["Filename"]), os.path.join(to, f)); o.append(f"{n} {f} {idx[n]['SHA256']}\n")
    open(os.path.join(to, "list"), "w").write("".join(o))

def net(url):
    """The small image (--net): what would lie beside the system is fetched from
    `url` while it is installed. The system in it knows their sums and lengths
    (astrad/src/install.rs), so the server need not be trusted. The files for the
    server are left in OUT/net."""
    import io, tarfile
    if not url.startswith("https://"): sys.exit("--net: https:// only")
    to = OUT + "/net"; shutil.rmtree(to, ignore_errors=True); beside(to); o = url.rstrip("/") + "\n"
    for l in open(to + "/list"): n, f, s = l.split(); o += f"{n} {f} {s} {os.path.getsize(os.path.join(to, f))}\n"
    if o.count("\n") < 2: sys.exit("--net: nothing lies beside this system")
    shutil.copyfile(OUT + "/initrd.tar", OUT + "/initrd-net.tar")
    with tarfile.open(OUT + "/initrd-net.tar") as t: dot = "./" if t.next().name.startswith(".") else ""
    with tarfile.open(OUT + "/initrd-net.tar", "a", format=tarfile.GNU_FORMAT) as t:
        i = tarfile.TarInfo(dot + "System/Library/Astra/net"); i.size = len(o.encode()); i.mode = 0o644; i.mtime = int(time.time()); t.addfile(i, io.BytesIO(o.encode()))

def iso(more, small=False):
    # the newer Limine of FreeTNU's Makefile: it finds the drive it was started from on more
    # computers (Fast Boot, Ventoy without UEFI, drives that take no large reads)
    # (on ARM the older one: the new one does not start our kernel there)
    lim = FREETNU + "/third_party/limine" + ("/new" if PC else ""); r = os.path.join(OUT, "iso-net" if small else "iso"); shutil.rmtree(r, ignore_errors=True)
    for d in ["boot/limine", "EFI/BOOT"]: os.makedirs(os.path.join(r, d))
    a = art()
    shutil.copyfile(KERNEL, r + "/boot/freetnu")
    subprocess.run([sys.executable, FREETNU + "/tools/pgzip.py", OUT + ("/initrd-net.tar" if small else "/initrd.tar"), r + "/boot/initrd.tar"], check=True)
    shutil.copyfile(a + "/start.png", r + "/boot/limine/start.png"); shutil.copyfile(a + "/start.splash", r + "/boot/start.splash")
    open(r + "/boot/limine/limine.conf", "w").write(limine(f"{OPTIONS} astra.live{' ' + more if more else ''}", ["initrd.tar", "start.splash"]))
    for f in ["limine-bios.sys", "limine-bios-cd.bin"] if PC else []: shutil.copy(f"{lim}/{f}", r + "/boot/limine/")
    shutil.copy(lim + "/limine-uefi-cd.bin", r + "/boot/limine/")
    for f in ["BOOTX64.EFI", "BOOTIA32.EFI"] if PC else [EFI]: shutil.copy(f"{lim}/{f}", r + "/EFI/BOOT/")
    if not small: beside(r + "/packs")
    out = os.path.join(OUT, f"astraOS-{VERSION}{SUFFIX}{'-netinstall' if small else ''}.iso")
    subprocess.run(["xorriso", "-as", "mkisofs", "-R", "-r", "-J", "-V", "ASTRAOS", *(["-b", "boot/limine/limine-bios-cd.bin", "-no-emul-boot", "-boot-load-size", "4", "-boot-info-table", "-hfsplus", "-apm-block-size", "2048"] if PC else []),
                    "--efi-boot", "boot/limine/limine-uefi-cd.bin", "-efi-boot-part", "--efi-boot-image", "--protective-msdos-label", r, "-o", out], check=True, stderr=subprocess.DEVNULL)
    if PC: subprocess.run([lim + "/limine", "bios-install", out], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    print(f"{out} ({os.path.getsize(out) >> 20} MiB)")

def bundle():
    """What an installed system needs to become this version (astra-update): all
    files of the system that no package brings, and the kernel. Packages come
    from universev2, by the list in astra.profile."""
    import gzip, tarfile, io, mkota
    notes = f"{ROOT}/docs/releases/{VERSION}.txt"; notes = open(notes).read().strip().replace("\n", "\\n") if os.path.exists(notes) else f"astraOS {VERSION}"
    mkota.STAGE = STAGE; now = int(time.time()); out = os.path.join(OUT, f"astraOS-{VERSION}{SUFFIX}.tnuup")
    below = open(os.path.join(STAGE, BASE)).read()
    with gzip.open(out, "wb", compresslevel=9) as z, tarfile.open(fileobj=z, mode="w|", format=tarfile.GNU_FORMAT) as t:
        def put(name, data, mode=0o644):
            i = tarfile.TarInfo(name); i.size = len(data); i.mode = mode; i.mtime = now; t.addfile(i, io.BytesIO(data))
        put("UPDATE/manifest", f"Version: {VERSION}\nCodename: \nReleased: {time.strftime('%Y-%m-%d', time.gmtime(now))}\n{'' if PC else f'Architecture: {ARCH}' + chr(10)}Notes: {notes}\n".encode())
        put("UPDATE/post-update", f"""/usr/sbin/tnu-update migrate
# until 27.0.7 tnu-update was the command that updated astraOS. Now astra-update
# does that, and tnu-update brings FreeTNU up to date, from its own releases
if grep -q -e '{SOURCE.split("github.com/")[-1]}' -e '://bank[.]' /etc/tnu-update.conf; then
    cat > /etc/tnu-update.conf <<'END'
{GROUND}END
    rm -f /etc/tnu-update/keys/astraos.pub /var/tnu-update/incoming/*
fi
# which FreeTNU this is. (27.0.8 said 27.0.8, and would keep it for ever as the newer one)
if [ ! -e /{BASE} ] || grep -q '^VERSION_ID=2[0-9]' /{BASE}; then
    cat > /{BASE} <<'END'
{below}END
fi
""".encode(), 0o755)
        # beside the files and not among them: the astra-update of 27.0.8 compares the one that is there
        put("UPDATE/base-release", below.encode())
        mkota.add_system(t, now, mkota.owned() | {BASE})
        put("boot/freetnu", open(KERNEL, "rb").read())
    print(f"{out} ({os.path.getsize(out) >> 20} MiB)")

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--iso", action="store_true"); ap.add_argument("--bundle", action="store_true"); ap.add_argument("--net", metavar="URL"); ap.add_argument("--no-stage", action="store_true"); ap.add_argument("--options", default=""); ap.add_argument("--test", action="store_true"); a = ap.parse_args()
    if not a.no_stage: stage(a.test)
    needed()
    # where the bootloader of an installed system takes its settings from (disk.install)
    if a.iso: iso(a.options)
    if a.net: net(a.net); iso(a.options, True)
    if a.bundle:
        if a.test: sys.exit("an update is never made of a test system")
        bundle()
