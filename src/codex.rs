//! Connector for Codex: talks to the local server that open Codex sessions share.

use crate::config::home;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const LIMIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(5);

/// What has to be done, decided without doing it.
#[derive(Debug, PartialEq)]
enum Act {
    Ask(For, &'static str, Value),
    OpenVoice,
    Say(Value),
    CloseVoice,
    Seen(i64),
}

/// What a request was for, once its answer comes.
#[derive(Debug, Clone, PartialEq)]
enum For {
    Event(i64, String),
    Words(u64, String),
    Nothing,
}

/// Follows the session and the call. No network, no process: everything can be tested.
struct Link {
    thread: String,
    /// The effort chosen by the owner of the session, given back after a call. It outlives a reconnection.
    effort: Option<String>,
    turn: Option<String>,
    /// The last turn known to be over: an answer that comes late must not bring it back.
    over: Option<String>,
    /// Words added to a running turn: what it writes is for them only once it has read them.
    joining: Option<u64>,
    /// Which words that turn answers.
    answering: Option<u64>,
    /// Words that wait for the running turn to stop.
    next: Option<(u64, String)>,
    /// Events that could not be delivered.
    again: VecDeque<(i64, String)>,
    in_call: bool,
    lowered: bool,
}

impl Link {
    fn new(thread: String, effort: Option<String>, turn: Option<String>) -> Self {
        Self { thread, effort, turn, over: None, joining: None, answering: None, next: None, again: VecDeque::new(), in_call: false, lowered: false }
    }

    fn input(text: &str) -> Value {
        json!([{"type": "text", "text": text, "text_elements": []}])
    }

    fn words(&mut self, answer: u64, text: String) -> Act {
        self.lowered = true;
        self.answering = None;
        Act::Ask(For::Words(answer, text.clone()), "turn/start", json!({"threadId": self.thread, "input": Self::input(&text), "effort": "low"}))
    }

    /// The effort lasts until another one is asked for.
    fn restore(&mut self) -> Option<Act> {
        let effort = self.effort.clone().unwrap_or_else(|| "medium".into());
        std::mem::take(&mut self.lowered).then(|| Act::Ask(For::Nothing, "thread/settings/update", json!({"threadId": self.thread, "effort": effort})))
    }

    fn event(&mut self, id: i64, text: String) -> Act {
        let input = Self::input(&text);
        if let Some(turn) = &self.turn {
            return Act::Ask(For::Event(id, text), "turn/steer", json!({"threadId": self.thread, "expectedTurnId": turn, "input": input}));
        }
        Act::Ask(For::Event(id, text), "turn/start", json!({"threadId": self.thread, "input": input}))
    }

    /// A line of `erudi-phone listen`.
    fn phone_says(&mut self, line: &Value) -> Vec<Act> {
        let prompt = line["prompt"].as_str().unwrap_or_default().to_string();
        if let Some(id) = line["event"].as_i64() {
            return vec![self.event(id, prompt)];
        }
        match line["call"].as_str() {
            // The same model answers: there is nothing to warm up.
            Some("preparing") => {
                self.in_call = true;
                vec![Act::OpenVoice, Act::Say(json!({"ready": true}))]
            }
            Some("started") if !self.in_call => {
                self.in_call = true;
                vec![Act::OpenVoice]
            }
            Some("said") => {
                let answer = line["answer"].as_u64().unwrap_or_default();
                // Nothing the owner said may be lost, even when they are quicker than the session.
                let text = self.next.take().map_or(prompt.clone(), |(_, before)| format!("{before}\n\n{prompt}"));
                let Some(turn) = self.turn.clone() else { return vec![self.words(answer, text)] };
                if line["interrupt"] == false {
                    return vec![Act::Ask(For::Words(answer, text.clone()), "turn/steer", json!({"threadId": self.thread, "expectedTurnId": turn, "input": Self::input(&text)}))];
                }
                (self.answering, self.joining) = (None, None);
                self.next = Some((answer, text));
                vec![Act::Ask(For::Nothing, "turn/interrupt", json!({"threadId": self.thread, "turnId": turn}))]
            }
            Some("ended") => {
                (self.in_call, self.answering, self.joining, self.next) = (false, None, None, None);
                std::iter::once(Act::CloseVoice).chain(self.restore()).collect()
            }
            _ => vec![],
        }
    }

    /// Something that happens in the session, whoever caused it.
    fn codex_says(&mut self, message: &Value) -> Vec<Act> {
        let params = &message["params"];
        if params["threadId"] != self.thread.as_str() {
            return vec![];
        }
        let turn = params["turnId"].as_str().or(params["turn"]["id"].as_str());
        let mine = turn.is_some() && turn == self.turn.as_deref();
        match (message["method"].as_str(), self.answering) {
            (Some("turn/started"), _) => {
                self.turn = turn.map(String::from);
                vec![]
            }
            // Changed on screen by the owner.
            (Some("thread/settings/updated"), _) => {
                if let Some(effort) = params["threadSettings"]["effort"].as_str().filter(|_| !self.in_call && !self.lowered) {
                    self.effort = Some(effort.into());
                }
                vec![]
            }
            (Some("item/started"), _) if mine && params["item"]["type"] == "userMessage" && self.joining.is_some() => {
                self.answering = self.joining.take();
                vec![]
            }
            (Some("item/agentMessage/delta"), Some(answer)) if mine => vec![Act::Say(json!({"answer": answer, "text": params["delta"]}))],
            // A message is complete, or a tool starts: what is written so far can be said.
            (Some("item/completed"), Some(answer)) if mine && params["item"]["type"] == "agentMessage" => vec![Act::Say(json!({"answer": answer}))],
            (Some("turn/completed"), answering) if mine => {
                self.over = self.turn.take();
                (self.answering, self.joining) = (None, None);
                let mut acts: Vec<Act> = answering.map(|answer| Act::Say(json!({"answer": answer, "done": true}))).into_iter().collect();
                if let Some((answer, text)) = self.next.take() {
                    acts.push(self.words(answer, text));
                } else if let Some((id, text)) = self.again.pop_front() {
                    acts.push(self.event(id, text));
                }
                acts
            }
            _ => vec![],
        }
    }

    /// The session has answered one of our requests.
    fn answered(&mut self, about: For, reply: &Value) -> Vec<Act> {
        if reply["error"].is_null() {
            let joined = reply["result"]["turnId"].is_string();
            let turn = reply["result"]["turn"]["id"].as_str().or(reply["result"]["turnId"].as_str()).map(String::from);
            let late = turn.is_some() && turn == self.over;
            return match about {
                For::Event(id, _) => {
                    if !late {
                        self.turn = turn.or(self.turn.take());
                    }
                    vec![Act::Seen(id)]
                }
                // It ended with them unread, or read: either way nothing more will be written.
                For::Words(answer, _) if late => vec![Act::Say(json!({"answer": answer, "done": true}))],
                For::Words(answer, _) => {
                    self.turn = turn.or(self.turn.take());
                    if joined { self.joining = Some(answer) } else { self.answering = Some(answer) }
                    vec![]
                }
                For::Nothing => vec![],
            };
        }
        if reply["error"]["message"].as_str().is_some_and(|m| m.to_lowercase().contains("no active turn")) {
            self.over = self.turn.take();
        }
        match about {
            // The turn ended in between, or another one began.
            For::Event(id, text) => {
                self.again.push_back((id, text));
                vec![]
            }
            For::Words(answer, text) if self.in_call => {
                self.next = Some((answer, text));
                vec![]
            }
            _ => vec![],
        }
    }

    /// Now and then: what could not be delivered is tried again.
    fn retry(&mut self) -> Vec<Act> {
        if self.turn.is_some() {
            return vec![];
        }
        if let Some((answer, text)) = self.next.take() {
            return vec![self.words(answer, text)];
        }
        self.again.pop_front().map(|(id, text)| vec![self.event(id, text)]).unwrap_or_default()
    }
}

struct Server {
    socket: WebSocket<UnixStream>,
    last: u64,
    waiting: HashMap<u64, For>,
    /// Notifications that came while waiting for an answer.
    early: VecDeque<Value>,
}

impl Server {
    fn connect() -> Result<Self> {
        let dir = std::env::var_os("CODEX_HOME").map_or_else(|| home().join(".codex"), Into::into);
        let stream = UnixStream::connect(dir.join("app-server-control/app-server-control.sock")).context("Codex is not open")?;
        stream.set_read_timeout(Some(LIMIT))?;
        stream.set_write_timeout(Some(LIMIT))?;
        let (socket, _) = tungstenite::client("ws://localhost/", stream).map_err(|e| anyhow!("Codex refused the connection: {e}"))?;
        let mut server = Self { socket, last: 0, waiting: HashMap::new(), early: VecDeque::new() };
        server.ask("initialize", json!({"clientInfo": {"name": "erudi_phone", "title": "Erudi Phone", "version": env!("CARGO_PKG_VERSION")}, "capabilities": {"experimentalApi": true}}))?;
        server.send(&json!({"method": "initialized"}))?;
        Ok(server)
    }

    fn send(&mut self, value: &Value) -> Result<()> {
        Ok(self.socket.send(Message::text(value.to_string()))?)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<u64> {
        self.last += 1;
        self.send(&json!({"id": self.last, "method": method, "params": params}))?;
        Ok(self.last)
    }

    /// Nothing when there is nothing to read for now.
    fn read(&mut self) -> Result<Option<Value>> {
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(serde_json::from_str(&text).ok()),
            Ok(Message::Close(_)) => bail!("Codex has closed the connection"),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// For the few questions asked before anything else goes on.
    fn ask(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.request(method, params)?;
        let deadline = Instant::now() + LIMIT;
        while Instant::now() < deadline {
            match self.read()? {
                Some(reply) if reply["id"] == id && reply["method"].is_null() => {
                    return if reply["error"].is_null() { Ok(reply["result"].clone()) } else { Err(anyhow!("{method}: {}", reply["error"]["message"])) };
                }
                Some(other) => self.early.push_back(other),
                None => {}
            }
        }
        bail!("Codex did not answer {method}")
    }

    /// The open session with that name, or that identifier.
    fn find(&mut self, session: &str) -> Result<String> {
        let loaded = self.ask("thread/loaded/list", json!({}))?;
        for id in loaded["data"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if id == session || self.ask("thread/read", json!({"threadId": id, "includeTurns": false}))?["thread"]["name"] == session {
                return Ok(id.into());
            }
        }
        bail!("no open Codex session is called \"{session}\"")
    }
}

/// `erudi-phone listen` or `speak`, stopped with this value.
struct Helper(Child);

impl Helper {
    fn start(command: &str) -> Result<Self> {
        let me = std::env::current_exe()?;
        Ok(Self(Command::new(me).arg(command).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs until interrupted. Waits for the session, and finds it again when it comes back.
pub fn connect(session: &str) -> Result<i32> {
    let (mut said, mut before) = (String::new(), None);
    loop {
        if let Err(e) = follow(session, &mut said, &mut before) {
            tell(&mut said, format!("{e:#}; waiting"));
        }
        // The service restarts with a new version, and this connection ends with the old one: follow it. Not in the middle of a call.
        if before.is_none() && crate::update::replaced() {
            eprintln!("Erudi Phone was updated: starting again");
            let error = Command::new(std::env::current_exe()?).args(["connect", "codex", "--session", session]).exec();
            eprintln!("could not start again: {error}");
        }
        std::thread::sleep(RETRY);
    }
}

/// The same thing is not repeated every five seconds.
fn tell(said: &mut String, what: String) {
    if *said != what {
        eprintln!("{what}");
        *said = what;
    }
}

/// `before`: a session whose effort was lowered for a call when the connection was lost, and its own effort.
fn follow(session: &str, said: &mut String, before: &mut Option<(String, Option<String>)>) -> Result<()> {
    let mut server = Server::connect()?;
    let thread = server.find(session)?;
    // Rejoins the session where it runs: it stays open on screen, and its rules and permissions stay the same.
    let state = server.ask("thread/resume", json!({"threadId": thread, "excludeTurns": true, "initialTurnsPage": {"limit": 1, "sortDirection": "desc"}}))?;
    let running = state["initialTurnsPage"]["data"].as_array().into_iter().flatten().find(|t| t["status"] == "inProgress").and_then(|t| t["id"].as_str());
    let mut link = Link::new(thread, state["reasoningEffort"].as_str().map(String::from), running.map(String::from));
    if let Some((_, effort)) = before.take().filter(|(t, _)| *t == link.thread) {
        (link.effort, link.lowered) = (effort, true);
        if let Some(Act::Ask(_, method, params)) = link.restore() {
            server.ask(method, params)?;
        }
    }
    server.socket.get_ref().set_read_timeout(Some(Duration::from_millis(10)))?;

    let mut listener = Helper::start("listen")?;
    let lines = BufReader::new(listener.0.stdout.take().context("no output")?);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || lines.lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
    let mut voice: Option<Helper> = None;
    let mut tried = Instant::now();
    tell(said, format!("connected to the Codex session \"{session}\""));
    loop {
        *before = link.lowered.then(|| (link.thread.clone(), link.effort.clone()));
        let mut acts = Vec::new();
        match rx.try_recv() {
            Ok(line) => {
                let line: Value = serde_json::from_str(&line).unwrap_or_default();
                // A voice message that could not be read has an error too: that one is an event like any other.
                if let Some(why) = line["error"].as_str().filter(|_| line["event"].is_null() && line["call"].is_null()) {
                    bail!("{why}");
                }
                acts.extend(link.phone_says(&line));
            }
            Err(mpsc::TryRecvError::Disconnected) => bail!("the erudi-phone service has stopped"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let message = match server.early.pop_front() {
            Some(message) => Some(message),
            None => server.read()?,
        };
        if let Some(message) = message {
            if message["method"] == "thread/closed" && message["params"]["threadId"] == link.thread.as_str() {
                bail!("the Codex session \"{session}\" was closed");
            }
            // Requests for an approval have both an id and a method: they are for the owner of the screen, never for us.
            match message["id"].as_u64().filter(|_| message["method"].is_null()).and_then(|id| server.waiting.remove(&id)) {
                Some(about) => {
                    if !message["error"].is_null() {
                        eprintln!("Codex: {}", message["error"]["message"]);
                    }
                    acts.extend(link.answered(about, &message));
                }
                None => acts.extend(link.codex_says(&message)),
            }
        }
        if tried.elapsed() > if link.in_call { Duration::from_millis(500) } else { RETRY } && server.waiting.is_empty() {
            tried = Instant::now();
            acts.extend(link.retry());
        }
        for act in acts {
            match act {
                Act::Ask(about, method, params) => {
                    let id = server.request(method, params)?;
                    server.waiting.insert(id, about);
                }
                Act::OpenVoice => voice = Some(Helper::start("speak")?),
                Act::CloseVoice => voice = None,
                Act::Say(value) => {
                    if let Some(input) = voice.as_mut().and_then(|v| v.0.stdin.as_mut())
                        && writeln!(input, "{value}").is_err()
                    {
                        voice = Some(Helper::start("speak")?);
                    }
                }
                Act::Seen(id) => {
                    let mut seen = Command::new(std::env::current_exe()?).args(["seen", &id.to_string()]).stdout(Stdio::null()).spawn()?;
                    std::thread::spawn(move || seen.wait()); // the call goes on meanwhile
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> Link {
        Link::new("T".into(), Some("high".into()), None)
    }
    fn codex(l: &mut Link, method: &str, more: Value) -> Vec<Act> {
        let mut params = json!({"threadId": "T"});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        l.codex_says(&json!({"method": method, "params": params}))
    }
    fn said(l: &mut Link, answer: u64, interrupt: bool) -> Vec<Act> {
        l.phone_says(&json!({"call": "said", "answer": answer, "interrupt": interrupt, "prompt": format!("P{answer}")}))
    }
    fn asked(acts: &[Act]) -> Vec<(&str, String)> {
        acts.iter().filter_map(|a| match a { Act::Ask(_, m, p) => Some((*m, p["input"][0]["text"].as_str().unwrap_or_default().into())), _ => None }).collect()
    }
    /// Accepts the first request, as turn `turn`.
    fn accept(l: &mut Link, acts: Vec<Act>, turn: &str) -> Vec<Act> {
        let Some(Act::Ask(about, ..)) = acts.into_iter().next() else { panic!("nothing asked") };
        l.answered(about, &json!({"result": {"turn": {"id": turn}}}))
    }

    #[test]
    fn an_answer_is_spoken_as_it_is_written() {
        let mut l = link();
        assert_eq!(l.phone_says(&json!({"call": "preparing"})), [Act::OpenVoice, Act::Say(json!({"ready": true}))]);
        assert!(l.phone_says(&json!({"call": "started"})).is_empty(), "the voice is already open");
        let acts = said(&mut l, 1, true);
        assert_eq!(asked(&acts), [("turn/start", "P1".into())]);
        accept(&mut l, acts, "A");
        assert_eq!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "A", "delta": "Hel"})), [Act::Say(json!({"answer": 1, "text": "Hel"}))]);
        assert!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "Z", "delta": "?"})).is_empty());
        assert!(l.codex_says(&json!({"method": "item/agentMessage/delta", "params": {"threadId": "other", "turnId": "A", "delta": "?"}})).is_empty());
        assert_eq!(codex(&mut l, "turn/completed", json!({"turn": {"id": "A"}})), [Act::Say(json!({"answer": 1, "done": true}))]);
        assert_eq!(l.phone_says(&json!({"call": "ended"}))[0], Act::CloseVoice);
    }

    #[test]
    fn the_owner_interrupts_and_nothing_they_said_is_lost() {
        let mut l = link();
        let acts = said(&mut l, 1, true);
        accept(&mut l, acts, "A");
        assert_eq!(asked(&said(&mut l, 2, true)), [("turn/interrupt", String::new())]);
        assert!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "A", "delta": "late"})).is_empty(), "nobody wants the end of it");
        said(&mut l, 3, true);
        let acts = codex(&mut l, "turn/completed", json!({"turn": {"id": "A"}}));
        assert_eq!(asked(&acts), [("turn/start", "P2\n\nP3".into())]);
        accept(&mut l, acts, "B");
        assert_eq!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "B", "delta": "Yes"})), [Act::Say(json!({"answer": 3, "text": "Yes"}))]);
    }

    #[test]
    fn overheard_words_join_the_work_and_are_answered_once_read() {
        let mut l = link();
        codex(&mut l, "turn/started", json!({"turn": {"id": "W"}}));
        let acts = said(&mut l, 4, false);
        assert_eq!(asked(&acts), [("turn/steer", "P4".into())]);
        let Some(Act::Ask(about, ..)) = acts.into_iter().next() else { panic!() };
        l.answered(about, &json!({"result": {"turnId": "W"}}));
        assert!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "W", "delta": "about the work"})).is_empty());
        codex(&mut l, "item/started", json!({"turnId": "W", "item": {"type": "userMessage"}}));
        assert_eq!(codex(&mut l, "item/agentMessage/delta", json!({"turnId": "W", "delta": "[wait]"})), [Act::Say(json!({"answer": 4, "text": "[wait]"}))]);
    }

    #[test]
    fn a_late_answer_does_not_bring_a_finished_turn_back() {
        let mut l = link();
        codex(&mut l, "turn/started", json!({"turn": {"id": "W"}}));
        codex(&mut l, "turn/completed", json!({"turn": {"id": "W"}}));
        assert_eq!(l.answered(For::Event(7, "E".into()), &json!({"result": {"turnId": "W"}})), [Act::Seen(7)]);
        assert_eq!(asked(&said(&mut l, 1, true)), [("turn/start", "P1".into())]);
    }

    #[test]
    fn a_turn_that_is_no_more_does_not_block_everything() {
        let mut l = Link::new("T".into(), None, Some("gone".into()));
        said(&mut l, 1, true);
        l.answered(For::Nothing, &json!({"error": {"message": "no active turn to interrupt"}}));
        assert_eq!(asked(&l.retry()), [("turn/start", "P1".into())]);
    }

    #[test]
    fn an_event_is_seen_only_once_delivered() {
        let mut l = link();
        codex(&mut l, "turn/started", json!({"turn": {"id": "W"}}));
        let acts = l.phone_says(&json!({"event": 7, "prompt": "E"}));
        assert_eq!(asked(&acts), [("turn/steer", "E".into())]);
        // The turn ended just before: refused.
        assert!(l.answered(For::Event(7, "E".into()), &json!({"error": {"message": "no active turn"}})).is_empty());
        assert!(codex(&mut l, "turn/completed", json!({"turn": {"id": "W"}})).is_empty());
        let acts = l.retry();
        assert_eq!(asked(&acts), [("turn/start", "E".into())]);
        assert_eq!(accept(&mut l, acts, "X"), [Act::Seen(7)]);
    }

    #[test]
    fn the_effort_is_given_back_as_soon_as_the_call_ends() {
        for (own, back) in [(Some("high"), "high"), (None, "medium")] {
            let mut l = Link::new("T".into(), own.map(String::from), None);
            l.phone_says(&json!({"call": "started"}));
            let acts = said(&mut l, 1, true);
            let Act::Ask(_, _, params) = &acts[0] else { panic!() };
            assert_eq!(params["effort"], "low");
            codex(&mut l, "thread/settings/updated", json!({"threadSettings": {"effort": "low"}}));
            accept(&mut l, acts, "A"); // still running: the agent hangs up from there
            assert_eq!(l.phone_says(&json!({"call": "ended"})), [Act::CloseVoice, Act::Ask(For::Nothing, "thread/settings/update", json!({"threadId": "T", "effort": back}))]);
        }
        let mut l = link();
        codex(&mut l, "thread/settings/updated", json!({"threadSettings": {"effort": "xhigh"}}));
        assert_eq!(l.effort.as_deref(), Some("xhigh"), "changed on screen");
        assert_eq!(l.phone_says(&json!({"call": "ended"})), [Act::CloseVoice], "nothing to give back");
    }
}
