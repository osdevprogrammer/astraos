//! Puts astraOS on a disk, from the stick it was started from: on an empty
//! one, or anew over the one that is there, whose people and files stay.
use crate::{disk, log};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub type Res<T> = Result<T, String>;
type Say<'a> = &'a mut dyn FnMut(Value);
pub const WORK: &str = "/run/astra-install";
/// How the system starts from a disk: made with the image.
pub const BOOT: &str = "/System/Library/Astra/boot";
const LIMINE: &str = "/usr/share/limine";
/// What the firmware of this kind of computer starts from \EFI\BOOT.
pub const EFI: &str = if cfg!(target_arch = "aarch64") { "BOOTAA64.EFI" } else { "BOOTX64.EFI" };
/// The least a disk must have for the system and a life in it.
pub const LEAST: u64 = 20_000_000_000;
/// The name of the part of the disk, also for the one who looks for it.
pub const NAME: &str = "astraOS";
const NOT_OURS: [&str; 12] = ["proc", "sys", "dev", "run", "tmp", "home", "root", "var", "boot", "mnt", "media", "etc"];
/// What of the settings of the machine belongs to its people.
const STAYS: [&str; 22] = ["passwd", "shadow", "hostname", "hosts", "localtime", "locale.conf", "vconsole.conf", "machine-id", "fstab", "wlan.conf", "network.conf", "resolv.conf", "adjtime", "astra", "ssh", "bluetooth", "invidio", "sudoers.d", "cups", "NetworkManager", "subuid", "subgid"];
/// Programs people had added, to be fetched again once there is a network.
const AGAIN: &str = "var/lib/astra/again";
/// On the image that is installed over the network: where the packages are that
/// do not lie beside it, and what they have to be (image/build.py --net).
const NET: &str = "/System/Library/Astra/net";
/// What Windows games need could not be put there, and is fetched later.
static LATER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The packages this system was made of when it was last looked at.
const MADE: &str = "/var/lib/astra/made-of";

fn text(p: impl AsRef<Path>) -> String { fs::read_to_string(p).unwrap_or_default().trim().to_string() }
pub fn e<T: std::fmt::Display>(what: &str) -> impl Fn(T) -> String + '_ { move |x| { log(&format!("install: {what}: {x}")); format!("{what} ({x})") } }
pub fn sh(p: &str, a: &[&str]) -> Res<String> {
    let o = Command::new(p).args(a).env("LC_ALL", "C").stdin(Stdio::null()).output().map_err(e("A program for the installation is missing"))?;
    if o.status.success() { return Ok(String::from_utf8_lossy(&o.stdout).trim().into()); }
    let t = [o.stderr, o.stdout].iter().map(|b| String::from_utf8_lossy(b).trim().to_string()).find(|t| !t.is_empty()).unwrap_or_default(); log(&format!("install: {p} {a:?}: {t}")); Err(t.lines().last().unwrap_or(p).to_string())
}
pub fn put(p: &str, b: &[u8]) -> Res<()> { if let Some(d) = Path::new(p).parent() { fs::create_dir_all(d).map_err(e("The disk could not be written"))?; } fs::write(p, b).map_err(e("The disk could not be written")) }
/// Something is done while the other end tells how far it is.
fn wait<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static, mut tell: impl FnMut()) -> Res<T> {
    let (tx, rx) = mpsc::channel(); std::thread::spawn(move || { let _ = tx.send(what()); });
    loop { match rx.recv_timeout(Duration::from_millis(400)) { Ok(v) => return Ok(v), Err(mpsc::RecvTimeoutError::Timeout) => tell(), Err(_) => return Err("The installation stopped unexpectedly".into()) } }
}
fn size_of(p: &Path) -> u64 { let mut n = 0; for f in fs::read_dir(p).into_iter().flatten().flatten() { let Ok(m) = f.path().symlink_metadata() else { continue }; n += if m.is_dir() { 4096 + size_of(&f.path()) } else if m.is_file() && m.nlink() == 1 { m.len() } else { 512 }; } n }
/// The folders at the top that are the system.
fn tops() -> Vec<String> { let mut v: Vec<String> = fs::read_dir("/").into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|n| !NOT_OURS.contains(&n.as_str()) && !n.starts_with('.')).collect(); v.sort(); v }
fn written(dev: &str) -> u64 { text(format!("/sys/block/{}/stat", dev.trim_start_matches("/dev/"))).split_whitespace().nth(6).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) * 512 }
fn used(at: &str) -> u64 { let Ok(c) = std::ffi::CString::new(at) else { return 0 }; let mut s: libc::statvfs = unsafe { std::mem::zeroed() }; if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 { return 0; } (s.f_blocks as u64).saturating_sub(s.f_bfree as u64) * s.f_frsize as u64 }

/// What was mounted is let go again, whatever happens.
pub struct Held(Vec<String>);
impl Held {
    pub fn new() -> Held { Held(vec![]) }
    pub fn mount(&mut self, dev: &str, at: &str, a: &[&str]) -> Res<()> { fs::create_dir_all(at).map_err(e("No room for the work"))?; let mut v = a.to_vec(); v.extend([dev, at]); sh("mount", &v)?; self.0.push(at.into()); Ok(()) }
    pub fn free(&mut self) -> Res<()> { let mut bad = Ok(()); while let Some(m) = self.0.pop() { if let Err(x) = sh("umount", &[&m]) { bad = Err(x); } } bad }
}
impl Drop for Held { fn drop(&mut self) { let _ = self.free(); } }

/// The systems of ours that are on the disks: where, which one, and whose.
pub fn found() -> Vec<Value> {
    let mut v = vec![];
    for d in disk::all() {
        let Some(l) = d["parts"].as_array() else { continue }; if d["ro"] == true { continue; } if !l.iter().any(|p| p["role"] == "efi") { continue; }
        for p in l.iter().filter(|p| p["fs"] == "ext4" && p["gpt"] == NAME) {
            let Some(dev) = p["dev"].as_str() else { continue }; let at = format!("{WORK}/look"); let mut h = Held(vec![]); if h.mount(dev, &at, &["-t", "ext4", "-o", "ro"]).is_err() { continue; }
            let os = text(format!("{at}/etc/os-release")); let get = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim_matches('"').to_string(); if get("ID=") != "astraos" { continue; }
            // our startup partition: another system on the same disk has its own
            let id = text(format!("{at}/etc/fstab")).lines().find(|l| l.split_whitespace().nth(1) == Some("/boot/efi")).and_then(|l| l.strip_prefix("PARTUUID=")).and_then(|l| l.split_whitespace().next()).map(String::from); let Some(boot) = l.iter().filter(|p| p["role"] == "efi").find(|p| match &id { Some(i) => p["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(i)), None => p["gpt"] == "ESP" }) else { continue };
            let who: Value = serde_json::from_str(&text(format!("{at}/etc/astra/people.json"))).unwrap_or_default(); let who: Vec<Value> = who["all"].as_array().into_iter().flatten().map(|p| json!({ "name": p["name"], "user": p["user"], "face": p["face"] })).collect();
            v.push(json!({ "disk": d["dev"], "model": d["model"], "size": d["size"], "out": d["out"], "part": dev, "boot": boot["dev"], "version": get("VERSION_ID="), "people": who }));
        }
    } v
}

pub fn run(w: &Value, say: Say) -> Res<Value> {
    if !crate::device::live() { return Err("astraOS is installed already".into()); }
    let keep = w["keep"] == true; let dev = w["disk"].as_str().unwrap_or("").to_string(); log(&format!("install: {dev}{}", if keep { ", its people stay" } else { "" }));
    LATER.store(false, std::sync::atomic::Ordering::SeqCst); let r = if keep { over(w["part"].as_str().unwrap_or(""), say) } else if w["way"].is_object() { next_to(&dev, &w["way"], say) } else { new(&dev, say) }; let _ = fs::remove_dir_all(format!("{WORK}/over"));
    match &r { Ok(_) => log("install: done"), Err(x) => log(&format!("install: {x}")) } r.map(|mut v| { v["later"] = LATER.load(std::sync::atomic::Ordering::SeqCst).into(); v })
}
fn step(say: Say, t: &str, k: f64) { say(json!({ "text": t, "part": k })); }
/// The same with a name for the {} in the words.
fn step_of(say: Say, t: &str, of: &str, k: f64) { say(json!({ "text": t, "of": of, "part": k })); }
/// What the kernel says while it writes the system: how many files, how much, and which one now.
const PROGRESS: &str = "/proc/driver/install";
fn copied(t: &str, from: f64, to: f64) -> Option<Value> {
    let two = |k: &str| -> Option<(u64, u64)> { let mut l = t.lines().find_map(|l| l.strip_prefix(k))?.split_whitespace().map(|x| x.parse().ok()); Some((l.next()??, l.next()??)) };
    let ((f, files), (n, all)) = (two("files:")?, two("bytes:")?); let now = t.lines().find_map(|l| l.strip_prefix("now:")).unwrap_or("").trim(); if all == 0 || files == 0 { return None; } let part = from + (to - from) * (n as f64 / all as f64).min(1.0);
    // (the files are there; the folders and the list of what is where come last)
    if f >= files && now.is_empty() { return Some(json!({ "text": "Writing the last data to the disk", "part": part })); } Some(json!({ "text": "Copying astraOS", "bytes": some(n, all), "files": some(f, files), "now": now, "part": part }))
}
/// A package as people know it, from the name of its file.
fn called(file: &str) -> String { let n = file.rsplit('/').next().unwrap_or(file).split('_').next().unwrap_or(file); match n { "protontnu" => "Proton".into(), "glibc-runtime" => "glibc (64-bit)".into(), "glibc-runtime-32" => "glibc (32-bit)".into(), n => n.into() } }
/// Something of all of it, never more than all.
fn some(a: u64, all: u64) -> Value { json!([a.min(all), all]) }

/// A whole disk for the system. Nothing of what was on it stays.
fn new(dev: &str, say: Say) -> Res<Value> {
    let d = disk::all().into_iter().find(|d| d["dev"] == dev).ok_or("This disk is no longer there")?; if d["ro"] == true { return Err("This disk can only be read".into()); } if d["system"] == true || d["stick"] == true { return Err("astraOS runs from this disk now: choose another one".into()); }
    let (size, ss) = (d["size"].as_u64().unwrap_or(0), d["block"].as_u64().unwrap_or(512)); if size < LEAST { return Err("This disk is too small: astraOS needs at least 20 GB".into()); }
    files()?; step(say, "Preparing the disk", 0.01); disk::free(&d)?; step(say, "Creating the partitions", 0.02);
    let f = File::options().read(true).write(true).open(dev).map_err(e("This disk cannot be opened"))?;
    let l = disks::write(&f, size, ss, &[(disks::MIB, disks::BIOS, "BIOS boot"), (1024 * disks::MIB, disks::EFI, "ESP"), (0, disks::LINUX, NAME)]).map_err(e("The disk could not be written"))?; disk::again(&f, dev, 3)?;
    let note = fill(dev, &f, &l[1], &l[2], Some(dev), say)?; step(say, "Done", 1.0); Ok(json!({ "disk": dev, "part": disk::node(dev, 3), "start": note }))
}

/// Part of a disk for the system: `way` is where nothing is ({at, size}), what
/// a part gives away ({part, bytes}), or a part whose content is not needed any
/// more ({onto}). Everything else on the disk stays as it is.
fn next_to(dev: &str, way: &Value, say: Say) -> Res<Value> {
    let get = || disk::all().into_iter().find(|d| d["dev"] == dev).ok_or("This disk is no longer there"); let d = get()?; if d["ro"] == true { return Err("This disk can only be read".into()); } if d["system"] == true || d["stick"] == true { return Err("astraOS runs from this disk now: choose another one".into()); }
    if !uefi() { return Err("This computer was started without UEFI. Choose the USB drive in UEFI mode in the startup menu of the computer.".into()); } files()?; for f in ["startup.efi", "art"] { if !Path::new(&format!("{BOOT}/{f}")).exists() { return Err(format!("This USB drive is incomplete. Create a new one. ({f})")); } }
    step(say, "Preparing the disk", 0.01); disk::free(&d)?; let ss = d["block"].as_u64().unwrap_or(512); let f = File::options().read(true).write(true).open(dev).map_err(e("This disk cannot be opened"))?; let find = |k: &str| d["parts"].as_array().into_iter().flatten().find(|p| p["dev"] == way[k] && p["num"] != 0).cloned().ok_or("This partition is no longer there"); let n = |v: &Value| v.as_u64().unwrap_or(0) / disks::MIB * disks::MIB; let small = || "There is not enough room: astraOS needs at least 20 GB".to_string();
    let (at, size) = if way["onto"].is_string() {
        let p = find("onto")?; let start = n(&p["start"]); if p["size"].as_u64().unwrap_or(0) < LEAST { return Err(small()); } disks::remove(&f, ss, p["num"].as_u64().unwrap_or(0) as u32).map_err(e("The disk could not be written"))?; disks::rooms(&f, ss).into_iter().find(|r| r.0 < start + 2 * disks::MIB && r.0 + r.1 > start).ok_or("There is no room for it")?
    } else if way["part"].is_string() {
        let p = find("part")?; let (was, give) = (p["size"].as_u64().unwrap_or(0), n(&way["bytes"])); if give < LEAST || give >= was { return Err(small()); } let keep = (was - give) / disks::MIB * disks::MIB; step(say, "Making room", 0.02); disk::size(&d, &p, keep, &mut |k| step(say, "Making room", 0.02 + k * 0.1))?;
        let end = p["start"].as_u64().unwrap_or(0) + keep; disks::rooms(&f, ss).into_iter().find(|r| r.0 >= end && r.0 < end + disks::MIB * 2).ok_or("There is no room for it")?
    } else { (n(&way["at"]), n(&way["size"])) };
    if size < LEAST { return Err(small()); } let bad = e("The disk could not be written"); let b = disks::add(&f, ss, at, 1024 * disks::MIB, disks::EFI, "ESP").map_err(&bad)?; let undo = |f: &File, l: &[u32]| for n in l { let _ = disks::remove(f, ss, *n); };
    step(say, "Creating the partitions", 0.12); let r = match disks::add(&f, ss, at + 1024 * disks::MIB, size - 1024 * disks::MIB, disks::LINUX, NAME) { Ok(r) => r, Err(x) => { undo(&f, &[b.num]); return Err(bad(x)); } };
    let done = disk::again(&f, dev, r.num).and_then(|_| disk::again(&f, dev, b.num)).and_then(|_| fill(dev, &f, &b, &r, None, say));
    // (what did not come about is taken away again: the room is there for the next try)
    let note = match done { Ok(v) => v, Err(x) => { undo(&f, &[b.num, r.num]); let _ = disk::again(&f, dev, 0); return Err(x); } }; step(say, "Done", 1.0); Ok(json!({ "disk": dev, "part": disk::node(dev, r.num), "start": note }))
}

/// Two empty parts become our startup partition and the system. `whole`: the
/// disk, when all of it is ours.
fn fill(dev: &str, f: &File, b: &disks::Part, r: &disks::Part, whole: Option<&str>, say: Say) -> Res<Value> {
    let (boot, root) = (disk::node(dev, b.num), disk::node(dev, r.num)); let id = r.uuid.to_lowercase();
    // what an installed system has otherwise than the one on the stick
    let over = format!("{WORK}/over"); let _ = fs::remove_dir_all(&over); put(&format!("{over}/etc/machine-id"), format!("{}\n", number()?).as_bytes())?; put(&format!("{over}/etc/fstab"), fstab(&id, &b.uuid.to_lowercase()).as_bytes())?; if crate::start::windows() { put(&format!("{over}/etc/adjtime"), b"0.0 0 0.0\n0\nLOCAL\n")?; } put(&format!("{over}/.whiteout"), b"/etc/machine-id\n/var/log/astra\n/var/lib/astra/device\n/run/astra-live\n")?;
    step(say, "Copying astraOS", 0.03); let all = tops().iter().map(|t| size_of(&Path::new("/").join(t))).sum::<u64>() + size_of(Path::new("/var")); let from = written(dev); let (a, o) = (std::ffi::CString::new(format!("PARTUUID={id}")).unwrap(), std::ffi::CString::new(over).unwrap());
    // (the third is a password to encrypt the disk with: without a word about it the kernel would take whatever lies in that register)
    let r = wait(move || { let r = unsafe { libc::syscall(506, a.as_ptr(), o.as_ptr(), std::ptr::null::<libc::c_char>()) }; if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) } }, || { if let Some(x) = copied(&text(PROGRESS), 0.03, 0.55) { return say(x); } let n = written(dev).saturating_sub(from); say(json!({ "text": "Copying astraOS", "bytes": some(n, all), "part": 0.03 + 0.52 * (n as f64 / all.max(1) as f64).min(1.0) })) })?;
    r.map_err(e("The system could not be copied to the disk"))?; f.sync_all().map_err(e("The disk could not be written"))?;
    let _ = label(&root, NAME); let mut h = Held(vec![]); let at = format!("{WORK}/root"); h.mount(&root, &at, &["-t", "ext4"]).map_err(e("The new system cannot be opened"))?; let _ = fs::create_dir_all(format!("{at}/boot/efi")); untried(&at); packs(&at, &mut h, say, 0.56, 0.86)?;
    step(say, "Writing the startup files", 0.88); disk::format(&boot, "fat", "ESP", (0, 0))?; start(&boot, &id, &mut h)?; if let Some(d) = whole { bios(d)?; }
    step(say, "Checking the installed files", 0.94); same(&at)?; step(say, "Writing the last data to the disk", 0.97); h.free().map_err(e("The disk could not be closed"))?; unsafe { libc::sync(); } f.sync_all().map_err(e("The disk could not be written"))?; Ok(entered(dev, b.num))
}
/// The system is whole by now: if only the choice at the start cannot be made, that is said, and no more.
fn entered(dev: &str, num: u32) -> Value { crate::start::enter(dev, num, crate::start::WAIT).unwrap_or_else(|x| { log(&format!("install: the choice at the start: {x}")); json!({ "systems": [], "listed": false }) }) }

/// The graphics driver was on trial here, where nobody logs in (gfx-driver.sh).
/// With that mark the new system would leave it off at its first start.
fn untried(at: &str) { let _ = fs::remove_dir_all(format!("{at}{}", crate::card::STATE)); }

/// The name of an ext4 file system that is not mounted.
fn label(dev: &str, name: &str) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt; let f = File::options().read(true).write(true).open(dev)?; let mut b = vec![0u8; 4096]; f.read_exact_at(&mut b, 0)?; let s = &mut b[1024..2048]; if s[0x38..0x3a] != [0x53, 0xef] { return Ok(()); }
    s[0x78..0x88].fill(0); let n = name.len().min(16); s[0x78..0x78 + n].copy_from_slice(&name.as_bytes()[..n]);
    if u32::from_le_bytes([s[0x64], s[0x65], s[0x66], s[0x67]]) & 0x400 != 0 { let c = s[..0x3fc].iter().fold(!0u32, |c, x| (0..8).fold(c ^ *x as u32, |c, _| if c & 1 != 0 { c >> 1 ^ 0x82f6_3b78 } else { c >> 1 })); s[0x3fc..].copy_from_slice(&c.to_le_bytes()); }
    f.write_all_at(&b, 0)?; f.sync_all()
}

/// The system anew, the people and what is theirs as before.
fn over(part: &str, say: Say) -> Res<Value> {
    let k = found().into_iter().find(|k| k["part"] == part).ok_or("There is no astraOS on this disk any more")?; let dev = k["disk"].as_str().unwrap_or("").to_string(); files()?; step(say, "Looking at the disk", 0.01);
    let d = disk::all().into_iter().find(|d| d["dev"] == dev.as_str()).ok_or("This disk is no longer there")?; disk::free(&d)?; let _ = sh("fsck.ext4", &["-p", part]);
    let id = d["parts"].as_array().into_iter().flatten().find(|p| p["dev"] == part).and_then(|p| p["num"].as_u64()).and_then(|n| { let f = File::open(&dev).ok()?; disks::table(&f, d["block"].as_u64().unwrap_or(512)).parts.into_iter().find(|p| p.num as u64 == n) }).map(|p| p.uuid.to_lowercase()).filter(|u| !u.is_empty()).ok_or("The partition layout of this disk is not supported")?;
    let mut h = Held(vec![]); let at = format!("{WORK}/root"); h.mount(part, &at, &["-t", "ext4"])?; let (fresh, old) = (format!("{at}/.astra-new"), format!("{at}/.astra-old"));
    // (an earlier try that was cut off: what it had put aside is put back first)
    if let Ok(l) = fs::read_dir(&old) { for f in l.flatten() { let to = Path::new(&at).join(f.file_name()); if to.symlink_metadata().is_err() { let _ = fs::rename(f.path(), to); } } } let _ = fs::remove_dir_all(&fresh); let _ = fs::remove_dir_all(&old);
    let l = tops(); let all: u64 = l.iter().map(|t| size_of(&Path::new("/").join(t))).sum(); let c = std::ffi::CString::new(at.clone()).unwrap(); let mut s: libc::statvfs = unsafe { std::mem::zeroed() }; unsafe { libc::statvfs(c.as_ptr(), &mut s); } let free = s.f_bavail as u64 * s.f_frsize as u64; if free < all / 10 * 12 + (512 << 20) { return Err(format!("Not enough room: {} GB more must be free on this disk", ((all / 10 * 12 + (512 << 20) - free) / 1_000_000_000) + 1)); }
    // what they had added, by name
    let names = |p: &str| -> Vec<String> { fs::read_dir(p).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect() }; let have = names("/var/tpkg/installed"); let mut again: Vec<String> = names(&format!("{at}/var/tpkg/installed")).into_iter().filter(|n| !have.contains(n)).collect(); again.extend(text(format!("{at}/{AGAIN}")).lines().map(String::from)); again.sort(); again.dedup();
    step(say, "Copying astraOS", 0.04); fs::create_dir_all(&fresh).map_err(e("The disk could not be written"))?; let from = used(&at); let (to, w) = (fresh.clone(), at.clone());
    let r = wait(move || { let mut a = vec!["-a".to_string()]; a.extend(l.iter().map(|t| format!("/{t}"))); a.push("/etc".into()); a.push(to); let a: Vec<&str> = a.iter().map(|s| s.as_str()).collect(); sh("cp", &a) }, || { let n = used(&w).saturating_sub(from); say(json!({ "text": "Copying astraOS", "bytes": some(n, all), "part": 0.04 + 0.5 * (n as f64 / all.max(1) as f64).min(1.0) })) })?; r.map_err(e("The system could not be copied to the disk"))?;
    step(say, "Keeping what is yours", 0.55); for n in STAYS { let (a, b) = (format!("{at}/etc/{n}"), format!("{fresh}/etc/{n}")); if Path::new(&a).symlink_metadata().is_err() { continue; } let _ = fs::remove_dir_all(&b); let _ = fs::remove_file(&b); sh("cp", &["-a", &a, &b]).map_err(e("Your settings could not be kept"))?; }
    let g = groups(&text(format!("{at}/etc/group")), &text("/etc/group")); put(&format!("{fresh}/etc/group"), g.as_bytes())?;
    // from here on it goes quickly: names are changed, nothing is copied
    unsafe { libc::sync(); } fs::create_dir_all(&old).map_err(e("The disk could not be written"))?; for n in names(&fresh) { let a = format!("{at}/{n}"); if Path::new(&a).symlink_metadata().is_ok() { fs::rename(&a, format!("{old}/{n}")).map_err(e("The disk could not be written"))?; } fs::rename(format!("{fresh}/{n}"), &a).map_err(e("The disk could not be written"))?; }
    let _ = fs::remove_dir_all(format!("{at}/var/tpkg/installed")); fs::create_dir_all(format!("{at}/var/tpkg")).map_err(e("The disk could not be written"))?; for n in names("/var/tpkg") { if n != "cache" { sh("cp", &["-a", &format!("/var/tpkg/{n}"), &format!("{at}/var/tpkg/")])?; } }
    let _ = fs::remove_dir_all(&fresh); unsafe { libc::sync(); } let _ = wait(move || fs::remove_dir_all(&old), || {});
    packs(&at, &mut h, say, 0.58, 0.86)?; again.extend(text(format!("{at}/{AGAIN}")).lines().map(String::from)); again.sort(); again.dedup(); again.retain(|n| !Path::new(&format!("{at}/var/tpkg/installed/{n}")).exists()); if !again.is_empty() { put(&format!("{at}/{AGAIN}"), (again.join("\n") + "\n").as_bytes())?; }
    step(say, "Writing the startup files", 0.88); let boot = k["boot"].as_str().unwrap_or("").to_string(); let l = d["parts"].as_array().cloned().unwrap_or_default(); if start(&boot, &id, &mut h).is_err() { while h.0.len() > 1 { let m = h.0.pop().unwrap_or_default(); let _ = sh("umount", &[&m]); } disk::format(&boot, "fat", "ESP", (0, 0))?; start(&boot, &id, &mut h)?; } if l.iter().any(|p| p["role"] == "bios") { bios(&dev)?; }
    step(say, "Checking the installed files", 0.94); same(&at)?; step(say, "Writing the last data to the disk", 0.97); h.free().map_err(e("The disk could not be closed"))?; unsafe { libc::sync(); } let num = l.iter().find(|p| p["dev"] == boot.as_str()).and_then(|p| p["num"].as_u64()).unwrap_or(0) as u32; let note = entered(&dev, num); step(say, "Done", 1.0); Ok(json!({ "disk": dev, "part": part, "start": note }))
}
/// The groups of the old system, with those the new one has besides.
fn groups(old: &str, new: &str) -> String {
    let mut v: Vec<Vec<String>> = old.lines().filter(|l| l.split(':').count() == 4).map(|l| l.split(':').map(String::from).collect()).collect();
    for l in new.lines() { let f: Vec<String> = l.split(':').map(String::from).collect(); if f.len() == 4 && !v.iter().any(|o| o[0] == f[0]) { v.push(f); } }
    v.iter().map(|f| f.join(":") + "\n").collect()
}
fn number() -> Res<String> { let mut b = [0u8; 16]; File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(e("No random numbers"))?; Ok(hex(&b)) }
fn hex(b: &[u8]) -> String { b.iter().map(|c| format!("{c:02x}")).collect() }
/// (by their numbers: another system on this disk may have parts of the same name)
fn fstab(root: &str, boot: &str) -> String { format!("PARTUUID={root} / ext4 defaults 0 1\nPARTUUID={boot} /boot/efi vfat noauto 0 2\n") }
/// Everything that makes it start is there, before anything is written. (The
/// build of the image asks for the same: image/build.py, NEEDED_FILES.)
fn files() -> Res<()> {
    let there = |f: &str| { let mut b = [0u8; 64]; let ok = File::open(f).and_then(|mut x| x.read(&mut b)).is_ok_and(|n| n > 0); if !ok { log(&format!("install: {f} is missing")); } ok };
    let mut gone: Vec<String> = ["/boot/freetnu".to_string(), format!("{BOOT}/limine.conf"), format!("{LIMINE}/{EFI}")].into_iter().filter(|f| !there(f)).collect();
    // for computers from before UEFI only
    gone.extend([format!("{LIMINE}/limine-bios.sys"), format!("{LIMINE}/limine")].into_iter().filter(|f| !there(f) && !uefi()));
    // (pictures: it starts without them too)
    for f in ["start.png", "start.splash"] { there(&format!("{BOOT}/{f}")); }
    if gone.is_empty() { Ok(()) } else { Err(format!("This USB drive is incomplete. Create a new one. ({})", gone.iter().map(|f| f.rsplit('/').next().unwrap_or(f)).collect::<Vec<_>>().join(", "))) }
}
/// Was this computer started by UEFI?
pub fn uefi() -> bool { Path::new("/sys/firmware/efi").exists() }
/// The small part of the disk from which the computer starts.
fn start(boot: &str, id: &str, h: &mut Held) -> Res<()> {
    let at = format!("{WORK}/boot"); h.mount(boot, &at, &["-t", "vfat"])?; let conf = fs::read_to_string(format!("{BOOT}/limine.conf")).map_err(e("The installation drive is incomplete"))?.replace("@ROOT@", id);
    let copy = |from: &str, to: &str| -> Res<()> { let b = fs::read(from).map_err(e("The installation drive is incomplete"))?; let to = format!("{at}/{to}"); put(&to, &b)?; if fs::read(&to).ok().as_ref() != Some(&b) { return Err("The disk could not be written".into()); } Ok(()) };
    copy("/boot/freetnu", "boot/freetnu")?; for (from, to) in [(format!("{BOOT}/start.splash"), "boot/start.splash"), (format!("{BOOT}/start.png"), "boot/limine/start.png"), (format!("{LIMINE}/limine-bios.sys"), "boot/limine/limine-bios.sys")] { if Path::new(&from).exists() { copy(&from, to)?; } } let conf = if Path::new(&format!("{BOOT}/start.splash")).exists() { conf } else { conf.lines().filter(|l| !l.contains("start.splash")).map(|l| l.to_string() + "\n").collect() }; copy(&format!("{LIMINE}/{EFI}"), &format!("EFI/BOOT/{EFI}"))?; if cfg!(target_arch = "x86_64") && Path::new(&format!("{LIMINE}/BOOTIA32.EFI")).exists() { copy(&format!("{LIMINE}/BOOTIA32.EFI"), "EFI/BOOT/BOOTIA32.EFI")?; }
    let _ = fs::remove_file(format!("{at}/boot/freetnu.old")); put(&format!("{at}/boot/limine/limine.conf"), conf.as_bytes())?; put(&format!("{at}/EFI/BOOT/limine.conf"), conf.as_bytes())?; if let Ok(f) = File::open(format!("{at}/boot/limine/limine.conf")) { let _ = f.sync_all(); } let m = h.0.pop().unwrap_or_default(); sh("umount", &[&m]).map(|_| ())
}
/// For computers from before UEFI.
fn bios(dev: &str) -> Res<()> { if cfg!(target_arch = "aarch64") { return Ok(()); } let r = sh(&format!("{LIMINE}/limine"), &["bios-install", dev]).map(|_| ()).map_err(e("The start of the disk could not be written")); if r.is_err() && uefi() { return Ok(()); } r }

/// What the stick carries beside the system: it would be too much to hold in
/// memory while it runs from there. ProtonTNU is among it. If something is wrong
/// with it the system is installed all the same, and fetches it from the network.
fn packs(at: &str, h: &mut Held, say: Say, from: f64, to: f64) -> Res<()> {
    let had = h.0.len(); let Err(x) = beside(at, h, say, from, to) else { return Ok(()) }; log(&format!("install: without what lies beside the system: {x}"));
    while h.0.len() > had { let m = h.0.pop().unwrap_or_default(); let _ = sh("umount", &[&m]); } let _ = fs::remove_dir_all(format!("{at}/var/tmp/astra")); missed(at)
}
fn missed(at: &str) -> Res<()> { LATER.store(true, std::sync::atomic::Ordering::SeqCst); put(&format!("{at}/{AGAIN}"), b"protontnu\n") }
/// The drives with a disc in them: sr0, sr1…
fn discs(dev: &str) -> Vec<std::path::PathBuf> { let mut v: Vec<_> = fs::read_dir(dev).into_iter().flatten().flatten().filter(|x| x.file_name().to_str().and_then(|n| n.strip_prefix("sr")).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))).map(|x| x.path()).collect(); v.sort(); v }
fn beside(at: &str, h: &mut Held, say: Say, from: f64, to: f64) -> Res<()> {
    // the stick is our image as it is, or a FAT one with the files of the image on it
    let mut stick = None; let side = format!("{WORK}/stick"); let mut fat = Held(vec![]); for d in disk::all().into_iter().filter(|d| d["stick"] == true) {
        if let Some(f) = d["dev"].as_str().and_then(|n| File::open(n).ok()) { if let Some(l) = disks::iso::folder(&f, "ASTRAOS", "packs") { stick = Some((Some(f), String::new(), l)); break; } }
        for p in d["parts"].as_array().into_iter().flatten().filter(|p| p["fs"] == "fat") { let dir = match p["at"].as_str().filter(|a| !a.is_empty()) { Some(a) => a.to_string(), None => { if fat.mount(p["dev"].as_str().unwrap_or(""), &side, &["-t", "vfat", "-o", "ro"]).is_err() { continue; } side.clone() } }; let l: Vec<disks::iso::Entry> = fs::read_dir(format!("{dir}/packs")).into_iter().flatten().flatten().filter_map(|x| Some(disks::iso::Entry { name: x.file_name().to_string_lossy().into(), at: 0, size: x.metadata().ok()?.len() })).collect(); if l.iter().any(|x| x.name == "list") { stick = Some((None, format!("{dir}/packs"), l)); break; } let _ = fat.free(); }
        if stick.is_some() { break; }
    }
    // or a disc in a drive (disk::all leaves those out: nothing can be installed on them)
    if stick.is_none() { stick = discs("/dev").into_iter().find_map(|n| { let f = File::open(n).ok()?; let l = disks::iso::folder(&f, "ASTRAOS", "packs")?; l.iter().any(|x| x.name == "list").then(|| (Some(f), String::new(), l)) }); }
    let Some((f, dir_, l)) = stick else { if Path::new(NET).exists() { return net(at, h, say, from, to); } log("install: the stick is not found, no packages beside"); return missed(at); }; /* (the small image on a stick: it is found, and nothing lies on it) */ let Some(list) = l.iter().find(|x| x.name == "list") else { return if Path::new(NET).exists() { net(at, h, say, from, to) } else { Ok(()) } }; let open = |x: &disks::iso::Entry| -> Res<File> { match &f { Some(f) => f.try_clone(), None => File::open(format!("{dir_}/{}", x.name)) }.map_err(e("The stick cannot be read")) }; let b = disks::at(&open(list)?, list.at, list.size as usize);
    let list: Vec<Vec<String>> = String::from_utf8_lossy(&b).lines().map(|l| l.split_whitespace().map(String::from).collect::<Vec<_>>()).filter(|l: &Vec<String>| l.len() == 3).collect(); let all: u64 = list.iter().filter_map(|x| l.iter().find(|y| y.name == x[1])).map(|x| x.size).sum(); let mut done = 0u64; let dir = format!("{at}/var/tmp/astra"); let _ = fs::remove_dir_all(&dir); fs::create_dir_all(&dir).map_err(e("The disk could not be written"))?;
    let half = from + (to - from) * 0.4; let mut names = vec![];
    for x in &list {
        let Some(y) = l.iter().find(|y| y.name == x[1]) else { return Err("This USB drive is incomplete. Create a new one.".into()) }; let to = format!("{dir}/{}", y.name); let f = open(y)?; let mut o = File::create(&to).map_err(e("The disk could not be written"))?; let mut sum = Sha256::new(); let mut p = 0;
        while p < y.size { let n = (y.size - p).min(4 << 20) as usize; let b = disks::at(&f, y.at + p, n); if b.len() < n { return Err("The USB drive could not be read completely".into()); } sum.update(&b[..n]); o.write_all(&b[..n]).map_err(e("The disk could not be written"))?; p += n as u64; done += n as u64; say(json!({ "text": "Copying {}", "of": called(&y.name), "bytes": some(p, y.size), "part": from + (half - from) * (done as f64 / all.max(1) as f64) })); }
        if hex(&sum.finalize()) != x[2] { log(&format!("install: {}: another sum", y.name)); return Err("The USB drive is damaged. Create a new one.".into()); } names.push(format!("/var/tmp/astra/{}", y.name));
    }
    add(at, h, say, half, to, all, names)
}
/// The packages in /var/tmp/astra of the new system are installed there.
fn add(at: &str, h: &mut Held, say: Say, half: f64, to: f64, all: u64, names: Vec<String>) -> Res<()> {
    let dir = format!("{at}/var/tmp/astra"); for d in ["proc", "dev", "sys"] { h.mount(&format!("/{d}"), &format!("{at}/{d}"), &["--bind"])?; }
    // (each is written down when it is there: the first that is not is the one it is at)
    let l: Vec<(String, String)> = names.iter().map(|n| (format!("{at}/var/tpkg/installed/{}", n.rsplit('/').next().unwrap_or(n).split('_').next().unwrap_or(n)), called(n))).collect(); let now = || l.iter().find(|x| !Path::new(&x.0).exists()).or(l.last()).map_or(String::new(), |x| x.1.clone());
    let (a, was) = (at.to_string(), used(at)); let r = wait(move || { let mut v = vec![a.as_str(), "tpkg", "install", "-y"]; v.extend(names.iter().map(|n| n.as_str())); sh("chroot", &v) }, || step_of(say, "Installing {}", &now(), half + (to - half) * ((used(at).saturating_sub(was)) as f64 / (all * 3).max(1) as f64).min(1.0)))?;
    for _ in 0..3 { let m = h.0.pop().unwrap_or_default(); sh("umount", &[&m])?; } let _ = fs::remove_dir_all(&dir); r.map(|_| ()).map_err(e("What games need could not be added"))
}
/// Where the packages are, and each with its file, its sum and its length. A name with a way in it is none.
fn listed(t: &str) -> Option<(String, Vec<(String, String, u64)>)> {
    let mut l = t.lines(); let url = l.next()?.trim().trim_end_matches('/').to_string(); if !url.starts_with("https://") { return None; }
    let v: Vec<_> = l.filter(|x| !x.trim().is_empty()).map(|x| { let f: Vec<&str> = x.split_whitespace().collect(); if f.len() != 4 || f[1].contains('/') || f[1].starts_with('.') || f[2].len() != 64 { return None; } Some((f[1].to_string(), f[2].to_string(), f[3].parse().ok()?)) }).collect::<Option<_>>()?; if v.is_empty() { None } else { Some((url, v)) }
}
/// What the stick would have beside the system comes from the network. The sums are in the
/// image: whoever has the server cannot give us anything else.
fn net(at: &str, h: &mut Held, say: Say, from: f64, to: f64) -> Res<()> {
    let (url, l) = listed(&text(NET)).ok_or("The installation drive is incomplete")?; let all: u64 = l.iter().map(|x| x.2).sum(); let dir = format!("{at}/var/tmp/astra"); let _ = fs::remove_dir_all(&dir); fs::create_dir_all(&dir).map_err(e("The disk could not be written"))?;
    let half = from + (to - from) * 0.7; let (mut done, mut names) = (0u64, vec![]); log(&format!("install: {} packages ({} MB) from {url}", l.len(), all / 1_000_000));
    for (name, want, size) in &l {
        let file = format!("{dir}/{name}"); let who = called(name); if done == 0 { step_of(say, "Connecting to {}", url.split('/').nth(2).unwrap_or(""), from); } bring(&format!("{url}/{name}"), &file, *size, &mut |n| if done + n > 0 { say(json!({ "text": "Downloading {}", "of": who, "part": from + (half - from) * ((done + n) as f64 / all.max(1) as f64), "load": [done + n, all] })) })?; done += size; step_of(say, "Checking {}", &who, from + (half - from) * (done as f64 / all.max(1) as f64));
        let mut f = File::open(&file).map_err(e("The disk could not be read"))?; let (mut sum, mut b) = (Sha256::new(), vec![0u8; 1 << 20]); loop { let n = f.read(&mut b).map_err(e("The disk could not be read"))?; if n == 0 { break; } sum.update(&b[..n]); }
        if hex(&sum.finalize()) != *want { return Err(format!("{name}: another sum")); } names.push(format!("/var/tmp/astra/{name}"));
    }
    let r = add(at, h, say, half, to, all, names); if r.is_ok() { log("install: the packages from the network are in"); } r
}
/// One file from the network (`load` in what is said: so many bytes of so many, for a bar of its own). It goes on where it stopped; if nothing comes three times, there is no network.
fn bring(url: &str, to: &str, size: u64, tell: &mut dyn FnMut(u64)) -> Res<()> {
    let here = || fs::metadata(to).map_or(0, |m| m.len()); let mut idle = 0;
    while here() < size {
        let was = here(); let most = size.to_string(); let mut c = Command::new("curl").args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "10", "--speed-time", "30", "--speed-limit", "1000", "--max-filesize", &most, "-C", "-", "-o", to, url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(e("A program for the installation is missing"))?;
        let end = loop { match c.try_wait() { Ok(Some(s)) => break s, Ok(None) => {} Err(x) => { let _ = c.kill(); let _ = c.wait(); return Err(x.to_string()); } } let n = here(); if n > size { let _ = c.kill(); let _ = c.wait(); return Err(format!("{url}: longer than it should be")); } tell(n); std::thread::sleep(Duration::from_millis(400)); };
        if here() > was { idle = 0; } else { idle += 1; } if here() < size { log(&format!("install: {url} stopped at {} of {size} ({end})", here())); if idle >= 3 || end.success() { return Err("The files could not be downloaded".into()); } std::thread::sleep(Duration::from_secs(3)); }
    }
    if here() == size { Ok(()) } else { Err(format!("{url}: another length")) }
}
/// Some of what matters most is read back and compared.
fn same(at: &str) -> Res<()> { for f in ["/sbin/bootd", "/System/Core/sysboard", "/System/Core/astrad", "/bin/tsh", "/etc/os-release"] { let a = fs::read(f).map_err(e("The installation drive is incomplete"))?; if fs::read(format!("{at}{f}")).ok().as_ref() != Some(&a) { log(&format!("install: {f} is different")); return Err("The written data could not be verified. The disk may be damaged.".into()); } } Ok(()) }

/// What came to the system since it was last looked at, of the packages it is made of: an update brings the new
/// versions of those that are there, but no others. What somebody has taken away stays away.
fn added(now: &str, was: Option<&str>, here: &dyn Fn(&str) -> bool) -> Vec<String> { now.split_whitespace().filter(|n| !here(n) && !was.is_some_and(|w| w.split_whitespace().any(|x| x == *n))).map(String::from).collect() }
fn missing() {
    let now = text("/usr/share/freetnu/profiles/astra.profile").lines().find_map(|l| l.strip_prefix("packages=").map(String::from)).unwrap_or_default(); let was = fs::read_to_string(MADE).ok(); if now.is_empty() || was.as_deref() == Some(now.as_str()) { return; }
    let new = added(&now, was.as_deref(), &crate::drivers::have); if !new.is_empty() {
        log(&format!("packages: to be added: {}", new.join(" "))); let list = format!("/{AGAIN}"); let mut l: Vec<String> = text(&list).lines().map(String::from).collect(); for n in new { if !l.contains(&n) { l.push(n); } } if put(&list, (l.join("\n") + "\n").as_bytes()).is_err() { return; }
    }
    let _ = put(MADE, now.as_bytes());
}

/// After installing anew what people had added comes back by itself, after an update what the new version has more.
pub fn later() {
    if crate::device::live() { return; } missing(); let list = format!("/{AGAIN}"); if !Path::new(&list).exists() { return; }
    std::thread::spawn(move || { let mut wait = 20; loop {
        std::thread::sleep(Duration::from_secs(wait)); wait = (wait * 2).min(1800); let _one = crate::work::PACKS.lock().unwrap_or_else(|e| e.into_inner()); if sh("tpkg", &["update"]).is_err() { continue; }
        let (mut left, l) = (vec![], text(&list)); for n in l.lines().filter(|n| !n.is_empty() && !n.starts_with('-')) { if sh("tpkg", &["install", "-y", n]).is_err() { left.push(n.to_string()); } } let _ = if left.is_empty() { fs::remove_file(&list) } else { fs::write(&list, left.join("\n") + "\n") }; if l.lines().any(|n| n == "usbmuxd") && !left.iter().any(|n| n == "usbmuxd") { let _ = sh("bootctl", &["restart", "usbmuxd"]); } if left.is_empty() || wait == 1800 { return; }
    } });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn what_a_version_adds() { let here = |n: &str| n == "curl"; assert_eq!(added("curl usbmuxd e2fsprogs-extra", None, &here), ["usbmuxd", "e2fsprogs-extra"]); assert_eq!(added("curl usbmuxd e2fsprogs-extra", Some("curl e2fsprogs-extra"), &here), ["usbmuxd"]); assert!(added("curl mpv", Some("curl mpv"), &here).is_empty()); }
    #[test] fn what_comes_from_the_network() {
        let s = "a".repeat(64); let l = |u: &str, f: &str| listed(&format!("{u}\nx {f} {s} 12\n")); assert_eq!(l("https://a.b/packs/", "x.tpkg"), Some(("https://a.b/packs".into(), vec![("x.tpkg".into(), s.clone(), 12)])));
        assert!(l("http://a.b", "x.tpkg").is_none() && l("https://a.b", "../x").is_none() && l("https://a.b", ".x").is_none()); assert!(listed("https://a.b\n").is_none() && listed("").is_none() && listed("https://a.b\nx y 12\n").is_none());
    }
#[test] fn what_the_kernel_says() {
        let x = copied("files: 120 4000\nbytes: 500 1000\nnow: /usr/lib/a b.so\n", 0.0, 0.5).unwrap(); assert_eq!((&x["bytes"], &x["files"], x["now"].as_str(), x["part"].as_f64()), (&json!([500, 1000]), &json!([120, 4000]), Some("/usr/lib/a b.so"), Some(0.25)));
        assert_eq!(copied("files: 9 9\nbytes: 7 7\nnow: \n", 0.0, 0.5).unwrap()["text"], "Writing the last data to the disk"); for t in ["", "files: 1\nbytes: 1 2\n", "files: 0 0\nbytes: 0 0\nnow: \n"] { assert!(copied(t, 0.0, 1.0).is_none()); }
    }
    #[test] fn drives_with_a_disc() { let d = std::env::temp_dir().join(format!("astra-discs-{}", std::process::id())); fs::create_dir_all(&d).unwrap(); for n in ["sr1", "sr0", "sr", "sda", "srx"] { fs::write(d.join(n), "").unwrap(); } assert_eq!(discs(d.to_str().unwrap()), [d.join("sr0"), d.join("sr1")]); fs::remove_dir_all(&d).unwrap(); }
    #[test] fn the_trial_stays_behind() { let at = std::env::temp_dir().join(format!("astra-untried-{}", std::process::id())); let g = at.join("var/lib/gfx"); fs::create_dir_all(&g).unwrap(); fs::write(g.join("trying"), "k").unwrap(); fs::write(at.join("var/lib/other"), "k").unwrap(); untried(at.to_str().unwrap()); assert!(!g.exists() && at.join("var/lib/other").exists()); fs::remove_dir_all(&at).unwrap(); }
        #[test] fn by_their_names() { assert_eq!(called("/var/tmp/astra/protontnu_11.19.1-r0_x86_64.tpkg"), "Proton"); assert_eq!(called("glibc-runtime-32_24.04.4-r1_x86_64.tpkg"), "glibc (32-bit)"); assert_eq!(called("curl_8_x86_64.tpkg"), "curl"); assert_eq!(some(12, 10), json!([10, 10])); }
    #[test] fn by_their_numbers() { assert!(fstab("aa-1", "bb-2").lines().any(|l| l == "PARTUUID=bb-2 /boot/efi vfat noauto 0 2")); }
    #[test] fn both_groups() { assert_eq!(groups("root:x:0:\nwheel:x:10:ada\nada:x:1000:", "root:x:0:\nwheel:x:10:\nnetdev:x:28:"), "root:x:0:\nwheel:x:10:ada\nada:x:1000:\nnetdev:x:28:\n"); }
}
