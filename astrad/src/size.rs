//! The size of the picture on a computer whose graphics card has no driver here:
//! the boot loader sets it before the system starts, and nobody can change it
//! afterwards. So it is written into the settings of the boot loader.
use crate::install::{e, put, Held, Res, WORK};
use std::fs;

const CONF: [&str; 2] = ["boot/limine/limine.conf", "EFI/BOOT/limine.conf"];
/// The settings with this size for every system in them; None: the boot loader chooses.
fn with(conf: &str, size: Option<(u64, u64)>) -> String {
    let mut o = String::new(); for l in conf.lines().filter(|l| !l.trim_start().starts_with("resolution:")) { o += l; o.push('\n'); if let Some((w, h)) = size.filter(|_| l.trim() == "protocol: limine") { o += &format!("    resolution: {w}x{h}\n"); } } o
}
/// For the next start. If the screen does not have this size, the boot loader takes another one.
pub fn want(w: u64, h: u64) -> Res<()> {
    let size = match (w, h) { (0, 0) => None, (640..=7680, 480..=4320) => Some((w, h)), _ => return Err("This is not a size of a screen".into()) }; if crate::device::live() { return Err("not now".into()); }
    let id = fs::read_to_string("/etc/fstab").unwrap_or_default().lines().find(|l| l.split_whitespace().nth(1) == Some("/boot/efi")).and_then(|l| l.split_whitespace().next()?.strip_prefix("PARTUUID=").map(String::from)).ok_or("The startup partition was not found")?;
    let all = crate::disk::all(); let part = all.iter().flat_map(|d| d["parts"].as_array().into_iter().flatten()).find(|p| p["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(&id))).ok_or("The startup partition was not found")?;
    let mut held = Held::new(); let at = match part["at"].as_str().filter(|a| !a.is_empty()) { Some(a) => a.to_string(), None => { let a = format!("{WORK}/size"); held.mount(part["dev"].as_str().unwrap_or(""), &a, &["-t", "vfat"])?; a } };
    for c in CONF { let f = format!("{at}/{c}"); let Ok(was) = fs::read_to_string(&f) else { continue }; let new = with(&was, size); if new == was { continue; }
        // (beside it first: a computer that goes off now still has one that is whole)
        let part = format!("{f}.new"); put(&part, new.as_bytes())?; fs::File::open(&part).and_then(|x| x.sync_all()).map_err(e("The disk could not be written"))?; fs::rename(&part, &f).map_err(e("The disk could not be written"))?; }
    held.free()?; unsafe { libc::sync(); } crate::log(&format!("screen: {w} x {h} from the next start on")); Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn every_system_gets_it_once() {
        let c = "timeout: 0\n\n/astraOS\n    protocol: limine\n    path: boot():/boot/freetnu\n\n/astraOS (previous kernel)\n    protocol: limine\n    path: boot():/boot/freetnu.old\n"; let a = with(c, Some((1920, 1080)));
        assert_eq!(a.matches("    protocol: limine\n    resolution: 1920x1080\n").count(), 2); let b = with(&a, Some((1280, 800))); assert!(b.matches("resolution:").count() == 2 && !b.contains("1920")); assert_eq!(with(&b, None), c);
        assert!(want(1, 1).is_err() && want(1920, 0).is_err());
    }
}
