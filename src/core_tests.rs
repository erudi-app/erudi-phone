use super::*;
use crate::imessage::{Reaction, Voice};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

const OWNER: &str = "+33600000000";
const ACCOUNT: &str = "claude@example.com";

/// A world without Messages: no real message leaves during tests.
#[derive(Clone)]
pub(crate) struct World(Arc<Mutex<State>>);

type Hook = Box<dyn FnMut(&World) + Send>;

#[derive(Default)]
pub(crate) struct State {
    now: f64,
    pub(crate) off: bool,
    broken: bool,
    pub(crate) outcome: &'static str,
    sent: Vec<String>,
    delivery: HashMap<String, Vec<Delivery>>,
    newest: Option<i64>,
    inbox: Vec<Message>,
    opened: usize,
    on_open: Option<Hook>,
    pub(crate) on_send: Option<Hook>,
    pub(crate) voice: Option<Voice>,
}

impl World {
    pub(crate) fn at<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }
    fn hook(&self, take: fn(&mut State) -> &mut Option<Hook>) {
        let hook = self.at(|s| take(s).take());
        if let Some(mut hook) = hook {
            hook(self);
        }
    }
    pub(crate) fn pass(&self, seconds: f64) {
        self.at(|s| s.now += seconds);
    }
    fn sent(&self) -> Vec<String> {
        self.at(|s| s.sent.clone())
    }
    pub(crate) fn receive(&self, text: &str, change: impl FnOnce(&mut Message)) -> String {
        self.at(|s| {
            let rowid = 101 + s.inbox.len() as i64;
            let mut m = Message { rowid, guid: format!("R{rowid}"), text: text.into(), sender: OWNER.into(), account: ACCOUNT.into(), at: s.now, ..Default::default() };
            change(&mut m);
            s.inbox.push(m);
            format!("R{rowid}")
        })
    }
}

impl Phone for World {
    fn send(&self, text: &str) -> Result<String, SendError> {
        self.at(|s| s.sent.push(text.into()));
        self.hook(|s| &mut s.on_send);
        self.at(|s| match s.outcome {
            "uncertain" => Err(SendError::Uncertain("timed out".into())),
            "refused" => Err(SendError::Refused("Messages unavailable".into())),
            _ => Ok(format!("G{}", s.sent.len())),
        })
    }
    fn delivery(&self, guid: &str) -> Delivery {
        self.at(|s| match s.delivery.get_mut(guid) {
            Some(states) if states.len() > 1 => states.remove(0),
            Some(states) => states[0],
            None => Delivery::Delivered,
        })
    }
    fn messages(&self, rowid: i64, edited_after: f64) -> Result<Vec<Message>> {
        self.at(|s| if s.broken { Err(anyhow!("no access")) } else {
            Ok(s.inbox.iter().filter(|m| m.rowid > rowid || m.edited_at > edited_after).cloned().collect())
        })
    }
    fn voice(&self, _: &str) -> Result<Voice> {
        self.at(|s| s.voice.clone().ok_or_else(|| anyhow!("no attachment")))
    }
    fn newest(&self) -> Result<i64> {
        self.at(|s| if s.broken { Err(anyhow!("no access")) } else { Ok(s.newest.unwrap_or(1000)) })
    }
}

impl Host for World {
    fn now(&self) -> f64 {
        self.at(|s| s.now)
    }
    fn sleep(&self, _: Duration) {}
    fn may_send(&self) -> bool {
        self.at(|s| !s.off)
    }
    fn open_messages(&self) {
        self.at(|s| s.opened += 1);
        self.hook(|s| &mut s.on_open);
    }
}

fn open(world: &World, db: Connection) -> Arc<Core> {
    Arc::new(Core::new(db, Box::new(world.clone()), Box::new(world.clone()), (OWNER.into(), ACCOUNT.into()), "Reminder:".into(), 100).unwrap())
}

pub(crate) fn start() -> (World, Arc<Core>) {
    let world = World(Arc::new(Mutex::new(State { now: 1_800_000_000.0, ..Default::default() })));
    let core = open(&world, Connection::open_in_memory().unwrap());
    (world, core)
}

fn ask(core: &Core, text: &str) -> Value {
    core.send(text, None, true).unwrap()
}
fn tell(core: &Core, text: &str) -> Value {
    core.send(text, None, false).unwrap()
}
fn waiting(core: &Core) -> Vec<String> {
    topics(&core.db(), "waiting").unwrap().into_iter().map(|t| t.text).collect()
}
fn events(core: &Core) -> Vec<Value> {
    core.ingest().unwrap();
    core.unseen().unwrap()
}
fn kinds(core: &Core) -> Vec<String> {
    core.unseen().unwrap().iter().map(|e| e["type"].as_str().unwrap().to_string()).collect()
}
fn ids(list: &Value) -> Vec<i64> {
    list.as_array().unwrap().iter().map(|t| t["id"].as_i64().unwrap()).collect()
}

// ---- sending

#[test]
fn a_delivered_question_waits_for_an_answer() {
    let (_, core) = start();
    let r = ask(&core, "Ship it?");
    assert_eq!((r["state"].as_str(), r["topic"].as_i64()), (Some("delivered"), Some(1)));
    assert_eq!(waiting(&core), ["Ship it?"]);
}

#[test]
fn plain_information_waits_for_nothing() {
    let (_, core) = start();
    assert!(tell(&core, "Done.").get("topic").is_none());
    assert!(waiting(&core).is_empty());
}

#[test]
fn nothing_leaves_when_switched_off() {
    let (world, core) = start();
    world.at(|s| s.off = true);
    assert_eq!(core.send("Ship it?", None, true).unwrap_err().0, Refusal::Suspended);
    assert_eq!((world.sent().len(), world.at(|s| s.opened), waiting(&core).len()), (0, 0, 0));
}

#[test]
fn switched_off_while_messages_opens() {
    let (world, core) = start();
    world.at(|s| s.on_open = Some(Box::new(|w| w.at(|s| s.off = true))));
    assert_eq!(core.send("Ship it?", None, true).unwrap_err().0, Refusal::Suspended);
    assert_eq!((world.sent().len(), waiting(&core).len()), (0, 0));
}

#[test]
fn a_failure_leaves_no_question_open() {
    let (world, core) = start();
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Failed(22)]));
    let r = ask(&core, "Ship it?");
    assert_eq!((r["state"].as_str(), r["error"].as_i64()), (Some("failed"), Some(22)));
    world.at(|s| s.outcome = "refused");
    assert_eq!(ask(&core, "And now?")["state"], "failed");
    assert!(waiting(&core).is_empty());
}

#[test]
fn waits_for_delivery() {
    let (world, core) = start();
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Sent, Delivery::Pending, Delivery::Delivered]));
    assert_eq!(tell(&core, "A")["state"], "delivered");
}

#[test]
fn an_uncertain_send_is_not_repeated_and_the_agent_is_told() {
    let (world, core) = start();
    world.at(|s| s.outcome = "uncertain");
    assert_eq!(ask(&core, "Ship it?")["state"], "uncertain");
    world.at(|s| s.outcome = "");
    world.pass(1800.0);
    core.remind().unwrap();
    assert_eq!((world.sent().len(), kinds(&core)), (1, vec!["send_uncertain".to_string()]));
    world.pass(1801.0);
    core.remind().unwrap();
    assert!(world.sent()[1].starts_with("Reminder:"));
}

#[test]
fn a_crash_while_sending_reads_as_uncertain() {
    let (world, core) = start();
    world.at(|s| s.on_send = Some(Box::new(|_| panic!("crash"))));
    let other = core.clone();
    assert!(std::thread::spawn(move || ask(&other, "Ship it?")).join().is_err());
    world.pass(3601.0);
    core.remind().unwrap();
    assert!(kinds(&core).contains(&"send_uncertain".to_string()));
}

#[test]
fn an_answer_after_a_restart_in_the_middle_of_a_send_settles_the_question() {
    let world = World(Arc::new(Mutex::new(State { now: 1_800_000_000.0, ..Default::default() })));
    let dir = tempfile::tempdir().unwrap();
    let db = || Connection::open(dir.path().join("db")).unwrap();
    let core = open(&world, db());
    world.at(|s| s.on_send = Some(Box::new(|_| panic!("crash"))));
    assert!(std::thread::spawn(move || ask(&core, "Ship it?")).join().is_err());
    let core = open(&world, db());
    world.pass(5.0);
    world.receive("Yes", |_| ());
    assert_eq!(ids(&events(&core)[0]["topics"]), [1]);
}

#[test]
fn messages_is_kept_open_unless_switched_off() {
    let (world, core) = start();
    core.keep_messages_open();
    world.at(|s| s.off = true);
    core.keep_messages_open();
    assert_eq!(world.at(|s| s.opened), 1);
}

#[test]
fn an_uncertain_send_is_settled_by_the_conversation() {
    let (world, core) = start();
    world.at(|s| s.outcome = "uncertain");
    ask(&core, "A");
    world.receive("A", |m| (m.from_me, m.guid, m.at) = (true, "OLD".into(), m.at - 3600.0));
    core.ingest().unwrap();
    let guid = || core.db().query_row("SELECT guid FROM sends", [], |r| r.get::<_, Option<String>>(0)).unwrap();
    assert_eq!(guid(), None);
    world.receive("A", |m| (m.from_me, m.guid) = (true, "REAL".into()));
    core.ingest().unwrap();
    assert_eq!(guid().as_deref(), Some("REAL"));
}

#[test]
fn a_runaway_loop_is_stopped() {
    let (world, core) = start();
    ask(&core, "A");
    assert_eq!(core.send("A", None, true).unwrap_err().0, Refusal::Loop);
    world.pass(61.0);
    ask(&core, "A");
    let refused = (0..50).filter(|i| core.send(&format!("m{i}"), None, true).is_err()).count();
    assert_eq!((refused, world.sent().len()), (32, 20));
}

#[test]
fn bad_requests_send_nothing() {
    let (world, core) = start();
    assert_eq!(core.send("x", Some(99), true).unwrap_err().0, Refusal::Failed);
    assert_eq!(core.send(" \u{1b} ", None, true).unwrap_err().0, Refusal::Failed);
    assert!(core.set_topic(42, "closed").is_err() && core.seen(42).is_err());
    assert!(world.sent().is_empty());
}

#[test]
fn control_characters_are_removed() {
    let (world, core) = start();
    ask(&core, "\u{1b}[1mShip it?\0\nYes\tno");
    assert_eq!(world.sent(), ["[1mShip it?\nYes\tno"]);
}

#[test]
fn a_follow_up_puts_the_question_back_to_waiting() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    world.pass(10.0);
    world.receive("which one?", |_| ());
    core.ingest().unwrap();
    assert!(waiting(&core).is_empty());
    world.pass(10.0);
    assert_eq!(core.send("Monday's.", Some(1), true).unwrap()["topic"], 1);
    assert_eq!(waiting(&core), ["Ship it?"]);
}

// ---- receiving

#[test]
fn a_reply_becomes_an_event_and_stops_reminders() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    world.pass(60.0);
    world.receive("Yes", |_| ());
    let all = events(&core);
    assert_eq!((all.len(), all[0]["type"].as_str(), all[0]["text"].as_str(), ids(&all[0]["topics"])), (1, Some("reply"), Some("Yes"), vec![1]));
    world.pass(7200.0);
    core.remind().unwrap();
    assert_eq!((world.sent().len(), events(&core).len()), (1, 1));
}

#[test]
fn messages_from_before_the_installation_are_ignored() {
    let (world, core) = start();
    world.receive("old", |m| m.rowid = 99);
    assert!(events(&core).is_empty());
}

#[test]
fn a_message_that_appears_late_is_not_skipped() {
    let (world, core) = start();
    world.receive("second", |m| m.rowid = 110);
    core.ingest().unwrap();
    world.receive("first", |m| m.rowid = 105);
    assert_eq!(events(&core).len(), 2);
}

#[test]
fn other_people_and_other_accounts_are_ignored() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    world.pass(5.0);
    world.receive("yes", |m| m.sender = "+33611111111".into());
    world.receive("yes", |m| m.account = OWNER.into());
    world.receive("yes", |m| m.from_me = true);
    assert!(events(&core).is_empty());
    assert_eq!(waiting(&core).len(), 1);
}

#[test]
fn a_quoted_reply_settles_only_its_question() {
    let (world, core) = start();
    ask(&core, "A?");
    ask(&core, "B?");
    world.pass(5.0);
    world.receive("yes", |m| m.quoted = Some("G1".into()));
    let e = &events(&core)[0];
    assert_eq!((ids(&e["topics"]), ids(&e["still_waiting"])), (vec![1], vec![2]));
}

#[test]
fn quoting_plain_information_settles_nothing() {
    let (world, core) = start();
    tell(&core, "Done.");
    ask(&core, "Ship it?");
    world.pass(5.0);
    world.receive("thanks", |m| m.quoted = Some("G1".into()));
    assert!(ids(&events(&core)[0]["topics"]).is_empty());
    assert_eq!(waiting(&core).len(), 1);
}

#[test]
fn free_text_settles_everything_and_reopening_resumes_reminders() {
    let (world, core) = start();
    ask(&core, "A?");
    ask(&core, "B?");
    world.pass(5.0);
    world.receive("yes", |_| ());
    assert_eq!(ids(&events(&core)[0]["topics"]), [1, 2]);
    core.set_topic(2, "waiting").unwrap();
    world.pass(3601.0);
    core.remind().unwrap();
    assert_eq!(world.sent()[2], "Reminder:\n• B?");
}

#[test]
fn words_typed_before_the_question_settle_nothing() {
    let (world, core) = start();
    let other = core.clone();
    // While the question is leaving, an older message is read by another thread.
    world.at(|s| s.on_send = Some(Box::new(move |w| {
        w.pass(20.0);
        w.receive("ok thanks", |m| m.at -= 5.0);
        other.ingest().unwrap();
    })));
    ask(&core, "Drop the database?");
    world.receive("ok", |m| m.at -= 5.0);
    assert_eq!(events(&core).len(), 2);
    assert_eq!(waiting(&core).len(), 1);
}

#[test]
fn a_reaction_is_an_answer_but_removing_it_is_not() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    world.pass(5.0);
    let like = |added| Some(Reaction { kind: "like".into(), target: "G1".into(), added });
    world.receive("", |m| m.reaction = like(false));
    assert!(events(&core).is_empty());
    world.receive("Liked “Ship it?”", |m| m.reaction = like(true));
    let e = &events(&core)[0];
    assert_eq!((e["type"].as_str(), e["reaction"].as_str(), ids(&e["topics"])), (Some("reaction"), Some("like"), vec![1]));
    assert_eq!(e["text"], "", "Messages writes a sentence that quotes us: it is not something the owner said");
}

fn texts(core: &Core) -> Vec<(String, String)> {
    events(core).iter().map(|e| (e["type"].as_str().unwrap().into(), e["text"].as_str().unwrap().into())).collect()
}

#[test]
fn every_correction_is_reported_even_back_and_forth() {
    let (world, core) = start();
    world.receive("Yes", |_| ());
    core.ingest().unwrap();
    for text in ["No", "Yes", "No", ""] {
        world.pass(10.0);
        world.at(|s| (s.inbox[0].text, s.inbox[0].edited_at, s.inbox[0].unsent) = (text.into(), s.now, text.is_empty()));
        core.ingest().unwrap();
        core.ingest().unwrap();
    }
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(texts(&core), [pair("reply", "Yes"), pair("edited", "No"), pair("edited", "Yes"), pair("edited", "No"), pair("unsent", "")]);
}

#[test]
fn a_correction_made_during_a_long_stop_is_found() {
    let (world, core) = start();
    world.receive("Yes", |_| ());
    core.ingest().unwrap();
    world.at(|s| (s.inbox[0].text, s.inbox[0].edited_at) = ("No".into(), s.now + 60.0));
    for _ in 0..80 {
        world.receive("more", |_| ());
    }
    world.pass(5.0 * 86_400.0);
    assert!(texts(&core).contains(&("edited".into(), "No".into())));
}

#[test]
fn a_message_changed_before_we_saw_it() {
    let (world, core) = start();
    world.receive("No", |m| m.edited_at = m.at + 1.0);
    world.receive("", |m| (m.edited_at, m.unsent) = (m.at + 1.0, true));
    world.receive("", |m| (m.edited_at, m.attachments) = (m.at + 1.0, 1));
    core.ingest().unwrap();
    assert_eq!(texts(&core).iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(), ["No", ""]);
}

#[test]
fn a_row_still_being_written_is_read_again_later() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    world.pass(1.0);
    world.receive("", |_| ());
    assert!(events(&core).is_empty());
    world.at(|s| s.inbox[0].text = "Yes".into());
    assert_eq!(texts(&core), [("reply".to_string(), "Yes".to_string())]);
    world.receive("", |m| m.unreadable = true);
    world.pass(16.0);
    assert_eq!(events(&core)[1]["unreadable"], true);
}

#[test]
fn a_replaced_history_is_reported_and_not_replayed() {
    let (world, core) = start();
    world.receive("Yes", |_| ());
    core.ingest().unwrap();
    world.at(|s| (s.newest, s.inbox) = (Some(40), Vec::new()));
    core.ingest().unwrap();
    assert_eq!(kinds(&core), ["reply", "history_replaced"]);
    world.receive("new", |m| (m.rowid, m.guid) = (41, "N".into()));
    world.at(|s| s.newest = Some(41));
    core.ingest().unwrap();
    assert_eq!(events(&core).last().unwrap()["text"], "new");
}

#[test]
fn attachments_are_reported() {
    let (world, core) = start();
    world.receive("", |m| m.attachments = 2);
    assert_eq!(events(&core)[0]["attachments"], 2);
}

// ---- voice messages

#[test]
fn a_voice_message_is_one_event_with_its_transcript() {
    let (world, core) = start();
    ask(&core, "Ship it?");
    ask(&core, "And that?");
    core.set_topic(2, "closed").unwrap();
    world.pass(5.0);
    let guid = world.receive("", |m| (m.voice, m.attachments) = (true, 1));
    assert!(events(&core).is_empty());
    assert!(waiting(&core).is_empty(), "it is an answer already: no reminder while it is being transcribed");
    core.ingest().unwrap();
    core.transcribed(&guid, " Yes, ship it. ", "whisper").unwrap();
    let all = events(&core);
    let e = &all[0];
    assert_eq!((all.len(), e["type"].as_str(), e["text"].as_str(), ids(&e["topics"])), (1, Some("voice"), Some("Yes, ship it."), vec![1]));
    assert!(e["note"].as_str().unwrap().contains("may contain errors") && e.get("transcript").is_none());
    assert_eq!((e["transcribed_by"].as_str(), core.next_voice().unwrap()), (Some("whisper"), None));
}

#[test]
fn a_slow_transcript_is_announced_first() {
    let (world, core) = start();
    let guid = world.receive("", |m| m.voice = true);
    core.ingest().unwrap();
    world.pass(ANNOUNCE_AFTER - 1.0);
    assert!(events(&core).is_empty());
    world.pass(1.0);
    let first = events(&core)[0].clone();
    assert_eq!((first["type"].as_str(), first["transcript"].as_str()), (Some("voice"), Some("pending")));
    world.pass(600.0);
    assert_eq!(events(&core).len(), 1);
    core.transcribed(&guid, "Yes", "whisper").unwrap();
    let second = events(&core)[1].clone();
    assert_eq!((second["type"].as_str(), second["text"].as_str(), &second["voice_event"]), (Some("transcript"), Some("Yes"), &first["event"]));
    assert!(second["note"].is_string());
}

#[test]
fn a_voice_message_survives_a_restart_before_its_transcript() {
    let world = World(Arc::new(Mutex::new(State { now: 1_800_000_000.0, ..Default::default() })));
    let dir = tempfile::tempdir().unwrap();
    let db = || Connection::open(dir.path().join("db")).unwrap();
    let guid = world.receive("", |m| m.voice = true);
    open(&world, db()).ingest().unwrap();
    let core = open(&world, db());
    core.ingest().unwrap();
    assert_eq!(core.next_voice().unwrap().as_ref(), Some(&guid));
    core.transcribed(&guid, "Yes", "apple").unwrap();
    assert_eq!(events(&core)[0]["text"], "Yes");
}

#[test]
fn a_voice_message_that_cannot_be_transcribed_is_given_up_after_three_tries() {
    for (wait, expected) in [(0.0, vec!["voice"]), (ANNOUNCE_AFTER, vec!["voice", "transcript_failed"])] {
        let (world, core) = start();
        let guid = world.receive("", |m| m.voice = true);
        core.ingest().unwrap();
        world.pass(wait);
        core.ingest().unwrap();
        for _ in 0..2 {
            core.transcription_failed(&guid, "broken").unwrap();
            assert!(core.next_voice().unwrap().is_none());
            world.pass(61.0);
            assert!(core.next_voice().unwrap().is_some());
        }
        core.transcription_failed(&guid, "broken").unwrap();
        let last = core.unseen().unwrap().pop().unwrap();
        assert_eq!((core.next_voice().unwrap(), kinds(&core), last["error"].as_str()), (None, expected.iter().map(|s| s.to_string()).collect(), Some("broken")));
    }
}

#[test]
fn a_failed_voice_message_is_remembered_until_one_works() {
    let (world, core) = start();
    assert!(!core.voice_failed().unwrap());
    for (works, failed) in [(false, true), (true, false)] {
        world.pass(1.0);
        let guid = world.receive("", |m| m.voice = true);
        core.ingest().unwrap();
        if works {
            core.transcribed(&guid, "Yes", "whisper").unwrap();
        } else {
            (0..3).for_each(|_| core.transcription_failed(&guid, "broken").unwrap());
        }
        assert_eq!(core.voice_failed().unwrap(), failed);
    }
}

#[test]
fn a_failed_voice_message_does_not_ring_for_ever() {
    let (world, core) = start();
    let voice = || {
        world.pass(1.0);
        let guid = world.receive("", |m| m.voice = true);
        core.ingest().unwrap();
        guid
    };
    let lost = voice();
    world.pass(VOICE_FILE + 1.0);
    core.voice_missing(&lost).unwrap();
    assert!(!core.voice_failed().unwrap(), "no sound ever came: Whisper could not have helped");
    let guid = voice();
    (0..3).for_each(|_| core.transcription_failed(&guid, "broken").unwrap());
    voice();
    assert!(core.voice_failed().unwrap(), "the next one is not read yet: it says nothing");
    world.pass(86_401.0);
    assert!(!core.voice_failed().unwrap(), "a day later, it is an old story");
}

#[test]
fn a_voice_message_without_audio_does_not_hold_up_the_next_one() {
    let (world, core) = start();
    let stuck = world.receive("", |m| m.voice = true);
    let good = world.receive("", |m| m.voice = true);
    core.ingest().unwrap();
    assert_eq!(core.next_voice().unwrap().as_ref(), Some(&stuck));
    core.voice_missing(&stuck).unwrap();
    assert_eq!(core.next_voice().unwrap().as_ref(), Some(&good));
    core.transcribed(&good, "Yes", "whisper").unwrap();
    assert_eq!(core.next_voice().unwrap(), None);
    world.pass(21.0);
    assert_eq!(core.next_voice().unwrap().as_ref(), Some(&stuck));
    world.pass(3600.0);
    core.voice_missing(&stuck).unwrap();
    assert_eq!((core.next_voice().unwrap(), kinds(&core).pop().unwrap().as_str()), (None, "voice"));
}

// ---- reminders

#[test]
fn reminders_are_hourly_and_grouped() {
    let (world, core) = start();
    ask(&core, "A?");
    ask(&core, "B?");
    world.pass(3500.0);
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 2);
    for n in [3, 4] {
        world.pass(3601.0);
        core.remind().unwrap();
        core.remind().unwrap();
        assert_eq!((world.sent().len(), world.sent().last().unwrap().as_str()), (n, "Reminder:\n• A?\n• B?"));
    }
}

#[test]
fn switched_off_then_on_sends_one_reminder() {
    let (world, core) = start();
    ask(&core, "A?");
    world.pass(9.0 * 3600.0);
    world.at(|s| s.off = true);
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 1);
    world.at(|s| s.off = false);
    core.remind().unwrap();
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 2);
}

#[test]
fn no_pile_up_while_the_phone_is_unreachable() {
    let (world, core) = start();
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Sent]));
    ask(&core, "A?");
    world.pass(7200.0);
    core.remind().unwrap();
    core.remind().unwrap();
    assert_eq!((world.sent().len(), kinds(&core)), (1, vec!["send_undelivered".to_string()]));
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Delivered]));
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 2);
}

#[test]
fn a_lost_message_does_not_block_once_the_phone_is_reachable() {
    let (world, core) = start();
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Sent]));
    ask(&core, "A?");
    tell(&core, "Info");
    world.pass(3601.0);
    core.remind().unwrap();
    assert!(world.sent().last().unwrap().contains("A?"));
}

#[test]
fn a_late_failure_is_reported_once_and_retried_much_later() {
    let (world, core) = start();
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Sent]));
    ask(&core, "A?");
    world.at(|s| s.delivery.insert("G1".into(), vec![Delivery::Failed(22)]));
    world.pass(3601.0);
    core.remind().unwrap();
    core.remind().unwrap();
    let all = core.unseen().unwrap();
    assert_eq!((world.sent().len(), all.len(), all[0]["type"].as_str(), all[0]["error"].as_i64()), (1, 1, Some("send_failed"), Some(22)));
    world.pass(RETRY_AFTER);
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 2);
}

#[test]
fn an_unrelated_failure_does_not_stop_reminders() {
    let (world, core) = start();
    ask(&core, "A?");
    world.at(|s| s.outcome = "refused");
    tell(&core, "Info");
    world.at(|s| s.outcome = "");
    world.pass(3601.0);
    core.remind().unwrap();
    assert!(world.sent().last().unwrap().contains("A?"));
}

#[test]
fn other_messages_do_not_postpone_reminders() {
    let (world, core) = start();
    ask(&core, "A?");
    for i in 0..3 {
        world.pass(1100.0);
        tell(&core, &format!("Info {i}"));
        ask(&core, &format!("Question {i}"));
    }
    world.pass(400.0);
    core.remind().unwrap();
    let last = world.sent().pop().unwrap();
    assert!(last.starts_with("Reminder:") && last.contains("A?") && !last.contains("Question 2"), "{last}");
}

#[test]
fn a_reply_arriving_at_the_last_moment_prevents_the_reminder() {
    let (world, core) = start();
    ask(&core, "A?");
    world.pass(3601.0);
    world.at(|s| s.on_open = Some(Box::new(|w| { w.receive("yes", |_| ()); })));
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 1);
}

#[test]
fn switching_off_at_the_last_moment_prevents_the_reminder() {
    let (world, core) = start();
    ask(&core, "A?");
    world.pass(3601.0);
    world.at(|s| s.on_open = Some(Box::new(|w| w.at(|s| s.off = true))));
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 1);
}

#[test]
fn no_reminder_while_replies_cannot_be_received() {
    let (world, core) = start();
    ask(&core, "A?");
    core.ingest().unwrap();
    world.pass(3601.0);
    world.at(|s| s.broken = true);
    core.remind().unwrap();
    core.remind().unwrap();
    assert_eq!((world.sent().len(), kinds(&core)), (1, vec!["receiving_down".to_string()]));
    assert_eq!(core.status().unwrap()["receiving"], false);
    world.at(|s| s.broken = false);
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 2);
}

#[test]
fn closing_stops_reminders() {
    let (world, core) = start();
    ask(&core, "A?");
    core.set_topic(1, "closed").unwrap();
    world.pass(7200.0);
    core.remind().unwrap();
    assert_eq!(world.sent().len(), 1);
}

#[test]
fn a_long_question_is_cut_in_the_reminder() {
    let (world, core) = start();
    ask(&core, &"é".repeat(300));
    world.pass(3601.0);
    core.remind().unwrap();
    assert_eq!(world.sent()[1].chars().filter(|c| *c == 'é').count(), 199);
}

// ---- listening

struct Listener {
    events: mpsc::Receiver<Value>,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

fn listen(core: &Arc<Core>) -> Listener {
    let (tx, events) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (c, s) = (core.clone(), stop.clone());
    let thread = std::thread::spawn(move || c.listen(|e| tx.send(e.clone()).is_ok(), || s.load(Ordering::SeqCst)).unwrap());
    let deadline = Instant::now() + Duration::from_secs(3);
    while !core.listening.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    Listener { events, stop, thread }
}

impl Listener {
    fn next(&self) -> Value {
        self.events.recv_timeout(Duration::from_secs(3)).expect("nothing woke the listener")
    }
    fn end(self, core: &Core) -> usize {
        self.stop.store(true, Ordering::SeqCst);
        core.wake();
        self.thread.join().unwrap();
        self.events.try_iter().count()
    }
}

#[test]
fn every_event_wakes_the_same_listener_once() {
    let (world, core) = start();
    let listener = listen(&core);
    for text in ["one", "two", "three"] {
        world.receive(text, |_| ());
        core.ingest().unwrap();
        assert_eq!(listener.next()["text"], text);
    }
    core.report("k", json!({"type": "send_failed"})).unwrap();
    assert_eq!(listener.next()["type"], "send_failed");
    let guid = world.receive("", |m| m.voice = true);
    core.ingest().unwrap();
    world.pass(ANNOUNCE_AFTER);
    core.ingest().unwrap();
    assert_eq!(listener.next()["type"], "voice");
    core.transcribed(&guid, "x", "whisper").unwrap();
    assert_eq!(listener.next()["type"], "transcript");
    assert_eq!(listener.end(&core), 0);
}

#[test]
fn an_event_comes_back_until_it_is_seen() {
    let (world, core) = start();
    world.receive("Yes", |_| ());
    core.ingest().unwrap();
    let mut event = Value::Null;
    for _ in 0..2 {
        let listener = listen(&core);
        event = listener.next();
        listener.end(&core);
    }
    core.seen(event["event"].as_i64().unwrap()).unwrap();
    let listener = listen(&core);
    assert_eq!(listener.end(&core), 0);
}

#[test]
fn only_one_listener() {
    let (_, core) = start();
    let listener = listen(&core);
    assert_eq!(core.status().unwrap()["listening"], true);
    assert!(core.listen(|_| true, || true).is_err());
    listener.end(&core);
    assert_eq!(core.status().unwrap()["listening"], false);
}

// ---- moving from the first version

#[test]
fn takes_over_the_previous_database() {
    let world = World(Arc::new(Mutex::new(State { now: 1_800_000_000.0, ..Default::default() })));
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("
        CREATE TABLE topics(id INTEGER PRIMARY KEY, text TEXT, state TEXT, asked_at REAL);
        CREATE TABLE sends(id INTEGER PRIMARY KEY, guid TEXT, text TEXT, state TEXT, error INTEGER, sent_at REAL);
        CREATE TABLE send_topics(send_id INTEGER, topic_id INTEGER);
        CREATE TABLE events(id INTEGER PRIMARY KEY, key TEXT UNIQUE, data TEXT, seen INTEGER DEFAULT 0);
        CREATE TABLE voices(guid TEXT PRIMARY KEY, event INTEGER, state TEXT, tries INTEGER DEFAULT 0, since REAL, next_try REAL DEFAULT 0);
        INSERT INTO topics VALUES(4,'Ship it?','waiting',1799999000); INSERT INTO sends VALUES(9,'G9','Ship it?','delivered',0,1799999000);
        INSERT INTO send_topics VALUES(9,4); INSERT INTO events VALUES(1,'R101:reply','{\"type\":\"reply\"}',1),(2,'R102:reply','{\"type\":\"reply\"}',1);").unwrap();
    world.receive("already handled", |_| ());
    world.receive("", |m| m.voice = true); // reported as a plain reply back then
    world.receive("new", |m| m.quoted = Some("G9".into()));
    let core = open(&world, db);
    let all = events(&core);
    assert_eq!((all.len(), all[0]["text"].as_str(), ids(&all[0]["topics"])), (1, Some("new"), vec![4]));
}

#[test]
fn words_of_a_call_wait_for_the_next_listener_when_one_goes_away() {
    let (_world, core) = start();
    for n in 1..=3 {
        core.say_live(json!({"n": n}));
    }
    let mut seen = Vec::new();
    core.listen_live(|v| { seen.push(v["n"].as_i64()); seen.len() < 2 }, || false);
    core.listen_live(|v| { seen.push(v["n"].as_i64()); seen.len() < 4 }, || false);
    assert_eq!(seen, [Some(1), Some(2), Some(2), Some(3)], "the one that was not received comes again");
}
