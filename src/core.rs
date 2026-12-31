//! Topics, reminders and events: everything that does not depend on macOS.

use crate::conversation::Conversation;
use crate::imessage::{Delivery, Message, Phone, SendError};
use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub const REMIND_EVERY: f64 = 3600.0;
/// A topic asked more recently is left out of the reminder.
const GROUP_AFTER: f64 = 1800.0;
/// After a failure, or while the phone looks unreachable.
pub const RETRY_AFTER: f64 = 6.0 * 3600.0;
/// Still "sending" after this: the program died in the middle.
const STALE_SEND: f64 = 300.0;
/// The same text twice within a minute is a bug, not a message.
const DUPLICATE_WINDOW: f64 = 60.0;
/// Runaway guard, not a quota.
const BURST: (i64, f64) = (20, 600.0);
/// Messages can appear slightly out of order: always look back a little.
const LOOK_BACK: i64 = 50;
/// A correction can reach this Mac long after it was made.
const EDIT_WINDOW: f64 = 86_400.0;
/// Messages fills a new row in several steps: an empty one is given this long.
const SETTLE: f64 = 15.0;
/// A voice message is one event with its text, unless the text takes longer than this.
pub const ANNOUNCE_AFTER: f64 = 30.0;
/// The audio of a voice message can take a while to arrive.
const VOICE_FILE: f64 = 3600.0;

/// What the rest of the program needs from the machine. Tests replace it.
pub trait Host: Send + Sync {
    fn now(&self) -> f64;
    fn sleep(&self, time: Duration);
    /// False when the owner does not want anything to leave.
    fn may_send(&self) -> bool;
    fn open_messages(&self);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    Failed = 1,
    Suspended = 3,
    Loop = 5,
}

#[derive(Debug)]
pub struct Refused(pub Refusal, pub String);

impl From<anyhow::Error> for Refused {
    fn from(e: anyhow::Error) -> Self {
        Refused(Refusal::Failed, format!("{e:#}"))
    }
}
impl From<rusqlite::Error> for Refused {
    fn from(e: rusqlite::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS topics(id INTEGER PRIMARY KEY, text TEXT, state TEXT, asked_at REAL);
CREATE TABLE IF NOT EXISTS sends(id INTEGER PRIMARY KEY, guid TEXT, text TEXT, state TEXT, error INTEGER, sent_at REAL);
CREATE TABLE IF NOT EXISTS send_topics(send_id INTEGER, topic_id INTEGER);
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, key TEXT UNIQUE, data TEXT, seen INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS voices(guid TEXT PRIMARY KEY, event INTEGER, state TEXT, tries INTEGER DEFAULT 0, since REAL, next_try REAL DEFAULT 0, data TEXT);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value INTEGER);";

#[derive(Debug, Clone, PartialEq)]
pub struct Topic {
    pub id: i64,
    pub text: String,
    asked_at: f64,
}

struct Sent {
    id: i64,
    guid: Option<String>,
    text: String,
    state: String,
    error: i64,
    at: f64,
}

pub struct Core {
    db: Mutex<Connection>,
    changed: Condvar,
    /// One message at a time, so that a reminder never overtakes a send.
    sending: Mutex<()>,
    phone: Box<dyn Phone>,
    host: Box<dyn Host>,
    sender: String,
    account: String,
    reminder: String,
    receiving: AtomicBool,
    listening: AtomicBool,
    calling: AtomicBool,
    ready: AtomicBool,
    /// What happens during a call goes straight to the listener and is not kept.
    live: Mutex<VecDeque<Value>>,
    live_changed: Condvar,
    /// How the call began, for a listener that comes back in the middle of it.
    started: Mutex<Value>,
    call: Mutex<Option<Arc<Conversation>>>,
}

fn topic(r: &Row) -> rusqlite::Result<Topic> {
    Ok(Topic { id: r.get("id")?, text: r.get("text")?, asked_at: r.get("asked_at")? })
}

fn topics(db: &Connection, state: &str) -> rusqlite::Result<Vec<Topic>> {
    db.prepare_cached("SELECT * FROM topics WHERE state=? ORDER BY id")?.query_map([state], topic)?.collect()
}

fn sent(r: &Row) -> rusqlite::Result<Sent> {
    Ok(Sent { id: r.get("id")?, guid: r.get("guid")?, text: r.get("text")?, state: r.get("state")?, error: r.get("error")?, at: r.get("sent_at")? })
}

fn brief(topics: &[Topic]) -> Value {
    topics.iter().map(|t| json!({"id": t.id, "text": t.text})).collect()
}

fn meta(db: &Connection, key: &str) -> rusqlite::Result<Option<i64>> {
    db.query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0)).optional()
}

fn set_meta(db: &Connection, key: &str, value: i64) -> rusqlite::Result<usize> {
    db.execute("INSERT INTO meta VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2", params![key, value])
}

/// Adds an event once per key. Returns its number when it is new.
fn add_event(db: &Connection, key: &str, data: &Value, seen: bool) -> rusqlite::Result<Option<i64>> {
    let new = db.execute("INSERT OR IGNORE INTO events(key,data,seen) VALUES(?,?,?)", params![key, data.to_string(), seen])?;
    Ok((new > 0).then(|| db.last_insert_rowid()))
}

/// Never leaves a voice message unnoticed because its text is late.
fn announce_late_voices(db: &Connection, now: f64) -> Result<bool> {
    let late: Vec<(String, String)> = db.prepare_cached("SELECT guid, data FROM voices WHERE state='waiting' AND event IS NULL AND data IS NOT NULL AND since<=?")?
        .query_map([now - ANNOUNCE_AFTER], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    for (guid, data) in &late {
        let mut event: Value = serde_json::from_str(data)?;
        event["transcript"] = "pending".into();
        let id = add_event(db, &format!("{guid}:voice"), &event, false)?;
        db.execute("UPDATE voices SET event=? WHERE guid=?", params![id, guid])?;
    }
    Ok(!late.is_empty())
}

pub fn iso(t: f64) -> String {
    chrono::DateTime::from_timestamp_millis((t * 1000.0) as i64)
        .map(|d| d.with_timezone(&chrono::Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).unwrap_or_default()
}

/// Control characters come from pasted terminal output and mean nothing in a message.
fn clean(text: &str) -> String {
    text.chars().filter(|c| *c != '\u{fffc}' && (!c.is_control() || matches!(c, '\n' | '\t'))).collect::<String>().trim().into()
}

impl Core {
    /// `start` is the newest message at installation: nothing up to it is ever reported.
    pub fn new(db: Connection, phone: Box<dyn Phone>, host: Box<dyn Host>, (sender, account): (String, String), reminder: String, start: i64) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(10))?;
        db.execute_batch(SCHEMA)?;
        if db.prepare("SELECT data FROM voices").is_err() {
            db.execute_batch("ALTER TABLE voices ADD COLUMN data TEXT")?; // databases from before 0.2
        }
        if meta(&db, "floor")?.is_none() {
            set_meta(&db, "floor", start)?;
            set_meta(&db, "cursor", start)?;
        }
        // Whatever was leaving when the program stopped has an unknown outcome.
        db.execute("UPDATE sends SET state='uncertain' WHERE state='sending'", [])?;
        Ok(Self { db: Mutex::new(db), changed: Condvar::new(), sending: Mutex::new(()), phone, host, sender, account, reminder,
            receiving: AtomicBool::new(true), listening: AtomicBool::new(false), calling: AtomicBool::new(false), ready: AtomicBool::new(false), live: Mutex::default(), live_changed: Condvar::new(), started: Mutex::default(), call: Mutex::default() })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Held while a message leaves.
    pub fn sending(&self) -> MutexGuard<'_, ()> {
        self.sending.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_topic(&self, id: i64, state: &str) -> Result<()> {
        match self.db().execute("UPDATE topics SET state=? WHERE id=?", params![state, id])? {
            0 => Err(anyhow!("unknown topic: {id}")),
            _ => Ok(()),
        }
    }

    // ---- sending

    pub fn send(&self, text: &str, topic: Option<i64>, expects_reply: bool) -> Result<Value, Refused> {
        let text = clean(text);
        if text.is_empty() {
            return Err(Refused(Refusal::Failed, "empty message".into()));
        }
        if let Some(id) = topic
            && self.db().query_row("SELECT 1 FROM topics WHERE id=?", [id], |_| Ok(())).optional()?.is_none()
        {
            return Err(Refused(Refusal::Failed, format!("unknown topic: {id}")));
        }
        let _one = self.sending();
        self.guard(&text)?;
        self.require_permission()?;
        self.host.open_messages();
        self.require_permission()?;
        let now = self.host.now();
        let (topic, created) = {
            let db = self.db();
            match topic {
                Some(id) => {
                    if expects_reply {
                        db.execute("UPDATE topics SET state='waiting', asked_at=? WHERE id=?", params![now, id])?;
                    }
                    (Some(id), false)
                }
                None if expects_reply => {
                    db.execute("INSERT INTO topics(text,state,asked_at) VALUES(?,'waiting',?)", params![text, now])?;
                    (Some(db.last_insert_rowid()), true)
                }
                None => (None, false),
            }
        };
        let mut result = self.dispatch(&text, topic.as_slice())?;
        if let Some(id) = topic {
            if created && result["state"] == "failed" {
                self.set_topic(id, "failed")?;
            }
            result["topic"] = id.into();
        }
        Ok(result)
    }

    fn require_permission(&self) -> Result<(), Refused> {
        if self.host.may_send() { Ok(()) } else { Err(Refused(Refusal::Suspended, "sending is switched off: nothing was sent".into())) }
    }

    fn guard(&self, text: &str) -> Result<(), Refused> {
        let (db, now) = (self.db(), self.host.now());
        let count = |sql: &str, args: &[&dyn rusqlite::ToSql]| db.query_row(sql, args, |r| r.get::<_, i64>(0));
        if count("SELECT count(*) FROM sends WHERE text=? AND sent_at>?", &[&text, &(now - DUPLICATE_WINDOW)])? > 0 {
            return Err(Refused(Refusal::Loop, "same message sent less than a minute ago: nothing was sent".into()));
        }
        if count("SELECT count(*) FROM sends WHERE sent_at>?", &[&(now - BURST.1)])? >= BURST.0 {
            return Err(Refused(Refusal::Loop, "too many messages in ten minutes, this looks like a loop: nothing was sent".into()));
        }
        Ok(())
    }

    /// The caller holds `sending`.
    fn dispatch(&self, text: &str, topics: &[i64]) -> Result<Value> {
        // Recorded before leaving: a crash in the middle must read as "uncertain", never as "not sent".
        let id = {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("INSERT INTO sends(text,state,error,sent_at) VALUES(?,'sending',0,?)", params![text, self.host.now()])?;
            let id = tx.last_insert_rowid();
            for topic in topics {
                tx.execute("INSERT INTO send_topics VALUES(?,?)", [id, *topic])?;
            }
            tx.commit()?;
            id
        };
        let (guid, state, detail) = match self.phone.send(text) {
            Ok(guid) => (Some(guid), "sent", None),
            Err(SendError::Refused(why)) => (None, "failed", Some(why)),
            Err(SendError::Uncertain(why)) => (None, "uncertain", Some(format!("{why}. It may have left: do not send it again"))),
        };
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("UPDATE sends SET guid=?, state=? WHERE id=?", params![guid, state, id])?;
            for topic in topics {
                // What was typed before this instant cannot answer this message.
                tx.execute("UPDATE topics SET asked_at=? WHERE id=?", params![self.host.now(), topic])?;
            }
            tx.commit()?;
        }
        let mut result = json!({"send": id, "state": state, "error": 0});
        if let Some(guid) = guid {
            for _ in 0..8 {
                let (state, error) = self.refresh(id, &guid)?;
                result["state"] = state.into();
                result["error"] = error.into();
                if matches!(state, "delivered" | "failed") {
                    break;
                }
                self.host.sleep(Duration::from_secs(1));
            }
        }
        if let Some(detail) = detail {
            result["detail"] = detail.into();
        }
        Ok(result)
    }

    fn refresh(&self, send: i64, guid: &str) -> Result<(&'static str, i64)> {
        let (state, error) = match self.phone.delivery(guid) {
            Delivery::Pending => ("pending", 0),
            Delivery::Sent => ("sent", 0),
            Delivery::Delivered => ("delivered", 0),
            Delivery::Failed(code) => ("failed", code),
        };
        self.db().execute("UPDATE sends SET state=?, error=? WHERE id=?", params![state, error, send])?;
        Ok((state, error))
    }

    // ---- receiving

    /// Reads what is new in the conversation. Safe to call at any time, from any thread.
    pub fn ingest(&self) -> Result<()> {
        let result = self.ingest_all();
        if self.receiving.swap(result.is_ok(), Ordering::SeqCst) && result.is_err() {
            let day = iso(self.host.now())[..10].to_string();
            self.report(&format!("receiving:{day}"), json!({"type": "receiving_down"}))?;
        }
        result
    }

    fn ingest_all(&self) -> Result<()> {
        let mut db = self.db();
        let now = self.host.now();
        let number = |key| -> Result<i64> { Ok(meta(&db, key)?.unwrap_or(0)) };
        let (floor, cursor) = (number("floor")?, number("cursor")?);
        let newest = self.phone.newest()?;
        if newest < cursor {
            // The Messages history was replaced: its numbering started again.
            set_meta(&db, "floor", newest)?;
            set_meta(&db, "cursor", newest)?;
            add_event(&db, &format!("history:{newest}:{}", now as i64), &json!({"type": "history_replaced"}), false)?;
            self.changed.notify_all();
            return Ok(());
        }
        let last_read = meta(&db, "read_at")?.map_or(now, |t| t as f64);
        let messages = self.phone.messages(floor.max(cursor - LOOK_BACK), last_read.min(now) - EDIT_WINDOW)?;
        let tx = db.transaction()?;
        tx.execute("UPDATE sends SET state='uncertain' WHERE state='sending' AND sent_at<?", [now - STALE_SEND])?;
        let mut news = announce_late_voices(&tx, now)?;
        for message in messages.iter().filter(|m| m.rowid > floor) {
            news |= self.ingest_one(&tx, message)?;
        }
        if let Some(last) = messages.iter().map(|m| m.rowid).max().filter(|r| *r > cursor) {
            set_meta(&tx, "cursor", last)?;
        }
        set_meta(&tx, "read_at", now as i64)?;
        tx.commit()?;
        if news {
            self.changed.notify_all();
        }
        Ok(())
    }

    fn ingest_one(&self, db: &Connection, m: &Message) -> Result<bool> {
        if m.from_me {
            // Settles a send whose outcome was unknown.
            db.execute("UPDATE sends SET guid=?1, state='sent' WHERE NOT EXISTS(SELECT 1 FROM sends WHERE guid=?1) AND id=(SELECT id FROM sends
                WHERE state='uncertain' AND guid IS NULL AND text=?2 AND abs(sent_at-?3)<120 ORDER BY id LIMIT 1)", params![m.guid, m.text, m.at])?;
            return Ok(false);
        }
        if m.sender != self.sender || m.account != self.account || m.reaction.as_ref().is_some_and(|r| !r.added) {
            return Ok(false);
        }
        let known = |kind: &str| -> rusqlite::Result<bool> {
            db.query_row("SELECT count(*) FROM events WHERE key=?", [format!("{}:{kind}", m.guid)], |r| Ok(r.get::<_, i64>(0)? > 0))
        };
        let kind = if m.reaction.is_some() { "reaction" } else if m.voice { "voice" } else { "reply" };
        // A voice message was once reported as a plain reply; now it waits in its own table for its text.
        let queued = db.query_row("SELECT count(*) FROM voices WHERE guid=?", [&m.guid], |r| r.get::<_, i64>(0))? > 0;
        let first = !(queued || known(kind)? || known("reply")?);
        let change = if m.unsent { "unsent" } else { "edited" };
        let edit_key = format!("{}:edited:{}", m.guid, m.edited_at);
        let received = iso(m.at);
        if !first {
            let event = json!({"type": change, "text": m.text, "received_at": received});
            return Ok(m.edited_at > 0.0 && add_event(db, &edit_key, &event, false)?.is_some());
        }
        if m.unsent {
            return Ok(false); // taken back before anyone saw it
        }
        let empty = m.text.is_empty() && m.attachments == 0 && !m.voice && m.reaction.is_none();
        if empty && self.host.now() - m.at < SETTLE {
            return Ok(false); // still being written: looked at again shortly
        }
        if m.edited_at > 0.0 {
            add_event(db, &edit_key, &Value::Null, true)?; // already the text reported below
        }
        let settled = self.settled_by(db, m)?;
        for topic in &settled {
            db.execute("UPDATE topics SET state='answered' WHERE id=?", [topic.id])?;
        }
        let mut event = json!({"type": kind, "text": m.text, "received_at": received});
        if let Some(reaction) = &m.reaction {
            event["reaction"] = reaction.kind.clone().into();
            event["text"] = "".into(); // Messages describes the reaction and quotes us: not the owner's words
        }
        if !m.voice && m.attachments > 0 {
            event["attachments"] = m.attachments.into();
        }
        if m.unreadable {
            event["unreadable"] = true.into();
        }
        event["topics"] = brief(&settled);
        event["still_waiting"] = brief(&topics(db, "waiting")?);
        if m.voice {
            db.execute("INSERT INTO voices(guid,state,since,data) VALUES(?,'waiting',?,?)", params![m.guid, self.host.now(), event.to_string()])?;
            return Ok(false); // reported with its text, or by `announce_late_voices`
        }
        add_event(db, &format!("{}:{kind}", m.guid), &event, false)?;
        Ok(true)
    }

    /// A quoted message or a reaction settles only its topics; free text settles every topic asked before it.
    fn settled_by(&self, db: &Connection, m: &Message) -> Result<Vec<Topic>> {
        let mut waiting = topics(db, "waiting")?;
        let linked = |sql: &str, key: &str| -> rusqlite::Result<Vec<i64>> {
            db.prepare_cached(sql)?.query_map([key], |r| r.get(0))?.collect()
        };
        let leaving = linked("SELECT topic_id FROM send_topics JOIN sends ON sends.id=send_id WHERE state=?", "sending")?;
        waiting.retain(|t| !leaving.contains(&t.id));
        match m.reaction.as_ref().map(|r| &r.target).or(m.quoted.as_ref()) {
            Some(guid) => {
                let ids = linked("SELECT topic_id FROM send_topics JOIN sends ON sends.id=send_id WHERE guid=?", guid)?;
                waiting.retain(|t| ids.contains(&t.id));
            }
            None => waiting.retain(|t| t.asked_at <= m.at),
        }
        Ok(waiting)
    }

    // ---- voice messages

    /// A voice message to transcribe now. One that has to wait never holds up the others.
    pub fn next_voice(&self) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT guid FROM voices WHERE state='waiting' AND next_try<=? ORDER BY next_try, since, rowid LIMIT 1", [self.host.now()], |r| r.get(0)).optional()?)
    }

    /// Whether the last voice message with a sound could not be turned into text. After a day, it is not worth a notice any more.
    pub fn voice_failed(&self) -> Result<bool> {
        let last: Option<String> = self.db().query_row("SELECT state FROM voices WHERE state NOT IN ('waiting', 'missing') AND since>? ORDER BY since DESC, rowid DESC LIMIT 1", [self.host.now() - 86_400.0], |r| r.get(0)).optional()?;
        Ok(last.as_deref() == Some("failed"))
    }

    /// Apple's transcript and the audio file, when they have arrived, and how long ago the message did.
    pub fn voice(&self, guid: &str) -> Result<(Option<String>, Option<PathBuf>, f64)> {
        let voice = self.phone.voice(guid)?;
        let since: f64 = self.db().query_row("SELECT since FROM voices WHERE guid=?", [guid], |r| r.get(0))?;
        Ok((voice.transcript, voice.path, self.host.now() - since))
    }

    pub fn transcribed(&self, guid: &str, text: &str, by: &str) -> Result<()> {
        let note = match by {
            "apple" => "voice message, transcribed by Apple because Whisper was not available: expect errors, above all in long messages",
            _ => "voice message, transcribed automatically: it may contain errors",
        };
        self.finish_voice(guid, "done", "transcript", json!({"text": text.trim(), "transcribed_by": by, "note": note}))
    }

    /// Gives up after three real failures; waiting for the lock or the file is not one.
    pub fn transcription_failed(&self, guid: &str, why: &str) -> Result<()> {
        let tries: i64 = {
            let db = self.db();
            db.execute("UPDATE voices SET tries=tries+1, next_try=? WHERE guid=?", params![self.host.now() + 60.0, guid])?;
            db.query_row("SELECT tries FROM voices WHERE guid=?", [guid], |r| r.get(0))?
        };
        if tries < 3 { Ok(()) } else { self.finish_voice(guid, "failed", "transcript_failed", json!({"transcript": "failed", "error": why})) }
    }

    /// The audio has not arrived yet: look again shortly, but not forever.
    pub fn voice_missing(&self, guid: &str) -> Result<()> {
        let now = self.host.now();
        let since: f64 = self.db().query_row("SELECT since FROM voices WHERE guid=?", [guid], |r| r.get(0))?;
        if now - since > VOICE_FILE {
            return self.finish_voice(guid, "missing", "transcript_failed", json!({"transcript": "failed", "error": "the audio never arrived on this Mac"}));
        }
        self.db().execute("UPDATE voices SET next_try=? WHERE guid=?", params![now + 20.0, guid])?;
        Ok(())
    }

    /// One complete event, or a second one when the message was already announced without its text.
    fn finish_voice(&self, guid: &str, state: &str, second: &str, outcome: Value) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            let (announced, data): (Option<i64>, Option<String>) = tx.query_row("SELECT event, data FROM voices WHERE guid=?", [guid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut event = match (announced, data) {
                (None, Some(data)) => serde_json::from_str(&data)?,
                (origin, _) => json!({"type": second, "voice_event": origin}),
            };
            if let (Value::Object(event), Value::Object(outcome)) = (&mut event, outcome) {
                event.extend(outcome);
            }
            tx.execute("UPDATE voices SET state=? WHERE guid=?", [state, guid])?;
            add_event(&tx, &format!("{guid}:{}", if announced.is_some() { "transcript" } else { "voice" }), &event, false)?;
            tx.commit()?;
        }
        self.changed.notify_all();
        Ok(())
    }

    // ---- events

    pub fn seen(&self, event: i64) -> Result<()> {
        match self.db().execute("UPDATE events SET seen=1 WHERE id=?", [event])? {
            0 => Err(anyhow!("unknown event: {event}")),
            _ => Ok(()),
        }
    }

    #[cfg(test)]
    pub fn unseen(&self) -> Result<Vec<Value>> {
        unseen(&self.db())
    }

    /// Emits each event once, as soon as it exists, until `emit` returns false or `stop` is true.
    /// An event never marked `seen` comes back in the next call.
    pub fn listen(&self, mut emit: impl FnMut(&Value) -> bool, stop: impl Fn() -> bool) -> Result<()> {
        if self.listening.swap(true, Ordering::SeqCst) {
            return Err(anyhow!("another listener is already connected"));
        }
        let mut last = 0;
        let result = (|| -> Result<()> {
            let mut db = self.db();
            while !stop() {
                let events: Vec<Value> = unseen(&db)?.into_iter().filter(|e| e["event"].as_i64() > Some(last)).collect();
                if events.is_empty() {
                    db = self.changed.wait_timeout(db, Duration::from_secs(60)).unwrap_or_else(|e| e.into_inner()).0;
                    continue;
                }
                drop(db);
                for event in &events {
                    if !emit(event) {
                        return Ok(());
                    }
                    last = event["event"].as_i64().unwrap_or(last);
                }
                db = self.db();
            }
            Ok(())
        })();
        self.listening.store(false, Ordering::SeqCst);
        result
    }

    /// What happens in a call. It has its own way to the agent: a busy database must not slow a conversation down.
    pub fn say_live(&self, value: Value) {
        if value["call"] == "started" {
            *self.started.lock().unwrap() = value.clone();
        }
        self.live.lock().unwrap().push_back(value);
        self.live_changed.notify_all();
    }

    /// Goes with `listen`, in another thread. What could not be emitted stays for the next listener.
    pub fn listen_live(&self, mut emit: impl FnMut(&Value) -> bool, stop: impl Fn() -> bool) {
        let mut live = self.live.lock().unwrap();
        if self.call().is_some() && !live.iter().any(|v| v["call"] == "started") {
            let mut started = self.started.lock().unwrap().clone();
            started["call"] = "started".into();
            started["resumed"] = true.into();
            live.push_front(started);
        }
        while !stop() {
            let Some(next) = live.front().cloned() else {
                live = self.live_changed.wait_timeout(live, Duration::from_secs(60)).unwrap_or_else(|e| e.into_inner()).0;
                continue;
            };
            drop(live);
            if !emit(&next) {
                return;
            }
            live = self.live.lock().unwrap();
            live.pop_front();
        }
    }

    pub fn call(&self) -> Option<Arc<Conversation>> {
        self.call.lock().unwrap().clone()
    }

    /// False when there is already one. Ends with `set_call(None)`.
    pub fn begin_call(&self) -> bool {
        !self.calling.swap(true, Ordering::SeqCst)
    }

    pub fn set_call(&self, call: Option<Arc<Conversation>>) {
        if call.is_none() && !self.has_listener() {
            self.live.lock().unwrap().clear(); // the summary of the call says it all
        }
        self.calling.store(call.is_some(), Ordering::SeqCst);
        *self.call.lock().unwrap() = call;
    }

    /// The agent's side has loaded what it needs for the call.
    pub fn agent_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
    }

    pub fn wait_for_agent(&self, limit: Duration) {
        self.ready.store(false, Ordering::SeqCst);
        let start = std::time::Instant::now();
        while !self.ready.load(Ordering::SeqCst) && start.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("agent ready after {:.1} s", start.elapsed().as_secs_f32());
    }

    pub fn has_listener(&self) -> bool {
        self.listening.load(Ordering::SeqCst)
    }

    pub fn may_send(&self) -> bool {
        self.host.may_send()
    }

    /// Wakes the listener so that it looks at its `stop` condition.
    pub fn wake(&self) {
        {
            let _db = self.db();
            self.changed.notify_all();
        }
        let _live = self.live.lock().unwrap();
        self.live_changed.notify_all();
    }

    /// Messages must be running for replies to come in, even when nothing is being sent.
    pub fn keep_messages_open(&self) {
        if self.host.may_send() {
            self.host.open_messages();
        }
    }

    pub fn report(&self, key: &str, event: Value) -> Result<()> {
        if add_event(&self.db(), key, &event, false)?.is_some() {
            self.changed.notify_all();
        }
        Ok(())
    }

    // ---- reminders

    /// Called every minute; each waiting topic is reminded about once an hour, grouped.
    pub fn remind(&self) -> Result<&'static str> {
        if !self.host.may_send() {
            return Ok("sending is switched off");
        }
        let _one = self.sending();
        if self.ingest().is_err() {
            return Ok("replies cannot be received");
        }
        self.refresh_deliveries()?;
        if self.due()?.is_empty() {
            return Ok("nothing is due");
        }
        // Slow steps are over: look again, the owner may have answered or switched sending off meanwhile.
        self.host.open_messages();
        if self.ingest().is_err() || !self.host.may_send() {
            return Ok("not now");
        }
        let due = self.due()?;
        if due.is_empty() {
            return Ok("nothing is due any more");
        }
        let lines = due.iter().map(|t| {
            if t.text.chars().count() <= 200 { format!("• {}", t.text) } else { format!("• {}…", t.text.chars().take(199).collect::<String>()) }
        });
        let text = std::iter::once(self.reminder.clone()).chain(lines).collect::<Vec<_>>().join("\n");
        let result = self.dispatch(&text, &due.iter().map(|t| t.id).collect::<Vec<_>>())?;
        self.report_problem(result["send"].as_i64().unwrap_or_default())?;
        Ok("reminded")
    }

    /// Topics to put in a reminder now; empty unless at least one has waited long enough.
    fn due(&self) -> Result<Vec<Topic>> {
        let (db, now) = (self.db(), self.host.now());
        let mut ready = false;
        let mut group = Vec::new();
        for topic in topics(&db, "waiting")? {
            let last = last_send(&db, topic.id)?;
            let age = now - last.as_ref().map_or(topic.asked_at, |s| s.at);
            ready |= age >= patience(&db, last.as_ref())?;
            if age >= GROUP_AFTER {
                group.push(topic);
            }
        }
        Ok(if ready { group } else { Vec::new() })
    }

    fn refresh_deliveries(&self) -> Result<()> {
        let pending = {
            let db = self.db();
            let mut all = std::collections::BTreeMap::new();
            for topic in topics(&db, "waiting")? {
                if let Some(send) = last_send(&db, topic.id)? {
                    all.insert(send.id, send);
                }
            }
            all
        };
        for (id, send) in pending {
            if let Some(guid) = send.guid.filter(|_| !matches!(send.state.as_str(), "delivered" | "failed")) {
                self.refresh(id, &guid)?;
            }
            self.report_problem(id)?;
        }
        Ok(())
    }

    fn report_problem(&self, send: i64) -> Result<()> {
        let s = self.db().query_row("SELECT * FROM sends WHERE id=?", [send], sent)?;
        let kind = match s.state.as_str() {
            "failed" | "uncertain" => s.state.as_str(),
            "delivered" => return Ok(()),
            _ if self.host.now() - s.at >= REMIND_EVERY => "undelivered",
            _ => return Ok(()),
        };
        self.report(&format!("send:{send}:{kind}"), json!({"type": format!("send_{kind}"), "text": s.text, "error": s.error}))
    }

    pub fn status(&self) -> Result<Value> {
        let _ = self.ingest();
        let may_send = self.host.may_send();
        let db = self.db();
        let list = |state| -> Result<Value> {
            Ok(topics(&db, state)?.iter().map(|t| json!({"id": t.id, "text": t.text, "asked_at": iso(t.asked_at)})).collect())
        };
        let last = db.query_row("SELECT * FROM sends ORDER BY id DESC LIMIT 1", [], sent).optional()?;
        Ok(json!({
            "receiving": self.receiving.load(Ordering::SeqCst),
            "listening": self.listening.load(Ordering::SeqCst),
            "may_send": may_send,
            "waiting": list("waiting")?,
            "answered": list("answered")?,
            "in_call": self.calling.load(Ordering::SeqCst), // from the preparation to the end
            "unseen_events": unseen(&db)?.len(),
            "voices_to_transcribe": db.query_row("SELECT count(*) FROM voices WHERE state='waiting'", [], |r| r.get::<_, i64>(0))?,
            "last_send": last.map(|s| json!({"text": s.text, "state": s.state, "error": s.error, "sent_at": iso(s.at)})),
        }))
    }
}

fn unseen(db: &Connection) -> Result<Vec<Value>> {
    let rows: Vec<(i64, String)> = db.prepare_cached("SELECT id, data FROM events WHERE seen=0 ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    rows.into_iter().map(|(id, data)| {
        let mut event = json!({"event": id});
        if let (Value::Object(all), Value::Object(data)) = (&mut event, serde_json::from_str(&data)?) {
            all.extend(data);
        }
        Ok(event)
    }).collect()
}

fn last_send(db: &Connection, topic: i64) -> rusqlite::Result<Option<Sent>> {
    db.prepare_cached("SELECT sends.* FROM sends JOIN send_topics ON sends.id=send_id WHERE topic_id=? ORDER BY sends.id DESC LIMIT 1")?
        .query_row([topic], sent).optional()
}

/// An hour normally; much longer while messages fail or pile up for an unreachable phone.
fn patience(db: &Connection, last: Option<&Sent>) -> rusqlite::Result<f64> {
    let Some(send) = last else { return Ok(REMIND_EVERY) };
    if matches!(send.state.as_str(), "delivered" | "uncertain") {
        return Ok(REMIND_EVERY);
    }
    let reachable: i64 = db.query_row("SELECT count(*) FROM sends WHERE id>? AND state='delivered'", [send.id], |r| r.get(0))?;
    Ok(if reachable > 0 { REMIND_EVERY } else { RETRY_AFTER })
}

#[cfg(test)]
#[path = "core_tests.rs"]
pub(crate) mod tests;
