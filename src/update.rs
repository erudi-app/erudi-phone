//! Keeps the program up to date, and with it what the agents have installed. `scripts/install.sh` does the work, the
//! same way as by hand: it only accepts a program signed by Erudi, so macOS keeps the permissions.

use crate::config;
use crate::core::Core;
use crate::process;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SCRIPT: &str = include_str!("../scripts/install.sh");
const RELEASES: &str = "https://github.com/erudi-app/erudi-phone/releases";
const OURS: &str = r#"identifier "app.erudi.phone" and anchor apple generic and certificate leaf[subject.OU] = "FAF8JCAT86""#;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// A new version that has run this long is kept.
const HEALTHY: Duration = Duration::from_secs(120);
/// One that has started this often without getting there is not.
const STARTS: u32 = 4;
const DAY: Duration = Duration::from_secs(24 * 3600);

/// Written before the change, removed once the new version has proved itself.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Trial {
    from: String,
    to: String,
    starts: u32,
}

fn trial(dir: &Path) -> PathBuf {
    dir.join("update.json")
}

/// The version that had to be undone: not tried again.
fn refused(dir: &Path) -> PathBuf {
    dir.join("update-refused")
}

fn read(dir: &Path) -> Option<Trial> {
    serde_json::from_slice(&std::fs::read(trial(dir)).ok()?).ok()
}

fn newer(found: &str, current: &str) -> bool {
    let parts = |version: &str| -> Option<Vec<u64>> { version.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<_>>>().filter(|p| p.len() == 3) };
    matches!((parts(found), parts(current)), (Some(found), Some(current)) if found > current)
}

/// Only published versions count, and nothing is sent but the request itself.
fn latest() -> Result<String> {
    let answer = process::run(Command::new("/usr/bin/curl").args(["-fsS", "-m", "20", "-o", "/dev/null", "-w", "%{redirect_url}", &format!("{RELEASES}/latest")]), Duration::from_secs(30))?;
    version_in(&answer.out).with_context(|| format!("GitHub did not say which version is the latest. {}", answer.err.trim()))
}

fn version_in(address: &str) -> Option<String> {
    address.trim().rsplit_once("/tag/v").map(|(_, version)| version.to_string()).filter(|v| newer(v, "0.0.0"))
}

/// Built on this Mac: replacing it by ours would lose its permissions, and perhaps somebody's changes.
fn is_ours(program: &Path) -> bool {
    process::run(Command::new("/usr/bin/codesign").args(["--verify", "--strict", &format!("-R={OURS}")]).arg(program), Duration::from_secs(20)).is_ok_and(|o| o.ok)
}

fn install(version: &str, more: &[&str]) -> Result<String> {
    let done = process::run(Command::new("/bin/bash").args(["-c", SCRIPT, "install.sh"]).args(more)
        .env("ERUDI_PHONE_RELEASE", format!("{RELEASES}/download/v{version}")).env("ERUDI_PHONE_VERSION", version), Duration::from_secs(900))?;
    if !done.ok {
        bail!("version {version} was not installed: {}", done.err.trim());
    }
    Ok(done.out)
}

/// First thing in the service. A new version that keeps stopping is replaced by the one before.
pub fn begin() -> Result<()> {
    begin_in(&config::state_dir(), &std::env::current_exe()?.canonicalize()?, CURRENT)
}

fn begin_in(dir: &Path, program: &Path, current: &str) -> Result<()> {
    let Some(mut update) = read(dir) else { return Ok(()) };
    if update.to != current {
        return Ok(std::fs::remove_file(trial(dir))?); // somebody installed another one since
    }
    update.starts += 1;
    if update.starts <= STARTS {
        return Ok(std::fs::write(trial(dir), serde_json::to_vec(&update)?)?);
    }
    std::fs::write(refused(dir), current)?;
    std::fs::remove_file(trial(dir))?;
    std::fs::rename(program.with_extension("previous"), program).context("the version before is not there any more")?;
    bail!("version {current} does not stay up: back to {}", update.from)
}

/// Runs forever, in the service.
pub fn watch(core: &Core) {
    std::thread::sleep(HEALTHY);
    let dir = config::state_dir();
    if let Some(done) = read(&dir) {
        let _ = std::fs::remove_file(trial(&dir));
        let event = json!({"type": "updated", "from": done.from, "to": done.to, "changes": format!("{RELEASES}/tag/v{}", done.to)});
        if let Err(e) = core.report(&format!("updated:{}", done.to), event) {
            eprintln!("update: {e:#}");
        }
    }
    loop {
        if config::load().is_ok_and(|c| c.automatic_updates != Some(false))
            && let Err(e) = once(core, &dir)
        {
            eprintln!("update: {e:#}");
        }
        std::thread::sleep(DAY);
    }
}

fn once(core: &Core, dir: &Path) -> Result<()> {
    let found = latest()?;
    if !newer(&found, CURRENT) || std::fs::read_to_string(refused(dir)).is_ok_and(|v| v == found) {
        return Ok(());
    }
    if !is_ours(&std::env::current_exe()?) {
        return core.report(&format!("update:{found}"), json!({"type": "update_available", "version": found, "changes": format!("{RELEASES}/tag/v{found}"),
            "why_not_done": "this program was built on this Mac: update your copy of the repository, then run scripts/install.sh --build"}));
    }
    // Never during a call, and none can begin meanwhile.
    while !core.begin_call() {
        std::thread::sleep(Duration::from_secs(60));
    }
    std::fs::write(trial(dir), serde_json::to_vec(&Trial { from: CURRENT.into(), to: found.clone(), starts: 0 })?)?;
    if let Err(e) = install(&found, &["--files-only"]) {
        let _ = std::fs::remove_file(trial(dir));
        core.set_call(None);
        return Err(e);
    }
    eprintln!("updated to {found}, starting again");
    std::process::exit(0); // launchd starts the new one
}

/// By hand: `erudi-phone update`.
pub fn now(in_call: bool) -> Result<Value> {
    let found = latest()?;
    if !newer(&found, CURRENT) {
        return Ok(json!({"up_to_date": true, "version": CURRENT}));
    }
    if in_call {
        bail!("a call is in progress: try again afterwards");
    }
    if !is_ours(&std::env::current_exe()?.canonicalize()?) {
        bail!("version {found} is out. This program was built on this Mac: update your copy of the repository, then run scripts/install.sh --build");
    }
    install(&found, &[])?;
    Ok(json!({"updated": true, "from": CURRENT, "to": found, "changes": format!("{RELEASES}/tag/v{found}")}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_newer() {
        assert!(newer("0.10.0", "0.9.9") && newer("1.0.0", "0.99.0"));
        for not in ["0.7.0", "0.6.9", "0.7", "0.8.0-rc1", "", "latest"] {
            assert!(!newer(not, "0.7.0"), "{not}");
        }
    }

    #[test]
    fn the_version_comes_from_where_github_sends_us() {
        assert_eq!(version_in("https://github.com/erudi-app/erudi-phone/releases/tag/v0.8.1\n").as_deref(), Some("0.8.1"));
        assert_eq!(version_in("https://github.com/erudi-app/erudi-phone/releases"), None, "nothing published");
        assert_eq!(version_in("https://example.com/tag/v0.8.1;rm -rf"), None);
        assert_eq!(version_in(""), None);
    }

    #[test]
    fn the_script_accepts_the_same_signature() {
        assert!(SCRIPT.contains(OURS));
    }

    fn after_an_update() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("erudi-phone");
        std::fs::write(&program, "new").unwrap();
        std::fs::write(program.with_extension("previous"), "old").unwrap();
        std::fs::write(trial(dir.path()), serde_json::to_vec(&Trial { from: "0.7.0".into(), to: "0.8.0".into(), starts: 0 }).unwrap()).unwrap();
        (dir, program)
    }

    #[test]
    fn a_version_that_does_not_stay_up_is_undone_and_not_tried_again() {
        let (dir, program) = after_an_update();
        for _ in 0..STARTS {
            begin_in(dir.path(), &program, "0.8.0").unwrap();
            assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        }
        assert!(begin_in(dir.path(), &program, "0.8.0").is_err());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(refused(dir.path())).unwrap(), "0.8.0");
        begin_in(dir.path(), &program, "0.7.0").unwrap(); // the old one starts as if nothing had happened
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");
    }

    #[test]
    fn a_version_installed_by_hand_ends_the_trial() {
        let (dir, program) = after_an_update();
        begin_in(dir.path(), &program, "0.9.0").unwrap();
        assert_eq!(read(dir.path()), None);
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
    }
}
