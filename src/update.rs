//! Newer versions of the app: whether there is one, and putting it in the place of this one.
//!
//! GitHub is asked which version is the newest, and nothing else is sent. The new version is only
//! downloaded when the user wants it, and only used if it's exactly what was published.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;

use crate::yt::agent;

pub const PAGE: &str = "https://github.com/1clxrnce/sidetune/releases/latest";
const FILES: &str = "https://github.com/1clxrnce/sidetune/releases/download";
const ABOUT: &str = "https://api.github.com/repos/1clxrnce/sidetune/releases/tags";
/// The one for this system, and the list of what's inside the files (their SHA-256).
const FILE: &str = if cfg!(windows) { "SideTune.exe" } else { "SideTune-Mac.zip" };
const SUMS: &str = "SHA256SUMS";
const ME: &str = concat!("SideTune/", env!("CARGO_PKG_VERSION"));
/// Far more than the app will ever need.
const MOST: u64 = 100 * 1024 * 1024;

/// Told to the new version when it opens: that it's new, and that music was playing.
pub const UPDATED: &str = "--updated";
pub const GO_ON: &str = "--go-on";

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The numbers of a version such as "0.13.0", and nothing that only looks like one.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let all: Option<Vec<u32>> = version.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect();
    all?.try_into().ok()
}

/// The version in the link GitHub leads to, if it's newer than `mine`.
fn newer(link: &str, mine: &str) -> Option<String> {
    let version = link.rsplit_once("/releases/tag/v")?.1;
    (numbers(version)? > numbers(mine)?).then(|| version.to_owned())
}

/// Asks for a newer version.
pub fn look() -> Result<Option<String>> {
    // (The page of the newest version is somewhere else, and only its address matters.)
    let r = agent().get(PAGE).config().max_redirects(0).max_redirects_will_error(false).build().header("User-Agent", ME).call()?;
    let link = r.headers().get("location").and_then(|l| l.to_str().ok()).context("no newest version")?;
    Ok(newer(link, VERSION))
}

/// The SHA-256 a list of them has for a file.
fn listed(list: &str, file: &str) -> Option<String> {
    list.lines().find_map(|l| {
        let (sum, name) = l.split_once(char::is_whitespace)?;
        (name.trim_start_matches([' ', '*']).trim_end() == file && sum.len() == 64).then(|| sum.to_lowercase())
    })
}

/// What the file has to be.
fn published(version: &str) -> Result<String> {
    let list = agent().get(format!("{FILES}/v{version}/{SUMS}")).header("User-Agent", ME).call().and_then(|mut r| r.body_mut().read_to_string());
    if let Some(sum) = list.ok().and_then(|l| listed(&l, FILE)) {
        return Ok(sum);
    }
    // GitHub knows it too, but doesn't answer everyone all the time.
    let v: Value = agent().get(format!("{ABOUT}/v{version}")).header("User-Agent", ME).call()?.body_mut().read_json()?;
    let sum = v["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == FILE)).and_then(|a| a["digest"].as_str()?.strip_prefix("sha256:"));
    sum.map(str::to_lowercase).ok_or_else(|| anyhow!("no checksum"))
}

/// Downloads a version, and says now and then how much of it is there, in percent.
fn fetch(version: &str, tell: impl Fn(u32)) -> Result<Vec<u8>> {
    let sum = published(version)?;
    let r = agent().get(format!("{FILES}/v{version}/{FILE}")).config().timeout_global(Some(Duration::from_secs(900))).build().header("User-Agent", ME).call()?;
    let body = r.into_body();
    let all = body.content_length().filter(|n| *n > 0).unwrap_or(3 * 1024 * 1024);
    let mut from = body.into_with_config().limit(MOST).reader();
    let (mut file, mut piece, mut said) = (vec![], vec![0; 64 * 1024], 0);
    loop {
        let n = from.read(&mut piece)?;
        if n == 0 {
            break;
        }
        file.extend_from_slice(&piece[..n]);
        let now = (file.len() as u64 * 100 / all).min(100) as u32;
        if now != said {
            said = now;
            tell(now);
        }
    }
    ensure!(sha256(&file)? == sum, "not what was published");
    Ok(file)
}

/// Downloads a version and puts it where this one is. The next time the app opens, it's that one.
pub fn get(version: &str, tell: impl Fn(u32)) -> Result<()> {
    if let Some(why) = stuck() {
        bail!(why);
    }
    let file = fetch(version, tell)?;
    side::put(&file, version)
}

/// Why this copy can't be updated, if the user can do something about it.
pub fn stuck() -> Option<&'static str> {
    side::stuck()
}

/// What to do once the app has closed: open again, perhaps with music.
static AGAIN: Mutex<Option<bool>> = Mutex::new(None);

pub fn open_again(music: bool) {
    *AGAIN.lock().unwrap() = Some(music);
}

/// The app has closed. Opens the new version if there is one.
pub fn closed() {
    if let Some(music) = AGAIN.lock().unwrap().take() {
        let words = if music { &[UPDATED, GO_ON][..] } else { &[UPDATED] };
        _ = side::open(words);
    }
}

/// Deletes what's left of the last version, which may be closing still.
pub fn tidy() {
    std::thread::spawn(|| {
        for left in side::leftovers() {
            for _ in 0..20 {
                if !left.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                _ = if left.is_dir() { std::fs::remove_dir_all(&left) } else { std::fs::remove_file(&left) };
            }
        }
    });
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Puts `new` where `now` is, and that at `old`. If it doesn't work, everything is as before.
fn swap(new: &Path, now: &Path, old: &Path) -> Result<()> {
    std::fs::rename(now, old)?;
    if let Err(e) = std::fs::rename(new, now) {
        std::fs::rename(old, now)?;
        return Err(e.into());
    }
    Ok(())
}

#[cfg(windows)]
fn sha256(bytes: &[u8]) -> Result<String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut sum = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut sum).ok()? };
    Ok(hex(&sum))
}

#[cfg(target_os = "macos")]
fn sha256(bytes: &[u8]) -> Result<String> {
    unsafe extern "C" {
        fn CC_SHA256(data: *const std::ffi::c_void, len: u32, sum: *mut u8) -> *mut u8;
    }
    let mut sum = [0; 32];
    unsafe { CC_SHA256(bytes.as_ptr().cast(), bytes.len().try_into()?, sum.as_mut_ptr()) };
    Ok(hex(&sum))
}

/// A program that's open can't be written to, but it can get another name.
#[cfg(windows)]
mod side {
    use super::*;

    pub fn stuck() -> Option<&'static str> {
        None
    }

    fn places() -> Result<[PathBuf; 3]> {
        let exe = std::env::current_exe()?;
        Ok([exe.with_extension("new"), exe.with_extension("old"), exe])
    }

    pub fn put(file: &[u8], version: &str) -> Result<()> {
        ensure!(file.starts_with(b"MZ"), "not a program");
        let [new, old, exe] = places()?;
        std::fs::write(&new, file)?;
        _ = std::fs::remove_file(&old);
        let done = swap(&new, &exe, &old);
        _ = std::fs::remove_file(&new);
        done?;
        crate::setup::is_now(&exe, version, file.len());
        Ok(())
    }

    pub fn open(words: &[&str]) -> Result<()> {
        let [_, _, exe] = places()?;
        std::process::Command::new(&exe).args(words).current_dir(exe.parent().unwrap_or(&exe)).spawn()?;
        Ok(())
    }

    pub fn leftovers() -> Vec<PathBuf> {
        places().map_or(vec![], |[new, old, _]| vec![new, old])
    }
}

/// Here the app is a folder. The new one is unpacked beside it, looked at, and moved in.
#[cfg(target_os = "macos")]
mod side {
    use std::process::Command;

    use super::*;

    /// The app's folder, and one beside it for the update. That's on the same disk for sure.
    fn places() -> Result<(PathBuf, PathBuf)> {
        let exe = std::env::current_exe()?;
        let app = exe.ancestors().nth(3).filter(|a| a.extension().is_some_and(|e| e == "app")).context("not in an app")?;
        Ok((app.to_owned(), app.with_file_name(".SideTune-update")))
    }

    /// An app opened where it was downloaded runs from a place that can't be written to.
    pub fn stuck() -> Option<&'static str> {
        let (app, _) = places().ok()?;
        app.components().any(|c| c.as_os_str() == "AppTranslocation").then_some("Move it to Applications first")
    }

    fn run(what: &mut Command) -> Result<()> {
        let done = what.output()?;
        ensure!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        Ok(())
    }

    pub fn put(file: &[u8], _: &str) -> Result<()> {
        let (app, room) = places()?;
        _ = std::fs::remove_dir_all(&room);
        std::fs::create_dir(&room)?;
        let done = (|| {
            let zip = room.join("new.zip");
            std::fs::write(&zip, file)?;
            run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&room))?;
            let new = room.join("SideTune.app");
            run(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&new))?;
            swap(&new, &app, &room.join("old.app"))
        })();
        _ = std::fs::remove_dir_all(&room);
        done
    }

    /// The Mac opens an app only once. So something small waits until this one is gone.
    pub fn open(words: &[&str]) -> Result<()> {
        let (app, _) = places()?;
        let wait = "while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; app=$1; shift; exec /usr/bin/open \"$app\" --args \"$@\"";
        Command::new("/bin/sh").args(["-c", wait, &std::process::id().to_string()]).arg(app).args(words).spawn()?;
        Ok(())
    }

    pub fn leftovers() -> Vec<PathBuf> {
        places().map_or(vec![], |p| vec![p.1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_count() {
        let look = |v: &str| newer(&format!("https://github.com/1clxrnce/sidetune/releases/tag/v{v}"), "0.12.9");
        assert_eq!(["0.13.0", "0.12.10", "1.0.0"].map(look), ["0.13.0", "0.12.10", "1.0.0"].map(|v| Some(v.into())));
        assert_eq!(["0.12.9", "0.12.8", "0.9.99", "", "0.13", "0.13.0.1", "0.13.0-beta", "+1.0.0", "../1.0.0", "1.0.0/x"].map(look), [const { None }; 10]);
        assert_eq!(newer("https://github.com/1clxrnce/sidetune/releases", "0.1.0"), None);
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn reads_the_list_of_checksums() {
        let (a, b) = ("a".repeat(64), "B".repeat(64));
        let list = format!("{a}  SideTune.exe\n{b} *SideTune-Mac.zip\nabc  short\n");
        assert_eq!(["SideTune.exe", "SideTune-Mac.zip", "short", "Tune.exe"].map(|f| listed(&list, f)), [Some(a), Some(b.to_lowercase()), None, None]);
        // As in the standard.
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_swap_that_fails_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("sidetune-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [new, now, old] = ["new", "now", "old"].map(|n| dir.join(n));
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        std::fs::write(&now, "1").unwrap();
        assert!(swap(&new, &now, &old).is_err());
        assert_eq!([&new, &now, &old].map(|p| read(p)), [None, Some("1".into()), None]);
        std::fs::write(&new, "2").unwrap();
        swap(&new, &now, &old).unwrap();
        assert_eq!([&new, &now, &old].map(|p| read(p)), [None, Some("2".into()), Some("1".into())]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The real thing, except that nothing is put anywhere.
    #[test]
    fn downloads_what_was_published() {
        let said = std::cell::Cell::new(0);
        let file = fetch("0.12.0", |n| said.set(n)).unwrap();
        assert!(file.len() > 1_000_000 && said.get() == 100);
        assert!(look().is_ok());
        assert!(fetch("0.0.1", |_| {}).is_err());
    }
}
