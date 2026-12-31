//! Keeps the Claude Code session that receives the messages open, and reopens the others after a restart of the Mac.
//! Only with `keep_session` in the settings, and once a session with that name has been open: it says in which folder.

use crate::config::{self, Config};
use crate::process;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Between two attempts. Three in a row that lead nowhere mean that somebody has to look: then once an hour.
const PAUSE: f64 = 180.0;
const LONG_PAUSE: f64 = 3600.0;
/// Sessions seen this close to the last look were open when the Mac stopped, which can take a few minutes.
const RECENT: f64 = 300.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Session {
    id: String,
    name: String,
    folder: PathBuf,
}

/// What we remember from one look to the next.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    boot: String,
    looked: f64,
    kept: Option<Session>,
    seen: Vec<(f64, Session)>,
    tries: u32,
    tried: f64,
}

impl Memory {
    /// What to open now.
    fn look(&mut self, name: &str, others: bool, live: &[Session], boot: &str, now: f64) -> Vec<Session> {
        let restarted = !self.boot.is_empty() && self.boot != boot;
        let is_live = |s: &Session| live.iter().any(|l| l.id == s.id);
        let mut open = vec![];
        if let Some(session) = live.iter().find(|s| s.name == name) {
            self.kept = Some(session.clone());
            if now - self.tried > LONG_PAUSE {
                self.tries = 0;
            }
        // Renamed by its owner: it is still there, a second copy would only get in its way.
        } else if let Some(kept) = self.kept.as_ref().filter(|kept| !is_live(kept))
            && (restarted || now - self.tried > if self.tries < 3 { PAUSE } else { LONG_PAUSE })
        {
            open.push(kept.clone());
            (self.tries, self.tried) = (if restarted { 1 } else { self.tries + 1 }, now);
        }
        if restarted && others {
            let kept = self.kept.as_ref().map(|k| k.id.clone());
            open.extend(self.seen.iter().filter(|(at, s)| self.looked - at <= RECENT && !is_live(s) && Some(&s.id) != kept.as_ref()).map(|(_, s)| s.clone()));
        }
        self.seen.retain(|(at, s)| !restarted && now - at <= RECENT && !is_live(s));
        self.seen.extend(live.iter().map(|s| (now, s.clone())));
        (self.boot, self.looked) = (boot.into(), now);
        open
    }
}

/// The sessions open in a terminal. Their files can outlive them, and the number of a process is used again.
fn live(folder: &Path, is_claude: impl Fn(u64) -> bool) -> Vec<Session> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path());
    files.filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(|path| {
        let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let text = |key: &str| file[key].as_str().map(String::from);
        (file["kind"] == "interactive" && is_claude(file["pid"].as_u64()?))
            .then_some(Session { id: text("sessionId")?, name: text("name").unwrap_or_default(), folder: text("cwd")?.into() })
    }).collect()
}

fn output(program: &str, args: &[&str]) -> String {
    process::run(Command::new(program).args(args), Duration::from_secs(10)).map(|o| o.out).unwrap_or_default()
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// What Terminal runs. A resumed conversation keeps the instructions it started with, so its role is given as a message.
fn script(session: &Session, resume: bool, name: Option<&str>, role: Option<&Path>) -> String {
    let mut line = String::from("exec claude");
    if resume {
        line += &format!(" --resume {}", quote(&session.id));
    }
    if let Some(name) = name {
        line += &format!(" --name {}", quote(name));
    }
    if let Some(role) = role {
        line += &format!(" {}", quote(&format!("Erudi Phone has just opened this session. Read {}: it is your role, agreed with your user. \
            Set up again what it says to do at the start. Do not write to your user about this.", role.display())));
    }
    format!("#!/bin/zsh\nexport PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"\ncd {} && {line}\n", quote(&session.folder.to_string_lossy()))
}

/// Terminal opens the script, so the session has the permissions of Terminal and not ours.
fn open(session: &Session, name: Option<&str>, role: Option<&Path>) -> Result<()> {
    let known = |id: &str| std::fs::read_dir(config::home().join(".claude/projects")).into_iter().flatten().flatten()
        .any(|folder| folder.path().join(format!("{id}.jsonl")).exists());
    let folder = config::state_dir().join("sessions");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{}.command", session.id));
    std::fs::write(&path, script(session, known(&session.id), name, role))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    let opened = process::run(Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&path), Duration::from_secs(20))?;
    anyhow::ensure!(opened.ok, "Terminal did not open: {}", opened.err.trim());
    Ok(())
}

fn once(name: &str, config: &Config) -> Result<()> {
    // Without a network, a session opens on an error. This only reads the state of this Mac, and sends nothing.
    if !output("/usr/sbin/scutil", &["-r", "0.0.0.0"]).starts_with("Reachable") {
        return Ok(());
    }
    let boot = output("/usr/sbin/sysctl", &["-n", "kern.bootsessionuuid"]).trim().to_string();
    anyhow::ensure!(!boot.is_empty(), "macOS did not say when it started");
    let path = config::state_dir().join("sessions.json");
    let mut memory: Memory = std::fs::read(&path).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
    let live = live(&config::home().join(".claude/sessions"), |pid| output("/bin/ps", &["-o", "command=", "-p", &pid.to_string()]).contains("claude"));
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
    let to_open = memory.look(name, config.reopen_others, &live, &boot, now);
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_vec_pretty(&memory)?)?;
    std::fs::rename(&new, &path).context("cannot save the list of sessions")?; // before opening: at worst one is missing, never two
    for session in to_open {
        let kept = memory.kept.as_ref().is_some_and(|k| k.id == session.id);
        let role = config.session_role.as_deref().filter(|role| kept && role.exists());
        eprintln!("opening {}", if kept { "the kept session" } else { "a session from before the restart" });
        open(&session, kept.then_some(name), role)?;
    }
    Ok(())
}

/// Runs forever, in the service.
pub fn watch(config: &Config) {
    let Some(name) = &config.keep_session else { return };
    if let Some(role) = config.session_role.as_ref().filter(|role| !role.exists()) {
        eprintln!("sessions: there is no {}, write its whole path in `session_role`", role.display());
    }
    loop {
        if let Err(e) = once(name, config) {
            eprintln!("sessions: {e:#}");
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, name: &str) -> Session {
        Session { id: id.into(), name: name.into(), folder: "/work".into() }
    }

    #[test]
    fn a_closed_session_comes_back_with_its_conversation() {
        let (mut memory, main) = (Memory::default(), session("A", "main"));
        assert_eq!(memory.look("main", true, std::slice::from_ref(&main), "b1", 1000.0), []);
        assert_eq!(memory.look("main", true, &[], "b1", 1060.0), std::slice::from_ref(&main));
        assert_eq!(memory.look("main", true, &[], "b1", 1120.0), [], "it needs time to start");
        assert_eq!(memory.look("main", true, &[main], "b1", 1180.0), []);
    }

    #[test]
    fn nothing_opens_before_the_first_one() {
        assert_eq!(Memory::default().look("main", false, &[session("B", "other")], "b1", 1000.0), []);
    }

    #[test]
    fn a_renamed_session_is_not_opened_twice() {
        let mut memory = Memory::default();
        memory.look("main", false, &[session("A", "main")], "b1", 1000.0);
        assert_eq!(memory.look("main", false, &[session("A", "Bob")], "b1", 5000.0), []);
    }

    #[test]
    fn windows_do_not_pile_up() {
        let mut memory = Memory { kept: Some(session("A", "main")), ..Memory::default() };
        let opened = (0..120).filter(|minute| !memory.look("main", false, &[], "b1", 10_000.0 + 60.0 * f64::from(*minute)).is_empty()).count();
        assert_eq!(opened, 4, "three tries, then one an hour");
        // One that opens and dies at once is no better.
        let (mut memory, main) = (Memory::default(), session("A", "main"));
        let opened = (0..120).filter(|minute| {
            let live = if minute % 5 == 1 { vec![main.clone()] } else { vec![] };
            !memory.look("main", false, &live, "b1", 10_000.0 + 60.0 * f64::from(*minute)).is_empty()
        }).count();
        assert!(opened <= 5, "{opened}");
    }

    #[test]
    fn after_a_restart_the_others_come_back_once() {
        let (main, a, b) = (session("A", "main"), session("B", "shop"), session("C", "old"));
        let start = |others| {
            let mut memory = Memory::default();
            memory.look("main", others, &[main.clone(), a.clone(), b.clone()], "b1", 1000.0);
            memory.look("main", others, &[main.clone(), a.clone()], "b1", 1400.0);
            memory.look("main", others, std::slice::from_ref(&a), "b1", 1430.0); // the Mac is shutting down
            memory
        };
        let mut memory = start(true);
        assert_eq!(memory.look("main", true, &[], "b2", 9000.0), [main.clone(), a.clone()], "not the one closed long before");
        assert_eq!(memory.look("main", true, std::slice::from_ref(&main), "b2", 9060.0), []);
        assert_eq!(start(false).look("main", false, &[], "b2", 9000.0), [main], "only if asked for");
    }

    #[test]
    fn finds_the_open_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("1.json", r#"{"pid":1,"sessionId":"A","name":"main","cwd":"/work","kind":"interactive"}"#);
        write("2.json", r#"{"pid":2,"sessionId":"B","cwd":"/work","kind":"interactive"}"#); // its process is gone
        write("3.json", r#"{"pid":1,"sessionId":"C","cwd":"/work","kind":"print"}"#);
        write("4.json", "half a fi");
        write("1.key", "secret");
        assert_eq!(live(dir.path(), |pid| pid == 1), [session("A", "main")]);
        assert_eq!(live(&dir.path().join("none"), |_| true), []);
    }

    /// ERUDI_PHONE_STATE_DIR=<empty folder> KEEP=<name> ROLE=<file> cargo test opens_a_real_one -- --ignored
    #[test]
    #[ignore]
    fn opens_a_real_one() {
        let (name, role) = (std::env::var("KEEP").unwrap(), std::env::var_os("ROLE").map(PathBuf::from));
        once(&name, &Config { session_role: role, ..Config::default() }).unwrap();
        println!("{}", std::fs::read_to_string(config::state_dir().join("sessions.json")).unwrap());
    }

    #[test]
    fn the_script_survives_odd_names() {
        let odd = Session { folder: "/it's $HOME".into(), ..session("A", "") };
        let text = script(&odd, true, Some("my main"), Some(Path::new("/role.md")));
        assert!(text.contains(r"cd '/it'\''s $HOME' && exec claude --resume 'A' --name 'my main' 'Erudi Phone has just opened"), "{text}");
        assert!(text.contains("Read /role.md:"));
        let empty = script(&session("A", "main"), false, Some("main"), None); // it was closed before anything was said
        assert!(empty.ends_with("cd '/work' && exec claude --name 'main'\n"), "{empty}");
    }
}
