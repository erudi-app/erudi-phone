//! Keeps the program up to date. `scripts/install.sh` does the work, the same way as by hand: it only accepts a program
//! signed by Erudi, so macOS keeps the permissions. The plugin is not signed: the agent updates it itself, when told.

use crate::config;
use crate::core::Core;
use crate::{process, service};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCRIPT: &str = include_str!("../scripts/install.sh");
const RELEASES: &str = "https://github.com/erudi-app/erudi-phone/releases";
const OURS: &str = r#"identifier "app.erudi.phone" and anchor apple generic and certificate leaf[subject.OU] = "FAF8JCAT86""#;
const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// A new version that has run this long is kept.
const HEALTHY: Duration = Duration::from_secs(120);
/// One that has started more often than this, for longer than that, is not: Messages can also be slow to come back.
const STARTS: u32 = 4;
const PATIENCE: f64 = 600.0;
const DAY: f64 = 24.0 * 3600.0;

/// The skill is in the program, so it is signed with it.
const SKILL: [(&str, &str); 2] = [
    ("SKILL.md", include_str!("../connectors/claude-code/skills/erudi-phone/SKILL.md")),
    ("references/setup.md", include_str!("../connectors/claude-code/skills/erudi-phone/references/setup.md")),
];

/// Written before the change, removed once the new version has proved itself.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Trial {
    from: String,
    to: String,
    starts: u32,
    first_start: f64,
}

fn trial(dir: &Path) -> PathBuf {
    dir.join("update.json")
}

/// The version that had to be undone: not tried again by itself.
fn refused(dir: &Path) -> PathBuf {
    dir.join("update-refused")
}

fn read(dir: &Path) -> Option<Trial> {
    serde_json::from_slice(&std::fs::read(trial(dir)).ok()?).ok()
}

fn seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

fn newer(found: &str, current: &str) -> bool {
    let parts = |version: &str| -> Option<Vec<u64>> { version.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<_>>>().filter(|p| p.len() == 3) };
    matches!((parts(found), parts(current)), (Some(found), Some(current)) if found > current)
}

/// Only published versions count, and nothing is sent but the request itself.
fn latest() -> Result<String> {
    let answer = process::run(Command::new("/usr/bin/curl").args(["-fsSIL", "-m", "20", "-o", "/dev/null", "-w", "%{url_effective}", &format!("{RELEASES}/latest")]), Duration::from_secs(30))?;
    version_in(&answer.out).with_context(|| format!("GitHub did not say which version is the latest. {}", answer.err.trim()))
}

fn version_in(address: &str) -> Option<String> {
    address.trim().rsplit_once("/tag/v").map(|(_, version)| version.to_string()).filter(|v| newer(v, "0.0.0"))
}

/// The one that the script replaces. A copy started from elsewhere would be updated without end.
fn place() -> PathBuf {
    config::home().join(".local/opt/erudi-phone/erudi-phone")
}

/// Why this program cannot be replaced. Built on this Mac, ours would lose its permissions, and perhaps somebody's changes.
fn obstacle() -> Option<&'static str> {
    let Ok(program) = std::env::current_exe().and_then(|p| p.canonicalize()) else { return Some("this program is not found on the disk") };
    if place().canonicalize().ok().as_ref() != Some(&program) {
        return Some("this program does not run from ~/.local/opt/erudi-phone: install it with scripts/install.sh");
    }
    let signed = process::run(Command::new("/usr/bin/codesign").args(["--verify", "--strict", &format!("-R={OURS}")]).arg(&program), Duration::from_secs(20)).is_ok_and(|o| o.ok);
    (!signed).then_some("this program was built on this Mac: update your copy of the repository, then run scripts/install.sh --build")
}

fn version_of(program: &Path) -> Option<String> {
    let said = process::run(Command::new(program).arg("--version"), Duration::from_secs(20)).ok()?;
    said.out.trim().strip_prefix("erudi-phone ").map(String::from)
}

/// Whether another version has taken the place of this one since it started.
pub fn replaced() -> bool {
    std::env::current_exe().ok().and_then(|p| version_of(&p)).is_some_and(|v| v != CURRENT)
}

/// Replaces the program, and leaves a trial behind for the next start.
fn replace(dir: &Path, program: &Path, script: &str, version: &str) -> Result<()> {
    std::fs::write(trial(dir), serde_json::to_vec(&Trial { from: CURRENT.into(), to: version.into(), starts: 0, first_start: 0.0 })?)?;
    let mut command = Command::new("/bin/bash");
    command.args(["-c", script, "install.sh", "--files-only"]).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").env("HOME", config::home())
        .env("ERUDI_PHONE_RELEASE", format!("{RELEASES}/download/v{version}")).env("ERUDI_PHONE_VERSION", version);
    let done = process::run(&mut command, Duration::from_secs(900));
    // What counts is what is on the disk, whatever the script said.
    if version_of(program).as_deref() == Some(version) {
        return Ok(());
    }
    let _ = std::fs::remove_file(trial(dir));
    bail!("version {version} was not installed: {}", done.map_or_else(|e| format!("{e:#}"), |o| o.err.trim().to_string()))
}

/// First thing in the service. A new version that keeps stopping is replaced by the one before.
pub fn begin() -> Result<()> {
    begin_in(&config::state_dir(), &place(), CURRENT, seconds())
}

/// Only an undone update stops the start: a problem with our own notes must not.
fn begin_in(dir: &Path, program: &Path, current: &str, now: f64) -> Result<()> {
    let Some(mut update) = read(dir) else { return Ok(()) };
    if update.to != current {
        let _ = std::fs::remove_file(trial(dir)); // somebody installed another one since
        return Ok(());
    }
    update.starts += 1;
    if update.starts == 1 {
        update.first_start = now;
    }
    if update.starts <= STARTS || now - update.first_start < PATIENCE {
        if let Err(e) = serde_json::to_vec(&update).map_err(anyhow::Error::from).and_then(|text| Ok(std::fs::write(trial(dir), text)?)) {
            eprintln!("update: {e:#}");
        }
        return Ok(());
    }
    if let Err(e) = std::fs::rename(program.with_extension("previous"), program) {
        eprintln!("update: the version before is not there any more: {e}");
        let _ = std::fs::remove_file(trial(dir));
        return Ok(());
    }
    let _ = std::fs::write(refused(dir), current);
    let _ = std::fs::remove_file(trial(dir));
    bail!("version {current} does not stay up: back to {}", update.from)
}

/// Codex has a copy of the skill. Only where there is one already, and never through a link: that is somebody's own copy.
fn refresh_skill(folder: &Path) {
    if folder.is_symlink() || !folder.join("SKILL.md").is_file() {
        return;
    }
    for (name, text) in SKILL {
        let path = folder.join(name);
        if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) || std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
            continue;
        }
        if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text)) {
            eprintln!("update: the skill of Codex: {e}");
        }
    }
}

/// Runs forever, in the service.
pub fn watch(core: &Core) {
    std::thread::sleep(HEALTHY);
    let dir = config::state_dir();
    let tell = |key: &str, event: Value| {
        if let Err(e) = core.report(key, event) {
            eprintln!("update: {e:#}");
        }
    };
    refresh_skill(&config::home().join(".codex/skills/erudi-phone"));
    if let Some(done) = read(&dir) {
        let _ = std::fs::remove_file(trial(&dir));
        let _ = std::fs::remove_file(refused(&dir));
        tell(&format!("updated:{}", done.to), json!({"type": "updated", "from": done.from, "to": done.to, "changes": format!("{RELEASES}/tag/v{}", done.to)}));
    }
    if let Ok(bad) = std::fs::read_to_string(refused(&dir)) {
        tell(&format!("undone:{bad}"), json!({"type": "update_undone", "version": bad, "now": CURRENT, "why": "it did not stay up: the end of ~/.local/state/erudi-phone/service.log may say more"}));
    }
    // The clock on the wall: a Mac that sleeps would otherwise count its days in weeks.
    let looked = dir.join("update-checked");
    loop {
        let last = std::fs::read_to_string(&looked).ok().and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.0);
        if (seconds() - last).abs() >= DAY && config::load().is_ok_and(|c| c.automatic_updates != Some(false)) {
            let _ = std::fs::write(&looked, seconds().to_string());
            if let Err(e) = once(core, &dir) {
                eprintln!("update: {e:#}");
            }
        }
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// No call can begin while it exists, whatever happens in between.
struct NoCall<'a>(&'a Core);

impl<'a> NoCall<'a> {
    fn new(core: &'a Core) -> Option<Self> {
        core.begin_call().then(|| Self(core)) // not then_some: one made for nothing would free the line
    }
}

impl Drop for NoCall<'_> {
    fn drop(&mut self) {
        self.0.set_call(None);
    }
}

fn once(core: &Core, dir: &Path) -> Result<()> {
    let found = latest()?;
    if !newer(&found, CURRENT) || std::fs::read_to_string(refused(dir)).is_ok_and(|v| v == found) {
        return Ok(());
    }
    if let Some(why) = obstacle() {
        return core.report(&format!("update:{found}"), json!({"type": "update_available", "version": found, "changes": format!("{RELEASES}/tag/v{found}"), "why_not_done": why}));
    }
    let _no_call = loop {
        match NoCall::new(core) {
            Some(guard) => break guard,
            None => std::thread::sleep(Duration::from_secs(60)),
        }
    };
    replace(dir, &place(), SCRIPT, &found)?;
    eprintln!("updated to {found}, starting again");
    let _no_message = core.sending(); // one that is leaving goes first
    std::process::exit(0); // launchd starts the new one
}

/// By hand: `erudi-phone update`. The same trial follows.
pub fn now() -> Result<Value> {
    let found = latest()?;
    if !newer(&found, CURRENT) {
        return Ok(json!({"up_to_date": true, "version": CURRENT}));
    }
    if let Some(why) = obstacle() {
        bail!("version {found} is out, but {why}");
    }
    let busy = || if service::in_call() { bail!("a call is in progress: try again afterwards") } else { Ok(()) };
    busy()?;
    replace(&config::state_dir(), &place(), SCRIPT, &found)?;
    busy().with_context(|| format!("version {found} is in place, but not started yet: run erudi-phone install after the call"))?;
    let started = service::install(None, None)?;
    Ok(json!({"updated": started["running"], "from": CURRENT, "to": found, "why": started["why"], "changes": format!("{RELEASES}/tag/v{found}"),
        "next": "in Claude Code: claude plugin marketplace update erudi && claude plugin update erudi-phone@erudi, then /reload-plugins"}))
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
        std::fs::write(trial(dir.path()), serde_json::to_vec(&Trial { from: "0.7.0".into(), to: "0.8.0".into(), starts: 0, first_start: 0.0 }).unwrap()).unwrap();
        (dir, program)
    }

    #[test]
    fn a_version_that_does_not_stay_up_is_undone_and_not_tried_again() {
        let (dir, program) = after_an_update();
        let kept = || std::fs::read_to_string(&program).unwrap();
        // Messages can be slow to come back: many starts in a few minutes are no proof.
        for n in 0..40 {
            begin_in(dir.path(), &program, "0.8.0", 1000.0 + 10.0 * f64::from(n)).unwrap();
            assert_eq!(kept(), "new");
        }
        assert!(begin_in(dir.path(), &program, "0.8.0", 1000.0 + PATIENCE).is_err());
        assert_eq!(kept(), "old");
        assert_eq!(std::fs::read_to_string(refused(dir.path())).unwrap(), "0.8.0");
        begin_in(dir.path(), &program, "0.7.0", 2000.0).unwrap(); // the old one starts as if nothing had happened
        assert_eq!(kept(), "old");
    }

    #[test]
    fn a_few_starts_over_a_long_time_prove_nothing_either() {
        let (dir, program) = after_an_update();
        for n in 0..STARTS {
            begin_in(dir.path(), &program, "0.8.0", 1000.0 + 5000.0 * f64::from(n)).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
    }

    #[test]
    fn without_a_version_before_the_new_one_goes_on() {
        let (dir, program) = after_an_update();
        std::fs::remove_file(program.with_extension("previous")).unwrap();
        for n in 0..8 {
            begin_in(dir.path(), &program, "0.8.0", 1000.0 * f64::from(n)).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
    }

    #[test]
    fn a_version_installed_by_hand_ends_the_trial() {
        let (dir, program) = after_an_update();
        begin_in(dir.path(), &program, "0.9.0", 1000.0).unwrap();
        assert_eq!(read(dir.path()), None);
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
    }

    #[test]
    fn the_whole_skill_is_in_the_program_and_goes_only_where_there_was_one() {
        fn files(folder: &Path) -> usize {
            std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).map(|p| if p.is_dir() { files(&p) } else { 1 }).sum()
        }
        assert_eq!(files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("connectors/claude-code/skills/erudi-phone")), SKILL.len());
        let dir = tempfile::tempdir().unwrap();
        refresh_skill(dir.path());
        assert_eq!(files(dir.path()), 0);
        std::fs::write(dir.path().join("SKILL.md"), "old").unwrap();
        refresh_skill(dir.path());
        assert_eq!(std::fs::read_to_string(dir.path().join("references/setup.md")).unwrap(), SKILL[1].1);
        let (own, links) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(own.path().join("SKILL.md"), "being edited").unwrap();
        std::os::unix::fs::symlink(own.path(), links.path().join("skill")).unwrap();
        refresh_skill(&links.path().join("skill"));
        assert_eq!(std::fs::read_to_string(own.path().join("SKILL.md")).unwrap(), "being edited");
    }

    #[test]
    fn the_disk_says_whether_it_was_replaced_not_the_script() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("erudi-phone");
        let put = |version: &str| format!("printf '#!/bin/sh\\necho erudi-phone {version}\\n' > '{0}'; chmod +x '{0}'", program.display());
        // Done, then something went wrong: the trial stays, or nothing could undo it.
        replace(dir.path(), &program, &format!("{}; exit 1", put("0.8.0")), "0.8.0").unwrap();
        assert_eq!(read(dir.path()).unwrap().to, "0.8.0");
        // Not done, whatever the script claims: there is nothing to undo.
        let error = replace(dir.path(), &program, "echo no network >&2; exit 0", "0.9.0").unwrap_err();
        assert!(format!("{error:#}").contains("no network"));
        assert_eq!(read(dir.path()), None);
        // What the script gets: where to look, and nothing of our own environment.
        let seen = dir.path().join("seen");
        let _ = replace(dir.path(), &program, &format!("env > '{}'", seen.display()), "0.9.0");
        let seen = std::fs::read_to_string(seen).unwrap();
        assert!(seen.contains("releases/download/v0.9.0\n") && seen.contains("ERUDI_PHONE_VERSION=0.9.0") && !seen.contains("CARGO"), "{seen}");
    }

    #[test]
    fn calls_are_possible_again_after_an_update_that_failed() {
        let (_world, core) = crate::core::tests::start();
        let guard = NoCall::new(&core).unwrap();
        assert!(NoCall::new(&core).is_none() && !core.begin_call(), "none can begin meanwhile");
        assert_eq!(core.status().unwrap()["in_call"], true);
        drop(guard);
        assert!(core.begin_call());
    }
}
