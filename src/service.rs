//! The background service: the only process that touches Messages. Other commands talk to it over a socket.

use crate::config::{self, Config};
use crate::core::{self, Core, Host, Refused};
use crate::imessage::{Messages, Phone};
use crate::conversation::{Conversation, FromAgent};
use crate::prompt::Prompter;
use crate::speaker::Player;
use crate::tools::CallTools;
use crate::{call, check, process};
use anyhow::{Context, Result, anyhow, bail};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Send { text: String, topic: Option<i64>, reply: bool },
    Listen,
    Seen { event: i64 },
    Status,
    Close { topic: i64 },
    Call { opening: String },
    Hangup,
    Speak,
    Check,
    Reopen { topic: i64 },
}

struct Mac {
    gate: Option<Vec<String>>,
}

impl Host for Mac {
    fn now(&self) -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
    }
    fn sleep(&self, time: Duration) {
        std::thread::sleep(time);
    }
    fn may_send(&self) -> bool {
        let Some([program, args @ ..]) = self.gate.as_deref() else { return true };
        // Any doubt means no: a failure, a freeze, or no answer at all.
        process::run(Command::new(program).args(args), Duration::from_secs(10))
            .is_ok_and(|o| o.ok && !o.out.trim().is_empty() && !o.out.contains("OFF"))
    }
    fn open_messages(&self) {
        let limit = Duration::from_secs(10);
        if !process::run(Command::new("/usr/bin/pgrep").args(["-x", "Messages"]), limit).is_ok_and(|o| o.ok) {
            let _ = process::run(Command::new("/usr/bin/open").args(["-g", "-j", "-a", "Messages"]), limit);
            std::thread::sleep(Duration::from_secs(8));
        }
    }
}

/// Phones the owner. Returns once they have answered; the conversation then goes on in the background.
fn place_call(core: &Arc<Core>, opening: String) -> Result<()> {
    if !core.may_send() {
        bail!("sending is switched off: nobody was called");
    }
    let config = config::load()?;
    let owner = config.owner.clone().context("the owner is unknown")?;
    converse(core, &config, opening, "agent", || call::ring(&owner))
}

/// Picks up when the owner calls. They chose to call, so this works even when sending is switched off.
fn answer_calls(core: &Arc<Core>) {
    loop {
        if config::load().is_ok_and(|c| c.answer_calls_from.is_some()) {
            call::show_buttons();
        }
        let owner = call::wait_for_owner(|| config::load().ok().and_then(|c| c.answer_calls_from));
        if let Err(e) = config::load().and_then(|config| converse(core, &config, config.greeting.clone().unwrap_or_default(), "owner", || call::pick_up(&owner))) {
            eprintln!("answering: {e:#}");
            std::thread::sleep(Duration::from_secs(3));
        }
    }
}

/// Frees the line, whatever happens.
struct InCall(Arc<Core>);

impl Drop for InCall {
    fn drop(&mut self) {
        if self.0.call().is_none() {
            self.0.say_live(json!({"call": "ended"})); // it never began
        }
        self.0.set_call(None);
    }
}

/// Three seconds of sound.
const RECENT: usize = 3 * crate::ear::RATE;

/// How long the agent's side may be away during a call.
const AWAY: Duration = Duration::from_secs(25);

/// A call from beginning to end; returns once it is connected.
fn converse(core: &Arc<Core>, config: &Config, opening: String, by: &str, connect: impl FnOnce() -> Result<()>) -> Result<()> {
    if !core.has_listener() {
        bail!("no agent is listening: nobody would answer");
    }
    if !core.begin_call() {
        bail!("a call is already in progress");
    }
    let in_call = InCall(core.clone());
    // Another model has to read the whole conversation once: that must not happen while the owner is waiting.
    core.say_live(json!({"call": "preparing", "model": config.call_model}));
    if by == "agent" && config.call_model.is_some() {
        core.wait_for_agent(Duration::from_secs(45));
    }
    let player = Arc::new(Player::default());
    let (tools, line) = if by == "owner" {
        // They are waiting: pick up first. What they say meanwhile is kept by the line.
        let c = config.clone();
        let tools = std::thread::spawn(move || CallTools::new(&c));
        connect()?;
        let ready = call::Line::open(player.clone()).and_then(|line| Ok((Arc::new(tools.join().map_err(|_| anyhow!("no voice"))??), line)));
        ready.inspect_err(|_| {
            call::hang_up();
        })?
    } else {
        // They must not wait after "hello": everything is ready before it rings.
        let tools = Arc::new(CallTools::new(config)?);
        tools.prepare(&opening);
        let mut line = call::Line::open(player.clone())?;
        connect()?;
        // Their "hello" may already be there: the banner is a little late. What is older is ringing.
        let mut recent = VecDeque::new();
        while let Ok(sound) = line.heard.try_recv() {
            recent.push_back(sound);
            while recent.iter().map(Vec::len).sum::<usize>() > RECENT {
                recent.pop_front();
            }
        }
        line.early = recent.into();
        (tools, line)
    };
    if by == "owner" {
        tools.prepare(&opening);
    }
    let c = core.clone();
    let talk = Conversation::start(player, tools.clone(), opening, config.fillers.clone(), config.away_words.clone(), Box::new(move |words| c.say_live(json!({"call": "said", "words": words}))));
    if by == "agent" {
        talk.may_reach_a_machine();
    }
    core.set_call(Some(talk.clone()));
    core.say_live(json!({"call": "started", "by": by, "answer_in": config.answer_in, "model": config.call_model}));
    let lost = config.lost_agent.clone().unwrap_or_else(|| "I have lost the connection with the agent. I am hanging up, please send a message.".into());
    let (core, by) = (core.clone(), by.to_string());
    std::thread::spawn(move || {
        let call::Line { heard, early, .. } = &line;
        let over = Arc::new(AtomicBool::new(false));
        let (o, t, c) = (over.clone(), talk.clone(), core.clone());
        std::thread::spawn(move || {
            let mut present = Instant::now();
            call::wait_for_end(|| {
                if c.has_listener() {
                    present = Instant::now();
                }
                present.elapsed() > AWAY || t.left_alone()
            });
            if present.elapsed() > AWAY {
                t.announce(&lost);
                t.goodbye(Duration::from_secs(1));
            }
            o.store(true, Ordering::SeqCst);
        });
        talk.listen(early, heard, || over.load(Ordering::SeqCst) || talk.reached_voicemail());
        let hung_up = call::hang_up();
        if !hung_up {
            eprintln!("the call could not be hung up");
        }
        core.say_live(json!({"call": "ended"}));
        drop(in_call);
        let at = core::iso(Mac { gate: None }.now());
        if let Err(e) = core.report(&format!("call:{at}"), json!({"type": "call_ended", "called_by": by, "ended_at": at, "cost_usd": tools.cost(), "voice_trouble": tools.trouble(), "voicemail": talk.reached_voicemail(), "still_connected": !hung_up, "transcript": talk.transcript()})) {
            eprintln!("end of call: {e:#}");
        }
    });
    Ok(())
}

/// The agent's words, line by line, while they are being written.
fn relay(core: &Core, lines: impl BufRead) {
    for line in lines.lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        if value["ready"] == true {
            core.agent_ready();
        }
        let Some(talk) = core.call().filter(|_| value["answer"].is_u64()) else { continue };
        let answer = value["answer"].as_u64().unwrap_or_default();
        talk.from_agent(match value["text"].as_str() {
            Some(text) => FromAgent::Text { answer, text: text.into() },
            None if value["done"] == true => FromAgent::Done { answer },
            None => FromAgent::Step { answer },
        });
    }
}

fn database() -> PathBuf {
    config::home().join("Library/Messages/chat.db")
}

/// Runs forever, under launchd.
pub fn run() -> Result<()> {
    crate::update::begin()?;
    let mut config = config::load()?;
    let dir = config::state_dir();
    std::fs::create_dir_all(&dir)?;
    if UnixStream::connect(config::socket_path()).is_ok() {
        bail!("another erudi-phone service is already running");
    }
    crate::voice::clean_up(&config); // left behind if the service died while transcribing
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    if config.chat_id == 0 {
        let owner = config.owner.as_deref().context("the owner is unknown: erudi-phone install --owner <phone number or address>")?;
        config.chat_id = Messages::new(database(), 0).conversation_with(owner)?;
    }
    let chat_id = config.chat_id;
    let phone = || Messages::new(database(), chat_id);
    // Without access there is nothing to serve: launchd tries again later.
    let chat = phone().chat()?;
    let start = phone().newest()?;
    if config.owner.is_none() || config.account.is_none() {
        (config.owner, config.account) = (Some(chat.sender.clone()), Some(chat.account.clone()));
        config::save(&config)?;
    }
    let ours = (config.owner.clone().unwrap_or_default(), config.account.clone().unwrap_or_default());
    let host = Mac { gate: config.gate.clone() };
    let reminder = config.reminder.clone().unwrap_or_else(|| "Reminder, still waiting for your answer:".into());
    let db = Connection::open(dir.join("erudi-phone.db"))?;
    let core = Arc::new(Core::new(db, Box::new(phone()), Box::new(host), ours.clone(), reminder, start)?);
    if ours != (chat.sender, chat.account.clone()) {
        core.report(&format!("addresses:{}", chat.account), json!({"type": "addresses_changed"}))?;
    }

    let c = core.clone();
    std::thread::spawn(move || watch(&c));
    let c = core.clone();
    std::thread::spawn(move || answer_calls(&c));
    let c = core.clone();
    std::thread::spawn(move || check::watch(&c));
    let c = core.clone();
    std::thread::spawn(move || crate::update::watch(&c));
    let c = core.clone();
    std::thread::spawn(move || loop {
        if let Err(e) = c.remind() {
            eprintln!("reminder: {e:#}");
        }
        std::thread::sleep(Duration::from_secs(60));
        c.keep_messages_open();
    });
    let c = core.clone();
    std::thread::spawn(move || crate::voice::run(&c, &config));
    serve(core, &config::socket_path())
}

/// Woken by the kernel whenever Messages writes. The timeout only covers a lost notification.
fn watch(core: &Core) {
    loop {
        let files: Vec<_> = ["chat.db", "chat.db-wal"].iter().filter_map(|n| std::fs::File::open(database().with_file_name(n)).ok()).collect();
        let queue = unsafe { libc::kqueue() };
        let changes: Vec<_> = files.iter().map(|f| {
            kevent(f.as_raw_fd() as usize, libc::EVFILT_VNODE, libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_DELETE | libc::NOTE_RENAME)
        }).collect();
        wait(queue, &changes, Duration::ZERO); // registered before reading, so nothing falls in between
        if let Err(e) = core.ingest() {
            eprintln!("receiving: {e:#}");
        }
        wait(queue, &[], Duration::from_secs(15));
        unsafe { libc::close(queue) };
        std::thread::sleep(Duration::from_millis(100)); // Messages writes in bursts
    }
}

fn kevent(ident: usize, filter: i16, fflags: u32) -> libc::kevent {
    libc::kevent { ident, filter, flags: libc::EV_ADD | libc::EV_CLEAR, fflags, data: 0, udata: std::ptr::null_mut() }
}

fn wait(queue: i32, changes: &[libc::kevent], timeout: Duration) -> bool {
    let time = libc::timespec { tv_sec: timeout.as_secs() as _, tv_nsec: 0 };
    let mut event = kevent(0, 0, 0);
    let room = if timeout.is_zero() { 0 } else { 1 };
    unsafe { libc::kevent(queue, changes.as_ptr(), changes.len() as i32, &mut event, room, &time) > 0 }
}

fn serve(core: Arc<Core>, path: &Path) -> Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path).with_context(|| format!("cannot create {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    for stream in listener.incoming().flatten() {
        let core = core.clone();
        std::thread::spawn(move || {
            if let Err(e) = answer(&core, stream) {
                eprintln!("client: {e:#}");
            }
        });
    }
    Ok(())
}

fn answer(core: &Arc<Core>, stream: UnixStream) -> Result<()> {
    let mut line = String::new();
    let mut input = BufReader::new(stream.try_clone()?);
    (&mut input).take(1 << 20).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let out = Arc::new(Mutex::new(stream.try_clone()?));
    out.lock().unwrap().set_write_timeout(Some(Duration::from_secs(30)))?; // a stalled client must not keep its place
    let prompter = Arc::new(Mutex::new(Prompter::default()));
    let writer = |out: Arc<Mutex<UnixStream>>| move |value: &Value| out.lock().unwrap().write_all(format!("{value}\n").as_bytes()).is_ok();
    let say = writer(out.clone());
    let done = |r: Result<()>, value: Value| match r {
        Ok(()) => value,
        Err(e) => json!({"error": format!("{e:#}"), "code": 1}),
    };
    let reply = match serde_json::from_str(&line) {
        Err(e) => json!({"error": e.to_string(), "code": 1}),
        Ok(Request::Listen) => {
            let gone = Arc::new(AtomicBool::new(false));
            let (c, g, mut input) = (core.clone(), gone.clone(), stream.try_clone()?);
            std::thread::spawn(move || {
                let _ = input.read(&mut [0]); // returns when the client goes away
                g.store(true, Ordering::SeqCst);
                c.wake();
            });
            // Not for a second listener, which is about to be turned away.
            let live = (!core.has_listener()).then(|| {
                let (c, g, emit) = (core.clone(), gone.clone(), writer(out.clone()));
                let (p, emit) = (prompter.clone(), emit);
                std::thread::spawn(move || c.listen_live(|v| emit(&p.lock().unwrap().complete(v)), || g.load(Ordering::SeqCst)))
            });
            let ended = core.listen(|v| say(&prompter.lock().unwrap().complete(v)), || gone.load(Ordering::SeqCst));
            gone.store(true, Ordering::SeqCst);
            core.wake();
            if let Some(live) = live {
                let _ = live.join();
            }
            match ended {
                Ok(()) => {
                    let _ = stream.shutdown(Shutdown::Both);
                    return Ok(());
                }
                Err(e) => json!({"error": format!("{e:#}"), "code": 1}),
            }
        }
        Ok(Request::Send { text, topic, reply }) => match core.send(&text, topic, reply) {
            Ok(result) => result,
            Err(Refused(why, message)) => json!({"error": message, "code": why as i64}),
        },
        Ok(Request::Speak) => {
            relay(core, input);
            return Ok(());
        }
        Ok(Request::Call { opening }) => done(place_call(core, opening), json!({"state": "answered"})),
        Ok(Request::Hangup) => {
            if core.call().is_none_or(|talk| talk.goodbye(Duration::from_millis(1500))) {
                if call::hang_up() { json!({"state": "hung up"}) } else { json!({"error": "the call is still there", "code": 1}) }
            } else {
                json!({"state": "still on the line", "detail": "the owner started talking again: listen to them first"})
            }
        }
        Ok(Request::Seen { event }) => done(core.seen(event), json!({"seen": event})),
        Ok(Request::Close { topic }) => done(core.set_topic(topic, "closed"), json!({"topic": topic, "state": "closed"})),
        Ok(Request::Reopen { topic }) => done(core.set_topic(topic, "waiting"), json!({"topic": topic, "state": "waiting"})),
        Ok(Request::Check) => match config::load() {
            Ok(config) => json!({"checks": check::all(core, &config)}),
            Err(e) => json!({"error": format!("{e:#}"), "code": 1}),
        },
        Ok(Request::Status) => core.status().unwrap_or_else(|e| json!({"error": format!("{e:#}"), "code": 1})),
    };
    say(&reply);
    let _ = stream.shutdown(Shutdown::Both); // other threads may still hold a copy
    Ok(())
}

pub fn in_call() -> bool {
    let mut out = Vec::new();
    ask_at(&config::socket_path(), &Request::Status, &mut out).is_ok() && serde_json::from_slice::<Value>(&out).is_ok_and(|s| s["in_call"] == true)
}

/// After a restart of the service, a connector takes ten seconds to come back: that is not a problem to report.
fn patiently(mut ask: impl FnMut() -> Result<Value>, more: usize, pause: Duration) -> Result<Value> {
    let mut answer = ask()?;
    for _ in 0..more {
        if !answer["checks"].as_array().is_some_and(|all| all.iter().any(|c| c["name"] == "agent" && c["ok"] == false)) {
            break;
        }
        std::thread::sleep(pause);
        answer = ask()?;
    }
    Ok(answer)
}

/// Everything that messages and calls need, for a person or as JSON.
pub fn check(as_json: bool) -> Result<i32> {
    let asked = patiently(|| {
        let mut out = Vec::new();
        ask_at(&config::socket_path(), &Request::Check, &mut out)?;
        Ok(serde_json::from_slice(&out).unwrap_or_default())
    }, 7, Duration::from_secs(2));
    let answer = asked.as_ref().cloned().unwrap_or_default();
    if let Some(why) = asked.err().map(|e| format!("{e:#}")).or(answer["error"].as_str().map(String::from)) {
        let log = std::fs::read_to_string(config::state_dir().join("service.log")).unwrap_or_default();
        let answer = json!({"checks": [{"name": "service", "ok": false, "problem": why, "last_log_line": log.lines().last(),
            "fix": "run: erudi-phone install. If it does not start, the last line of the log says why"}]});
        if as_json { println!("{answer}") } else { crate::check::show(&answer); println!("          log: {}", log.lines().last().unwrap_or("empty")) }
        return Ok(1);
    }
    let fine = answer["checks"].as_array().is_some_and(|c| c.iter().all(|c| c["ok"] == true));
    if as_json { println!("{answer}") } else { crate::check::show(&answer); }
    Ok(if fine { 0 } else { 1 })
}

/// Client side: prints every line of the answer and returns the exit code.
pub fn ask(request: &Request) -> Result<i32> {
    ask_at(&config::socket_path(), request, &mut std::io::stdout())
}

fn ask_at(path: &Path, request: &Request, stdout: &mut impl Write) -> Result<i32> {
    let mut stream = UnixStream::connect(path)
        .context("the erudi-phone service is not running. The end of ~/.local/state/erudi-phone/service.log says why: often Full Disk Access, or no conversation with the owner yet")?;
    writeln!(stream, "{}", serde_json::to_string(request)?)?;
    if matches!(request, Request::Listen) {
        exit_with_parent();
    }
    let mut code = None;
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        writeln!(stdout, "{line}")?;
        stdout.flush()?;
        let value: Value = serde_json::from_str(&line).unwrap_or_default();
        code = Some(match value["state"].as_str() {
            _ if value["code"].is_i64() => value["code"].as_i64().unwrap_or(1) as i32,
            Some("failed") => 1,
            Some("uncertain") => 4,
            _ => 0,
        });
    }
    Ok(match (request, code) {
        (Request::Listen, _) => 1, // a listener only stops because the service did
        (_, Some(code)) => code,
        (Request::Send { .. }, None) => {
            writeln!(stdout, "{}", json!({"state": "uncertain", "detail": "the service stopped before answering. It may have left: do not send it again"}))?;
            4
        }
        (_, None) => bail!("the service stopped before answering"),
    })
}

/// Passes standard input on to the service, for the length of the session.
pub fn speak() -> Result<i32> {
    let mut stream = UnixStream::connect(config::socket_path()).context("the erudi-phone service is not running")?;
    writeln!(stream, "{}", serde_json::to_string(&Request::Speak)?)?;
    std::io::copy(&mut std::io::stdin().lock(), &mut stream)?;
    Ok(0)
}

/// A listener must not survive the session that started it, or it would keep its place.
fn exit_with_parent() {
    let parent = unsafe { libc::getppid() };
    std::thread::spawn(move || {
        let queue = unsafe { libc::kqueue() };
        wait(queue, &[kevent(parent as usize, libc::EVFILT_PROC, libc::NOTE_EXIT)], Duration::ZERO);
        while unsafe { libc::getppid() } == parent {
            wait(queue, &[], Duration::from_secs(60));
        }
        std::process::exit(0);
    });
}

// ---- installation

const LABEL: &str = "app.erudi.phone.service";

fn agent_path() -> PathBuf {
    config::home().join(format!("Library/LaunchAgents/{LABEL}.plist"))
}

fn launchctl(args: &[&str]) -> bool {
    Command::new("/bin/launchctl").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn domain() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}

/// As Messages writes it: a number without its spaces and signs, an email address untouched.
fn address(owner: &str) -> String {
    let owner = owner.trim();
    if owner.contains('@') { owner.into() } else { owner.replace([' ', '-', '(', ')'], "") }
}

pub fn install(owner: Option<String>, chat_id: Option<i64>) -> Result<Value> {
    let mut settings = match config::load() {
        Ok(settings) => settings,
        Err(_) if (owner.is_some() || chat_id.is_some()) && !config::config_path().exists() => Config::default(),
        Err(e) => return Err(e),
    };
    if let Some(id) = chat_id {
        (settings.chat_id, settings.owner, settings.account) = (id, None, None);
    }
    if let Some(owner) = owner {
        // The service finds the conversation: this program has no access to Messages when run from a terminal.
        (settings.chat_id, settings.owner, settings.account) = (0, Some(address(&owner)), None);
    }
    config::save(&settings)?;
    let dir = config::state_dir();
    std::fs::create_dir_all(&dir)?;
    let program = std::env::current_exe()?.canonicalize()?;
    let log = dir.join("service.log");
    let text = |s: &Path| plist::Value::String(s.to_string_lossy().into_owned());
    let mut agent = plist::Dictionary::new();
    agent.insert("Label".into(), LABEL.into());
    agent.insert("ProgramArguments".into(), plist::Value::Array(vec![text(&program), "service".into()]));
    agent.insert("RunAtLoad".into(), true.into());
    agent.insert("KeepAlive".into(), true.into());
    agent.insert("ThrottleInterval".into(), 10.into());
    // Otherwise macOS stretches our pauses, and a call rings for a long time before it is noticed.
    agent.insert("ProcessType".into(), "Interactive".into());
    agent.insert("StandardErrorPath".into(), text(&log));
    let path = agent_path();
    std::fs::create_dir_all(path.parent().context("no parent directory")?)?;
    plist::to_file_xml(&path, &agent)?;
    let service = format!("{}/{LABEL}", domain());
    launchctl(&["bootout", &service]);
    for _ in 0..40 {
        if launchctl(&["bootstrap", &domain(), &path.to_string_lossy()]) {
            for _ in 0..20 {
                if UnixStream::connect(config::socket_path()).is_ok() {
                    return Ok(json!({"installed": true, "running": true, "program": program}));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            let why = std::fs::read_to_string(&log).unwrap_or_default().lines().last().unwrap_or_default().to_string();
            return Ok(json!({"installed": true, "running": false, "why": why, "program": program,
                "next": "see `why`. Usually: allow this program in System Settings > Privacy & Security > Full Disk Access. The service then starts by itself"}));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("launchd did not load the service")
}

pub fn uninstall() -> Result<Value> {
    launchctl(&["bootout", &format!("{}/{LABEL}", domain())]);
    if let Ok(config) = config::load() {
        crate::voice::clean_up(&config);
    }
    if agent_path().exists() {
        std::fs::remove_file(agent_path())?;
    }
    Ok(json!({"installed": false, "state_kept_in": config::state_dir()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tests::{World, start};
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn the_address_of_the_owner_is_kept_as_messages_writes_it() {
        assert_eq!(address(" +1 (555) 123-4567 "), "+15551234567");
        assert_eq!(address("first-last@example.com"), "first-last@example.com", "a hyphen belongs to an email address");
    }

    #[test]
    fn a_check_gives_the_agent_time_to_come_back() {
        let answer = |agent: bool| json!({"checks": [{"name": "messages", "ok": true}, {"name": "agent", "ok": agent}]});
        let mut asked = 0;
        let last = patiently(|| { asked += 1; Ok(answer(asked == 3)) }, 5, Duration::ZERO).unwrap();
        assert_eq!((asked, last["checks"][1]["ok"] == true), (3, true));
        let mut asked = 0;
        patiently(|| { asked += 1; Ok(answer(false)) }, 5, Duration::ZERO).unwrap();
        assert_eq!(asked, 6, "then it says so");
    }

    struct Service {
        world: World,
        core: Arc<Core>,
        path: PathBuf,
        _dir: tempfile::TempDir,
    }

    fn service() -> Service {
        let (world, core) = start();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let (c, p) = (core.clone(), path.clone());
        std::thread::spawn(move || serve(c, &p));
        eventually(|| UnixStream::connect(&path).is_ok());
        Service { world, core, path, _dir: dir }
    }

    fn eventually(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "it never happened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    impl Service {
        fn ask(&self, request: &Request) -> (i32, Value) {
            let mut out = Vec::new();
            let code = ask_at(&self.path, request, &mut out).unwrap();
            (code, serde_json::from_slice(&out).unwrap_or_default())
        }
        fn send(&self, text: &str) -> (i32, Value) {
            self.ask(&Request::Send { text: text.into(), topic: None, reply: true })
        }
        fn listen(&self) -> BufReader<UnixStream> {
            let mut s = UnixStream::connect(&self.path).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            writeln!(s, "{}", serde_json::to_string(&Request::Listen).unwrap()).unwrap();
            BufReader::new(s)
        }
        fn listening(&self) -> bool {
            self.core.status().unwrap()["listening"] == true
        }
    }

    fn line(reader: &mut BufReader<UnixStream>) -> String {
        let mut line = String::new();
        reader.read_line(&mut line).expect("no answer in five seconds");
        line
    }

    #[test]
    fn exit_codes_tell_what_happened() {
        let s = service();
        assert_eq!((s.send("Ship it?").0, s.send("Ship it?").0), (0, 5));
        s.world.at(|w| w.outcome = "uncertain");
        assert_eq!(s.send("B").0, 4);
        s.world.at(|w| w.outcome = "refused");
        assert_eq!(s.send("C").0, 1);
        s.world.at(|w| w.off = true);
        assert_eq!(s.send("D").0, 3);
        assert_eq!((s.ask(&Request::Close { topic: 1 }).0, s.ask(&Request::Close { topic: 99 }).0), (0, 1));
        assert_eq!(s.ask(&Request::Status).1["may_send"], false);
    }

    #[test]
    fn a_service_that_stops_in_the_middle_is_not_a_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let listener = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || for s in listener.incoming() { let _ = BufReader::new(s.unwrap()).read_line(&mut String::new()); });
        let mut out = Vec::new();
        assert_eq!(ask_at(&path, &Request::Send { text: "A".into(), topic: None, reply: true }, &mut out).unwrap(), 4);
        assert!(String::from_utf8(out).unwrap().contains("uncertain"));
        assert!(ask_at(&path, &Request::Status, &mut Vec::new()).is_err());
    }

    #[test]
    fn events_reach_the_listener_and_its_place_is_freed_when_it_leaves() {
        let s = service();
        let mut first = s.listen();
        eventually(|| s.listening());
        s.world.receive("Yes", |_| ());
        s.core.ingest().unwrap();
        let event: Value = serde_json::from_str(&line(&mut first)).unwrap();
        assert_eq!(event["text"], "Yes");

        // A second listener is told no, and its connection really ends.
        let mut second = s.listen();
        assert!(line(&mut second).contains("already connected"));
        assert_eq!(line(&mut second), "");

        drop(first);
        eventually(|| !s.listening());
        assert_eq!(serde_json::from_str::<Value>(&line(&mut s.listen())).unwrap(), event, "an event not marked seen comes back");
        assert_eq!(s.ask(&Request::Seen { event: event["event"].as_i64().unwrap() }).0, 0);
    }

    #[test]
    fn nonsense_does_not_stop_the_service() {
        let s = service();
        for bytes in [b"hello\n".as_slice(), b"\xff\xfe\n", b"\n", b""] {
            let mut c = UnixStream::connect(&s.path).unwrap();
            c.write_all(bytes).unwrap();
        }
        assert_eq!(s.ask(&Request::Status).0, 0);
    }

    #[test]
    fn any_doubt_about_the_gate_means_no() {
        let allowed = |script: &str| Mac { gate: Some(vec!["/bin/sh".into(), "-c".into(), script.into()]) }.may_send();
        assert!(allowed("echo awake ON") && Mac { gate: None }.may_send());
        assert!(!allowed("echo awake OFF") && !allowed("true") && !allowed("echo ON; exit 1"));
        assert!(!Mac { gate: Some(vec!["/no/such/program".into()]) }.may_send());
    }

    #[test]
    fn the_kernel_wakes_us_when_a_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        let file = std::fs::File::create(&path).unwrap();
        let queue = unsafe { libc::kqueue() };
        wait(queue, &[kevent(file.as_raw_fd() as usize, libc::EVFILT_VNODE, libc::NOTE_WRITE)], Duration::ZERO);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || tx.send(wait(queue, &[], Duration::from_secs(10))));
        std::fs::write(&path, "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
    }
}
