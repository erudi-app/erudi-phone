//! A live conversation: listens, transcribes, passes the words on, and says the answers as they are written.

use crate::ear::{Ear, Heard};
use crate::speaker::{Player, Sentences};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Said when the agent has been silent for that long. It is asked to announce its own searches: this is the safety net.
/// Counted from the last sound: the small words have been said by then.
const FILLERS_AFTER: [f32; 3] = [5.0, 15.0, 40.0];
const FILLERS: [&str; 3] = ["One moment, let me check.", "Still looking.", "Still here, this is taking a while."];

/// Words of someone who listens, not of someone who wants to speak.
fn only_listening(text: &str) -> bool {
    let text = text.to_lowercase().replace("d'accord", "ok").replace("d’accord", "ok");
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).peekable();
    words.peek().is_some() && words.all(|w| matches!(w, "ok" | "okay" | "ah" | "hum" | "hein") || w.chars().all(|c| matches!(c, 'm' | 'h')))
}

/// Half a second: enough when the sentence sounds finished.
const PATIENCE: Duration = Duration::from_millis(480);

/// The small words always start after this much silence: not in a short pause, and never a second and a half later.
/// Whether the sentence is really over is not needed: they stop as soon as the owner goes on.
const SMALL_AFTER: Duration = Duration::from_millis(1000);
/// Shorter than this, it may be a noise taken for words: no small words after it.
const REAL_WORDS: Duration = Duration::from_millis(500);

/// When the owner has asked to wait: they are called once after this long, then the call ends after as long again.
const AWAY_FOR: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// How the agent says that the owner has asked it to wait. It understands that however it is put.
pub const WAIT_MARK: &str = "[wait]";
const AWAY_WORDS: [&str; 2] = ["Are you back?", "I'll hang up for now. Call me whenever you like."];
/// Words heard while waiting put the hanging up off for that long, until the agent has said whether they were for it.
const UNDECIDED: Duration = Duration::from_secs(120);

/// The owner asked to wait.
struct Away {
    since: Instant,
    /// They have been called since.
    called: bool,
    /// Something was heard, and the agent has not answered yet.
    heard: Option<Instant>,
}

impl Away {
    fn new() -> Self {
        Self { since: Instant::now(), called: false, heard: None }
    }
}

/// Stopped in the middle, as far as the words tell.
fn trailing(text: &str) -> bool {
    let text = text.trim_end();
    text.is_empty() || text.ends_with([',', '\u{2026}']) || text.ends_with("..")
}

/// Someone telling a story puts full stops everywhere. Past this much voice, or once they have been cut short, a full stop needs a longer silence.
/// Seen on a real call: 8 turns out of 18 were passed on too early, up to four times in a row. A question still gets its answer at once.
const STORY: Duration = Duration::from_secs(6);
const MORE_PATIENCE: Duration = Duration::from_millis(950);

fn may_go_on(words: &str, quiet: Duration, voiced: Duration, cut_short: bool) -> bool {
    (cut_short || voiced >= STORY) && quiet < MORE_PATIENCE && !words.trim_end().ends_with('?')
}

/// Has the owner finished? `ended` is what the voice and the meaning say (nothing when unknown), the final mark is a second opinion.
/// A mistake is cheap: nothing is heard of the answer for another second, and if they go on the pieces are put back together.
fn has_finished(words: Option<&str>, ended: Option<bool>, quiet: Duration) -> bool {
    match (words, ended) {
        (None, _) => true,
        // Seen on real calls: the voice sounds done, but the words stop at "from your,".
        (Some(words), Some(true)) => finished(words) || quiet >= PATIENCE * 3,
        (Some(words), None) => quiet >= PATIENCE && finished(words),
        (Some(words), Some(false)) => quiet >= PATIENCE * 2 && finished(words),
    }
}

/// Seen on real calls: when the owner stops in the middle of a sentence, the transcript has no final mark.
fn finished(text: &str) -> bool {
    let text = text.trim_end_matches(['"', '»', ' ', '\u{a0}']);
    text.is_empty() || (text.ends_with(['.', '!', '?']) && !text.ends_with("..") && !text.to_lowercase().ends_with("euh."))
}

/// Sounds, not words.
fn murmur(text: &str) -> bool {
    let text = text.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).all(|w| matches!(w, "hum" | "ah" | "euh") || w.chars().all(|c| matches!(c, 'm' | 'h')))
}

/// Short words that do ask the agent to stop.
fn wants_silence(text: &str) -> bool {
    let text = text.to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    words.len() <= 3 && words.iter().any(|w| matches!(*w, "stop" | "attends" | "attend" | "non" | "arrête" | "pause" | "wait" | "no"))
}

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Seen on real calls: what the recogniser writes when there is only a noise.
fn phantom(text: &str) -> bool {
    matches!(words_of(text).join(" ").as_str(), "thank you" | "see you later" | "oh my" | "thanks for watching")
}

/// An operator's voicemail, or a recorded greeting: it "answers" like a person. Only expressions that a machine says
/// and a person does not: "sorry, it went to voicemail" is somebody who has called back.
fn voicemail(text: &str) -> bool {
    let words = format!(" {} ", words_of(text).join(" "));
    ["transféré vers la messagerie", "transférée vers la messagerie", "transférer vers la messagerie", "que vous tentez de joindre", "que vous essayez de joindre",
        "que vous cherchez à joindre", "après le bip", "après le signal sonore", "êtes sur la messagerie", "êtes sur le répondeur", "êtes bien sur la messagerie",
        "êtes bien sur le répondeur", "votre correspondant n est pas", "been forwarded to voicemail", "been forwarded to voice mail", "been forwarded to an automated",
        "you are trying to reach", "you re trying to reach", "after the tone", "after the beep", "at the tone", "reached the voicemail", "reached the voice mailbox",
        "the number you have dialed"]
        .iter().any(|known| words.contains(&format!(" {known} ")))
}

/// A machine talks first, sometimes in several sentences. Later, the words are those of the owner.
const FIRST_WORDS: usize = 3;

/// Speech to text, and text to sound. Tests replace them.
pub trait Tools: Send + Sync {
    /// Sound of the owner's turn, as it comes.
    fn hear(&self, _samples: &[f32]) {}
    /// Text of the turn so far, given whole.
    fn recognize(&self, turn: &[f32]) -> Result<String>;
    /// Whether the owner sounds done with their sentence, when that is known.
    fn ended(&self) -> Option<bool> {
        None
    }
    fn next_turn(&self) {}
    /// What to say while the agent thinks: one take, long enough for most answers, which stops at a pause when the answer is there.
    fn aside(&self, _said: &str) -> Option<(String, Vec<f32>)> {
        None
    }
    fn say(&self, text: &str, sound: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()>;
}

/// What the agent's side sends during the call. `answer` is the number of the owner's words it replies to.
#[derive(Debug, Clone, PartialEq)]
pub enum FromAgent {
    Text { answer: u64, text: String },
    /// Nothing more is coming for now: a tool is running, or the end is near.
    Step { answer: u64 },
    Done { answer: u64 },
}

struct Turn {
    /// Number of the owner's last words. Answers to earlier ones are dropped.
    asked: u64,
    /// The agent has finished answering them.
    done: bool,
    /// Goes up when the owner starts talking: what was about to be said then is not.
    round: u64,
    /// Nothing more is being written for now.
    written: bool,
    /// Written, not yet given to the voice.
    waiting: VecDeque<String>,
    asked_at: Option<Instant>,
    fillers: usize,
    /// Small words that have begun before it was certain that the owner had finished.
    begun: Option<String>,
    /// How long it has been quiet, at the end of the owner's words.
    quiet: Duration,
    away: Option<Away>,
    /// The last words were passed on while waiting: they may not have been for us.
    overheard: bool,
    /// What the agent has written in this answer, to find its mark, and what it wrote after it: kept until they are back.
    written_text: String,
    unsaid: Vec<String>,
    /// The last words turned out to be the rest of the ones before: they had been passed on too early.
    cut_short: bool,
    /// They did not come back.
    left: bool,
    sentences: Sentences,
    /// While the owner talks: what they have not heard, including what the agent is still writing.
    held: Option<Vec<String>>,
    /// The owner is making a sound.
    talking: bool,
    /// Last words passed on, and whether they have noticed an answer since.
    said: String,
    noticed: bool,
}

pub struct Conversation {
    pub player: Arc<Player>,
    tools: Arc<dyn Tools>,
    turn: Mutex<Turn>,
    /// Tells the voice that something is waiting.
    to_say: Mutex<mpsc::Sender<()>>,
    /// Everything said by both sides, for the summary given at the end.
    log: Mutex<Vec<Value>>,
    opening: Mutex<Option<String>>,
    placed: AtomicBool,
    machine: AtomicBool,
    clock: Mutex<Option<Instant>>,
    fillers: Vec<String>,
    /// Said when they have not come back, then before hanging up.
    away_words: Vec<String>,
    tell: Box<dyn Fn(Value) + Send + Sync>,
}

impl Conversation {
    /// `tell` passes the owner's words to the agent.
    pub fn start(player: Arc<Player>, tools: Arc<dyn Tools>, opening: String, fillers: Option<Vec<String>>, away_words: Option<Vec<String>>, tell: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<()>();
        let turn = Turn { asked: 0, done: true, written: true, round: 0, waiting: VecDeque::new(), asked_at: None, fillers: 0, begun: None, quiet: Duration::ZERO, away: None, overheard: false, written_text: String::new(), unsaid: Vec::new(), cut_short: false, left: false, sentences: Sentences::default(), held: None, talking: false, said: String::new(), noticed: true };
        let this = Arc::new(Self { player, tools, turn: Mutex::new(turn), to_say: Mutex::new(tx), log: Mutex::default(), opening: Mutex::new(Some(opening).filter(|o| !o.trim().is_empty())), placed: AtomicBool::new(false), machine: AtomicBool::new(false), clock: Mutex::default(), fillers: fillers.unwrap_or_else(|| FILLERS.map(String::from).to_vec()), away_words: away_words.filter(|w| w.len() == 2).unwrap_or_else(|| AWAY_WORDS.map(String::from).to_vec()), tell });
        let voice = Arc::downgrade(&this);
        std::thread::spawn(move || {
            // Woken by new text, and often enough to follow what is being played.
            while !matches!(rx.recv_timeout(Duration::from_millis(20)), Err(mpsc::RecvTimeoutError::Disconnected)) {
                let Some(this) = voice.upgrade() else { return };
                this.say_next();
            }
        });
        this
    }

    /// Gives the voice everything that is written, in one go: it reads whole sentences much better than bits of them.
    /// The beginning goes at once; what follows is prepared while the beginning is being heard.
    fn say_next(self: &Arc<Self>) {
        let (id, text) = {
            let mut turn = self.turn.lock().unwrap();
            if turn.waiting.is_empty() {
                return;
            }
            let nothing_playing = !self.player.answering(); // small words give way
            let soon_silent = self.player.left().is_some_and(|seconds| seconds < 1.2);
            let much = turn.waiting.iter().map(String::len).sum::<usize>() > 200;
            if !(nothing_playing || soon_silent || turn.written || much) {
                return;
            }
            let text = turn.waiting.drain(..).collect::<Vec<_>>().join(" ");
            (self.player.announce(&text), text) // under the lock: an interruption cannot slip in between
        };
        self.voice(id, text);
    }

    fn voice(self: &Arc<Self>, id: u64, text: String) {
        let this = self.clone();
        std::thread::spawn(move || {
            let mut first = true;
            if let Err(e) = this.tools.say(&text, &mut |sound| {
                if std::mem::take(&mut first) {
                    this.timing("sound ready");
                }
                this.player.add(id, &sound)
            }) {
                eprintln!("voice: {e:#}");
                this.log.lock().unwrap().push(json!({"agent": text, "not_said": true}));
            }
            this.player.complete(id);
        });
    }

    /// Said even while everything else is held back.
    fn say_now(self: &Arc<Self>, text: &str) {
        self.voice(self.player.announce(text), text.into());
    }

    /// The owner asked to wait and never came back: the call can end.
    pub fn left_alone(&self) -> bool {
        let turn = self.turn.lock().unwrap();
        turn.left && !turn.talking && turn.held.is_none() && !self.player.busy()
    }

    fn call_them_back(self: &Arc<Self>) {
        let mut turn = self.turn.lock().unwrap();
        let quiet = !turn.talking && !turn.left && turn.held.is_none() && !self.player.busy();
        let Some(away) = turn.away.as_mut().filter(|a| quiet && a.since.elapsed() >= AWAY_FOR && a.heard.is_none_or(|h| h.elapsed() >= UNDECIDED)) else { return };
        let called = std::mem::replace(&mut away.called, true);
        away.since = Instant::now();
        turn.left = called;
        self.say_now(&self.away_words[called as usize]);
    }

    /// Milliseconds since the owner stopped talking, in the log of the service.
    fn timing(&self, what: &str) {
        if let Some(since) = *self.clock.lock().unwrap() {
            eprintln!("{what}: {} ms", since.elapsed().as_millis());
        }
    }

    fn queue(&self, turn: &mut Turn, text: String) {
        if let Some(held) = &mut turn.held {
            held.push(text);
        } else {
            turn.waiting.push_back(text);
            let _ = self.to_say.lock().unwrap().send(());
        }
    }

    #[allow(clippy::wrong_self_convention)] // from the agent, not a constructor
    pub fn from_agent(&self, message: FromAgent) {
        let mut turn = self.turn.lock().unwrap();
        let mut step = false;
        let already_waiting = turn.written_text.contains(WAIT_MARK);
        let mut after = String::new();
        let pieces: Vec<String> = match message {
            FromAgent::Text { answer, mut text } if answer == turn.asked => {
                turn.written_text.push_str(&text);
                if !already_waiting && let Some(mark) = turn.written_text.find(WAIT_MARK) {
                    // The mark ends in this piece, wherever the text was cut.
                    let beyond = turn.written_text.len() - (mark + WAIT_MARK.len());
                    after = text.split_off(text.len() - beyond);
                }
                turn.sentences.push(&text)
            }
            FromAgent::Step { answer } if answer == turn.asked => {
                let rest = turn.sentences.finish().into_iter().collect();
                step = true;
                rest
            }
            FromAgent::Done { answer } if answer == turn.asked => {
                turn.done = true;
                turn.asked_at = None;
                turn.sentences.finish().into_iter().collect()
            }
            _ => return,
        };
        turn.written = step || turn.done;
        if already_waiting {
            turn.unsaid.extend(pieces);
            return;
        }
        let waits = turn.written_text.contains(WAIT_MARK);
        if !pieces.is_empty() {
            if !waits {
                turn.away = None; // it talks to them again: they are back
            }
            if turn.asked_at.take().is_some() {
                self.timing("first sentence written");
            }
        }
        for piece in pieces {
            self.queue(&mut turn, piece);
        }
        if waits {
            // What comes before the mark is said now.
            if let Some(last) = turn.sentences.finish() {
                self.queue(&mut turn, last);
            }
            let later = turn.sentences.push(&after);
            turn.unsaid.extend(later);
            turn.written = true;
            turn.asked_at = None;
            let nothing_said = turn.written_text.trim_start().starts_with(WAIT_MARK);
            // Nothing to hear, and the next words are not the rest of these.
            turn.noticed |= nothing_said;
            match &mut turn.away {
                // It was not for us: they are still away, for as long as before.
                Some(away) if nothing_said => away.heard = None,
                away => *away = Some(Away::new()),
            }
        } else if step && !turn.done && turn.away.is_none() {
            turn.asked_at = Some(Instant::now());
        }
    }

    /// Runs the owner's side until `over` says the call has ended.
    pub fn listen(self: &Arc<Self>, early: &[Vec<f32>], heard: &mpsc::Receiver<Vec<f32>>, over: impl Fn() -> bool) {
        let mut ear = if cfg!(test) { Ear::default() } else { Ear::attentive() };
        let mut ready: Option<std::thread::JoinHandle<Option<String>>> = None;
        // The words, once there are some. Inside, nothing when they could not be recognised.
        let mut text: Option<Option<String>> = None;
        let mut early = early.iter();
        while !over() {
            let samples = match early.next().map_or_else(|| heard.recv_timeout(Duration::from_millis(50)), |s| Ok(s.clone())) {
                Ok(samples) => samples,
                Err(mpsc::RecvTimeoutError::Timeout) => Vec::new(),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            // In small pieces: a turn must be finished before the sound that follows it is heard.
            for part in samples.chunks(crate::ear::RATE / 50) {
                for event in ear.hear(part) {
                    match event {
                        Heard::Start => self.may_interrupt(),
                        Heard::Resumes => self.goes_on(),
                        Heard::Insists => self.interrupted(),
                        Heard::Speech(sound) => self.tools.hear(&sound),
                        // Transcribed during the pause: when it turns out to be the end, the text is already there.
                        Heard::Pause(speech) => {
                            let tools = self.tools.clone();
                            text = None;
                            ready = Some(std::thread::spawn(move || tools.recognize(&speech).inspect_err(|e| eprintln!("recognition: {e:#}")).ok()));
                        }
                        Heard::Silence(quiet) => {
                            self.turn.lock().unwrap().quiet = quiet;
                            // The words are usually there; past half a second, they are waited for.
                            if ready.as_ref().is_some_and(|r| r.is_finished() || quiet >= PATIENCE) {
                                text = Some(ready.take().and_then(|r| r.join().ok()).flatten());
                            }
                            if let Some(words) = &text
                            {
                                if let Some(words) = words.as_deref().filter(|w| !trailing(w) && ear.voiced() >= REAL_WORDS) {
                                    self.breathe_in(words, quiet);
                                }
                                let cut_short = self.turn.lock().unwrap().cut_short;
                                if words.as_deref().is_some_and(|w| may_go_on(w, quiet, ear.voiced(), cut_short)) {
                                    continue;
                                }
                                if has_finished(words.as_deref(), self.tools.ended(), quiet) {
                                    ear.finish();
                                    self.turn_over(text.take().flatten(), ear.voiced());
                                }
                            }
                        }
                        Heard::End => {
                            if let Some(last) = ready.take() {
                                text = Some(last.join().ok().flatten());
                            }
                            self.turn_over(text.take().flatten(), ear.voiced());
                        }
                    }
                }
            }
            self.fill_silence();
            self.call_them_back();
        }
        // Hung up right after the last words: nobody will answer them, but they are in the transcript.
        if let Some(speech) = ear.unfinished()
            && let Ok(text) = self.tools.recognize(&speech)
            && !text.trim().is_empty()
        {
            self.log.lock().unwrap().push(json!({"owner": text.trim(), "just_before_hanging_up": true}));
        }
    }

    /// A sound. While something is being said or prepared, it takes more than that to stop.
    fn may_interrupt(&self) {
        let mut turn = self.turn.lock().unwrap();
        turn.talking = true;
        if !self.player.answering() {
            self.player.cut(); // small words never talk over the owner
        }
        if turn.done && turn.waiting.is_empty() && !self.player.busy() {
            drop(turn);
            self.interrupted();
        } else {
            self.player.lower(true);
        }
    }

    /// They were not done after all: the small words stop at once, and others will come at the real end.
    fn goes_on(&self) {
        let mut turn = self.turn.lock().unwrap();
        if turn.begun.take().is_some() && !self.player.answering() {
            self.player.cut();
        }
    }

    /// Only when the floor was the owner's: nothing else is being said.
    fn breathe_in(&self, said: &str, quiet: Duration) {
        let mut turn = self.turn.lock().unwrap();
        if turn.away.is_some() || turn.held.is_none() || turn.begun.is_some() || self.player.busy() || self.opening.lock().unwrap().is_some() {
            return;
        }
        turn.begun = self.small_words(said, quiet);
    }

    /// Played once it has been quiet for long enough.
    fn small_words(&self, said: &str, quiet: Duration) -> Option<String> {
        let (words, mut sound) = self.tools.aside(said)?;
        let wait = SMALL_AFTER.saturating_sub(quiet).as_millis() as usize * crate::ear::RATE / 1000;
        sound.splice(0..0, std::iter::repeat_n(0.0, wait));
        self.player.aside(sound);
        Some(words)
    }

    fn turn_over(self: &Arc<Self>, text: Option<String>, voiced: Duration) {
        self.tools.next_turn();
        let unreadable = match &text {
            None => voiced >= Duration::from_millis(500),
            Some(text) => text.trim().is_empty() && voiced >= Duration::from_secs(2),
        };
        let text = text.as_deref().unwrap_or_default();
        eprintln!("heard {} words in {} ms of voice", text.split_whitespace().count(), voiced.as_millis());
        let answering = self.player.answering() || !self.turn.lock().unwrap().done;
        let noise = answering && voiced < Duration::from_millis(900) && phantom(text);
        if noise {
            self.log.lock().unwrap().push(json!({"owner": text, "taken_for_a_noise": true}));
        }
        let text = if noise { "" } else { text };
        if self.turn.lock().unwrap().held.is_none() {
            // Quick words, but real ones: "I have a question".
            // Or a short answer to a question that has just ended, or one more word while the agent is thinking.
            let (idle, done) = {
                let turn = self.turn.lock().unwrap();
                (turn.waiting.is_empty() && !self.player.answering(), turn.done)
            };
            let meant = !text.trim().is_empty() && !murmur(text) && (done || !only_listening(text));
            if wants_silence(text) || text.split_whitespace().count() > 2 || (idle && meant) {
                self.interrupted();
            } else if !text.trim().is_empty() {
                self.log.lock().unwrap().push(json!({"owner": text.trim(), "while_listening": true}));
            }
        }
        if self.turn.lock().unwrap().held.is_some() {
            self.owner_said(text, unreadable, voiced);
        }
        self.turn.lock().unwrap().talking = false;
        self.player.lower(false);
    }

    fn interrupted(&self) {
        self.keep_said();
        let mut turn = self.turn.lock().unwrap();
        if turn.held.is_some() {
            return;
        }
        turn.round += 1;
        turn.noticed |= self.player.noticed();
        let mut held = self.player.cut();
        let heard = self.player.take_said(); // the sentences before the one that was cut
        turn.noticed |= !heard.is_empty();
        self.log.lock().unwrap().extend(heard.into_iter().map(|t| json!({"agent": t})));
        held.extend(turn.waiting.drain(..));
        turn.held = Some(held);
    }

    fn owner_said(&self, text: &str, unreadable: bool, voiced: Duration) {
        let mut turn = self.turn.lock().unwrap();
        let text = text.trim();
        if turn.away.is_some() && text.is_empty() && !unreadable {
            // A noise while waiting is nobody's business. What was being said goes on.
            for piece in turn.held.take().unwrap_or_default() {
                self.queue(&mut turn, piece);
            }
            return;
        }
        turn.left = false;
        if turn.away.as_ref().is_some_and(|a| !a.called) && !turn.noticed && !turn.overheard && !text.is_empty() {
            turn.away = None; // they went on talking before they heard that we wait
        }
        let mut held = turn.held.take().unwrap_or_default();
        if !text.is_empty() {
            held.append(&mut turn.unsaid);
        }
        let begun = turn.begun.take();
        if (!held.is_empty() || !turn.done) && !unreadable && turn.away.is_none() && (text.is_empty() || only_listening(text)) {
            // A noise, or "ok": go on where it stopped.
            if !text.is_empty() {
                self.log.lock().unwrap().push(json!({"owner": text}));
            }
            for piece in held {
                self.queue(&mut turn, piece);
            }
            return;
        }
        let mut words = json!({"answer": turn.asked + 1, "said": text});
        let away = turn.away.is_some();
        let overheard = std::mem::replace(&mut turn.overheard, away);
        let mut called = false;
        if let Some(away) = &mut turn.away {
            away.heard = Some(Instant::now());
            called = away.called;
            words["waiting"] = true.into();
            words["called"] = called.into();
        }
        if !overheard && !turn.noticed && !text.is_empty() && !wants_silence(text) {
            // The answer came too early: these are the same words going on.
            turn.said = format!("{} {text}", turn.said);
            words["said"] = turn.said.clone().into();
            words["continued"] = true.into();
        } else if !held.is_empty() {
            let unheard = held.join(" ");
            self.log.lock().unwrap().push(json!({"agent": unheard, "interrupted": true}));
            words["interrupted"] = unheard.into();
        }
        if unreadable {
            words["unreadable"] = true.into();
            self.log.lock().unwrap().push(json!({"owner": Value::Null, "unreadable": true}));
        } else if !text.is_empty() {
            let mut log = self.log.lock().unwrap();
            let first = log.iter().filter(|said| said["owner"].is_string()).count() < FIRST_WORDS;
            let machine = self.placed.load(Ordering::SeqCst) && first && voicemail(text);
            log.push(json!({if machine { "machine" } else { "owner" }: text}));
            if machine {
                self.machine.store(true, Ordering::SeqCst);
                return;
            }
        }
        if let Some(opening) = self.opening.lock().unwrap().take() {
            // "Hello?", or a sound that could not be read: the message is ready, no need to think.
            if text.split_whitespace().count() <= 5 {
                let mut sentences = Sentences::default();
                let mut pieces = sentences.push(&opening);
                pieces.extend(sentences.finish());
                for piece in pieces {
                    self.queue(&mut turn, piece);
                }
                return;
            }
            words["opening_not_said"] = opening.into();
        } else if text.is_empty() && !unreadable {
            return;
        }
        if !words["continued"].is_boolean() && !text.is_empty() {
            turn.said = text.into();
        }
        turn.cut_short = words["continued"].is_boolean();
        turn.noticed = false;
        turn.asked += 1; // whatever is still coming answers something older
        turn.done = false;
        turn.written = false;
        turn.sentences = Sentences::default();
        turn.asked_at = (turn.away.is_none() || called).then(Instant::now);
        turn.written_text.clear();
        turn.fillers = 0;
        *self.clock.lock().unwrap() = Some(Instant::now());
        let small = begun.or_else(|| if voiced >= REAL_WORDS && turn.away.is_none() { self.small_words(text, turn.quiet) } else { None });
        if let Some(small) = small {
            words["just_said"] = small.into();
        }
        drop(turn); // whatever `tell` waits for must not stop the conversation
        (self.tell)(words);
    }

    fn fill_silence(&self) {
        self.keep_said();
        let mut turn = self.turn.lock().unwrap();
        let (Some(since), None, false) = (turn.asked_at, &turn.held, turn.talking) else { return };
        if self.player.busy() || !turn.waiting.is_empty() {
            turn.asked_at = Some(Instant::now()); // the silence has not begun
            return;
        }
        if let (Some(after), Some(text)) = (FILLERS_AFTER.get(turn.fillers), self.fillers.get(turn.fillers))
            && since.elapsed().as_secs_f32() >= *after
        {
            turn.fillers += 1;
            self.queue(&mut turn, text.clone());
        }
    }

    /// Waits until everything has been said, then for a silence. False if the owner talks: they are not done.
    pub fn goodbye(&self, quiet: Duration) -> bool {
        let (round, asked) = {
            let mut turn = self.turn.lock().unwrap();
            turn.asked_at = None; // nothing is being looked for
            if turn.held.is_some() {
                return false;
            }
            (turn.round, turn.asked)
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut silent_since = Instant::now();
        while silent_since.elapsed() < quiet {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
            let turn = self.turn.lock().unwrap();
            if turn.round != round || turn.asked != asked {
                return false;
            }
            if turn.talking || self.player.busy() || !turn.waiting.is_empty() {
                silent_since = Instant::now();
            }
        }
        true
    }

    fn keep_said(&self) {
        let said = self.player.take_said();
        if !said.is_empty() {
            self.turn.lock().unwrap().noticed = true;
        }
        self.log.lock().unwrap().extend(said.into_iter().map(|t| json!({"agent": t})));
    }

    /// Something the agent did not write, about the call itself.
    pub fn announce(&self, text: &str) {
        self.queue(&mut self.turn.lock().unwrap(), text.into());
    }

    /// We are the one who called: a machine may pick up.
    pub fn may_reach_a_machine(&self) {
        self.placed.store(true, Ordering::SeqCst);
    }

    /// Whether a machine picked up instead of the owner. Nothing it said was passed on, and nothing more is said to it.
    pub fn reached_voicemail(&self) -> bool {
        self.machine.load(Ordering::SeqCst)
    }

    pub fn transcript(&self) -> Vec<Value> {
        self.keep_said();
        self.log.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ear::RATE;

    /// Recognition returns the next prepared text; one word is one tenth of a second of sound.
    struct Fake(Mutex<Vec<&'static str>>);
    impl Tools for Fake {
        fn aside(&self, said: &str) -> Option<(String, Vec<f32>)> {
            // Three words of 0.3 s, with pauses of 0.2 s.
            said.contains("réfléchis").then(|| ("Ah, well, so".into(), [vec![0.25; RATE * 3 / 10], vec![0.0; RATE / 5]].concat().repeat(3)))
        }
        fn recognize(&self, _: &[f32]) -> Result<String> {
            let text = self.0.lock().unwrap().first().copied().unwrap_or_default();
            if text == "FAIL" { Err(anyhow::anyhow!("no network")) } else { Ok(text.into()) }
        }
        fn say(&self, text: &str, sound: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()> {
            sound(vec![0.5; RATE / 10 * text.split_whitespace().count()]);
            Ok(())
        }
    }

    struct Call {
        talk: Arc<Conversation>,
        told: Arc<Mutex<Vec<Value>>>,
        tools: Arc<Fake>,
        line: mpsc::Sender<Vec<f32>>,
    }

    fn call(opening: &str) -> Call {
        let (told, tools) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Fake(Mutex::default())));
        let t = told.clone();
        let talk = Conversation::start(Arc::default(), tools.clone(), opening.into(), None, None, Box::new(move |v| t.lock().unwrap().push(v)));
        let (line, heard) = mpsc::channel();
        let c = talk.clone();
        std::thread::spawn(move || c.listen(&[], &heard, || false));
        Call { talk, told, tools, line }
    }

    fn until(condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !condition() {
            assert!(Instant::now() < deadline, "it never happened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    impl Call {
        fn sound(&self, ms: usize, level: f32) {
            self.line.send((0..RATE / 1000 * ms).map(|i| (i as f32 * 0.05).sin() * level).collect()).unwrap();
        }
        fn owner(&self, text: &'static str) {
            *self.tools.0.lock().unwrap() = vec![text];
            self.sound(700, 0.004);
            self.sound(1000, 0.0);
        }
        fn hear(&self, ms: usize) {
            self.talk.player.fill(&mut vec![0.0; RATE / 1000 * ms], 1);
        }
        fn agent(&self, answer: u64, text: &str) {
            self.talk.from_agent(FromAgent::Text { answer, text: text.into() });
        }
        fn told(&self, n: usize) -> Value {
            until(|| self.told.lock().unwrap().len() >= n);
            self.told.lock().unwrap()[n - 1].clone()
        }
    }

    #[test]
    fn a_voicemail_is_not_the_owner() {
        // The first three were heard on real calls.
        for machine in ["Transféré vers la messagerie.", "transférer vers la messagerie.", "La personne que vous tentez de joindre n'est pas disponible.",
            "Bonjour, vous êtes bien sur le répondeur de Sam.", "Your call has been forwarded to voicemail.", "The person you're trying to reach is not available.",
            "Hi, it's Sam, leave me a message after the beep!"] {
            assert!(voicemail(machine), "{machine}");
        }
        for person in ["Allô ?", "Hi, were you trying to reach me?", "Who are you trying to reach?", "Sorry, it went straight to voicemail, I was in a meeting.",
            "Désolé, ça a basculé vers la messagerie.", "I can't talk, leave me a message.", "Je ne suis pas disponible, rappelle-moi.", ""] {
            assert!(!voicemail(person), "{person}");
        }
    }

    #[test]
    fn nothing_is_said_to_a_machine_and_its_words_are_not_the_owners() {
        for (before, announcement) in [(None, "Transféré vers la messagerie."), (None, "La personne que vous tentez de joindre n'est pas disponible."), (Some("Allô ?"), "Enregistrez votre message après le bip sonore.")] {
            let c = call("Tests pass. Ship it?");
            c.talk.may_reach_a_machine();
            if let Some(words) = before {
                c.owner(words);
                until(|| c.talk.player.busy());
            }
            c.owner(announcement);
            until(|| c.talk.reached_voicemail());
            assert!(c.told.lock().unwrap().is_empty(), "the agent has nobody to answer");
            assert!(before.is_some() || !c.talk.player.busy(), "the message is not for a machine");
            assert_eq!(c.talk.transcript().last().unwrap(), &json!({"machine": announcement}));
        }
    }

    #[test]
    fn an_announcement_means_nothing_when_the_owner_calls_or_later_on() {
        let c = call("");
        c.owner("La personne que vous tentez de joindre n'est pas disponible.");
        c.told(1);
        assert!(!c.talk.reached_voicemail(), "they called us");
        let c = call("");
        c.talk.may_reach_a_machine();
        for n in 1..=3 {
            c.owner("Regarde les tests du projet.");
            let answer = c.told(n)["answer"].as_u64().unwrap();
            c.agent(answer, "Je regarde.");
            c.talk.from_agent(FromAgent::Done { answer });
            until(|| c.talk.player.busy());
            c.hear(1000);
        }
        c.owner("Ajoute la phrase après le bip dans le texte.");
        c.told(4);
        assert!(!c.talk.reached_voicemail(), "it is a conversation by now");
    }

    #[test]
    fn says_the_opening_only_after_the_owner_has_spoken() {
        let c = call("Tests pass. Ship it?");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!c.talk.player.busy());
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(1000);
        assert_eq!(c.talk.transcript(), [json!({"owner": "Allô ?"}), json!({"agent": "Tests pass. Ship it?"})]);
        assert!(c.told.lock().unwrap().is_empty(), "the agent had nothing to think about");
    }

    #[test]
    fn a_real_first_answer_goes_to_the_agent_instead() {
        let c = call("Tests pass. Ship it?");
        c.owner("Là je peux pas, rappelle-moi dans dix minutes.");
        let told = c.told(1);
        assert_eq!((told["said"].as_str(), told["opening_not_said"].as_str()), (Some("Là je peux pas, rappelle-moi dans dix minutes."), Some("Tests pass. Ship it?")));
        assert!(!c.talk.player.busy());
    }

    #[test]
    fn answers_are_spoken_while_they_are_written() {
        let c = call("Hi.");
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("Et pour demain ?");
        let n = c.told(1)["answer"].as_u64().unwrap();
        c.agent(n, "Demain c'est bon. Je con");
        until(|| c.talk.player.busy());
        c.agent(n, "firme.");
        c.talk.from_agent(FromAgent::Done { answer: n });
        std::thread::sleep(Duration::from_millis(100));
        c.hear(2000);
        assert_eq!(c.talk.transcript().last().unwrap(), &json!({"agent": "Je confirme."}));
    }

    #[test]
    fn talking_over_the_agent_silences_it_and_drops_the_rest() {
        let c = call("Hi.");
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("Raconte-moi tout.");
        let first = c.told(1)["answer"].as_u64().unwrap();
        c.agent(first, "Un deux trois quatre cinq six. Sept huit neuf dix. ");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(450);
        *c.tools.0.lock().unwrap() = vec!["Stop, plus court."];
        c.sound(700, 0.004);
        until(|| !c.talk.player.busy());
        c.agent(first, "Onze douze. ");
        c.sound(1000, 0.0);
        let told = c.told(2);
        assert_eq!((told["said"].as_str(), told["interrupted"].as_str()), (Some("Stop, plus court."), Some("Un deux trois quatre cinq six. Sept huit neuf dix. Onze douze.")));
        assert!(told["answer"].as_u64().unwrap() > first);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!c.talk.player.busy(), "the end of the old answer is never said");
    }

    #[test]
    fn a_noise_does_not_lose_the_rest_of_the_answer() {
        let c = call("Hi.");
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("Raconte.");
        c.agent(c.told(1)["answer"].as_u64().unwrap(), "Un deux trois quatre. Cinq six. ");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(200);
        c.owner("");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(2000);
        let said: Vec<_> = c.talk.transcript()[3..].iter().map(|l| l["agent"].as_str().unwrap().to_string()).collect();
        assert_eq!(said.join(" "), "Un deux trois quatre. Cinq six.");
        assert_eq!(c.told.lock().unwrap().len(), 1);
    }

    /// Greets, then asks something, and returns the number of the question.
    fn asked(c: &Call) -> u64 {
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("Raconte.");
        c.told(1)["answer"].as_u64().unwrap()
    }

    #[test]
    fn a_small_ok_does_not_stop_the_answer() {
        for word in ["Ok.", "Mmh, d'accord."] {
            let c = call("Hi.");
            let n = asked(&c);
            c.agent(n, "Un deux trois quatre. Cinq ");
            until(|| c.talk.player.busy());
            std::thread::sleep(Duration::from_millis(100));
            c.hear(200);
            *c.tools.0.lock().unwrap() = vec![word];
            c.sound(700, 0.004);
            until(|| !c.talk.player.busy());
            c.agent(n, "six. Sept."); // still writing while the owner says "ok"
            c.talk.from_agent(FromAgent::Done { answer: n });
            c.sound(1000, 0.0);
            until(|| c.talk.player.busy());
            std::thread::sleep(Duration::from_millis(100));
            c.hear(3000);
            let said: Vec<_> = c.talk.transcript().iter().filter_map(|l| l["agent"].as_str().map(String::from)).collect();
            assert_eq!(said[1..].join(" "), "Un deux trois quatre. Cinq six. Sept.");
            assert_eq!(c.told.lock().unwrap().len(), 1, "nothing new to answer");
        }
    }

    #[test]
    fn a_noise_while_the_agent_thinks_does_not_lose_its_answer() {
        let c = call("Hi.");
        let n = asked(&c);
        c.owner("");
        std::thread::sleep(Duration::from_millis(50));
        c.agent(n, "Voilà. ");
        until(|| c.talk.player.busy());
    }

    #[test]
    fn the_agent_learns_everything_that_was_not_heard() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Un deux trois quatre cinq six. Quatre cinq. Six sept. ");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(450);
        c.owner("Attends, autre chose.");
        assert_eq!(c.told(2)["interrupted"], "Un deux trois quatre cinq six. Quatre cinq. Six sept.");
    }

    #[test]
    fn hangs_up_only_after_the_last_sentence_and_if_the_owner_is_silent() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Salut ! ");
        until(|| c.talk.player.busy());
        let talk = c.talk.clone();
        let end = std::thread::spawn(move || talk.goodbye(Duration::from_millis(300)));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!end.is_finished(), "the goodbye is still being said");
        c.hear(1000);
        assert!(end.join().unwrap());

        let talk = c.talk.clone();
        let end = std::thread::spawn(move || talk.goodbye(Duration::from_millis(600)));
        std::thread::sleep(Duration::from_millis(100));
        c.owner("Attends !");
        assert!(!end.join().unwrap());
    }

    #[test]
    fn a_short_sound_does_not_stop_the_answer_whatever_it_is_taken_for() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Un deux trois quatre cinq six sept huit neuf dix. ");
        until(|| c.talk.player.busy());
        c.hear(100);
        *c.tools.0.lock().unwrap() = vec!["Thank you."];
        c.sound(300, 0.004);
        c.sound(1000, 0.0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(c.talk.player.busy());
        assert_eq!(c.told.lock().unwrap().len(), 1);
        c.sound(300, 0.004);
        c.sound(1000, 0.0);
        *c.tools.0.lock().unwrap() = vec!["Stop !"]; // as short, but this one matters
        c.sound(300, 0.004);
        c.sound(1000, 0.0);
        assert_eq!(c.told(2)["said"], "Stop !");
        assert!(!c.talk.player.busy());
    }

    #[test]
    fn a_short_yes_at_the_end_of_the_question_is_an_answer() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Je livre maintenant ? ");
        c.talk.from_agent(FromAgent::Done { answer: n });
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(50));
        *c.tools.0.lock().unwrap() = vec!["Oui."];
        c.sound(200, 0.004); // while the last word is being said
        std::thread::sleep(Duration::from_millis(50));
        c.hear(1000);
        c.sound(1000, 0.0);
        assert!(c.told(2)["said"].as_str().unwrap().ends_with("Oui."));
    }

    #[test]
    fn an_ok_during_a_tool_is_not_a_new_request() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Je regarde. ");
        c.talk.from_agent(FromAgent::Step { answer: n });
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(50));
        c.hear(1000);
        c.owner("Ok.");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(c.told.lock().unwrap().len(), 1);
        assert!(c.talk.turn.lock().unwrap().asked_at.is_some(), "a long tool gets its fillers");
        c.agent(n, "Voilà. ");
        until(|| c.talk.player.busy());
    }

    #[test]
    fn speech_that_cannot_be_read_is_not_taken_for_a_noise() {
        let c = call("Hi.");
        asked(&c);
        c.owner("FAIL");
        let told = c.told(2);
        assert_eq!((told["said"].as_str(), told["unreadable"].as_bool()), (Some(""), Some(true)));
        assert!(c.talk.transcript().iter().any(|l| l["unreadable"] == true));
    }

    #[test]
    fn the_last_words_before_hanging_up_are_kept() {
        let c = call("Hi.");
        asked(&c);
        *c.tools.0.lock().unwrap() = vec!["Oui vas-y, livre."];
        c.sound(700, 0.004);
        let Call { talk, line, .. } = c;
        drop(line);
        until(|| talk.transcript().last().is_some_and(|l| l["owner"] == "Oui vas-y, livre."));
    }

    #[test]
    fn does_not_hang_up_on_someone_already_talking() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Salut ! ");
        c.talk.from_agent(FromAgent::Done { answer: n });
        std::thread::sleep(Duration::from_millis(50));
        c.hear(1000);
        *c.tools.0.lock().unwrap() = vec!["Attends, encore une question."];
        c.sound(700, 0.004);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!c.talk.goodbye(Duration::from_millis(100)));
    }

    #[test]
    fn small_words_are_said_once_and_stop_at_a_pause_for_the_answer() {
        let c = call("Hi.");
        asked(&c);
        c.owner("Et là, réfléchis bien.");
        let told = c.told(2);
        assert_eq!(told["just_said"], "Ah, well, so", "even when it goes on from before");
        assert!(c.talk.player.busy() && !c.talk.player.answering());
        c.hear(100);
        c.agent(told["answer"].as_u64().unwrap(), "Voilà. ");
        until(|| c.talk.player.answering());
        std::thread::sleep(Duration::from_millis(50));
        c.hear(500); // the end of the first word, a short pause, then the answer: not the two other words
        c.hear(300);
        assert!(!c.talk.player.busy());
        assert!(c.talk.transcript().iter().all(|l| !l.to_string().contains("Ah, well")));
    }

    #[test]
    fn waits_when_the_agent_says_so_and_stops_waiting_when_it_talks_again() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Sure, take your time. [wai");
        c.agent(n, "t]");
        assert!(c.talk.turn.lock().unwrap().away.is_some());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(4000);
        c.agent(n, " The tests pass. ");
        c.talk.from_agent(FromAgent::Done { answer: n });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!c.talk.player.busy(), "silent while it works");
        let said: Vec<Value> = c.talk.transcript().iter().filter(|l| l["agent"].is_string()).map(|l| l["agent"].clone()).collect();
        assert_eq!(said, ["Hi.", "Sure, take your time."]);

        c.owner("Oui maman, réfléchis encore un peu.");
        let told = c.told(2);
        assert_eq!((told["waiting"].as_bool(), told["just_said"].is_null(), told["interrupted"].as_str()), (Some(true), true, Some("The tests pass.")));
        let n = told["answer"].as_u64().unwrap();
        c.agent(n, "[wait]");
        c.talk.from_agent(FromAgent::Done { answer: n });
        std::thread::sleep(Duration::from_millis(50));
        assert!(c.talk.turn.lock().unwrap().away.is_some());

        c.owner("");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(c.told.lock().unwrap().len(), 2, "a noise is not passed on");
        c.owner("Voilà, c'est bon pour moi.");
        let told = c.told(3);
        assert_eq!((told["said"].as_str(), told["continued"].is_null()), (Some("Voilà, c'est bon pour moi."), true), "not glued to what was overheard");
        let n = told["answer"].as_u64().unwrap();
        c.agent(n, "Great, where were we? ");
        assert!(c.talk.turn.lock().unwrap().away.is_none());
    }

    #[test]
    fn someone_who_goes_on_before_the_confirmation_is_not_away() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Okay, I'll wait. [wait]");
        assert!(c.talk.turn.lock().unwrap().away.is_some());
        c.owner("Par contre, réfléchis à ceci.");
        let told = c.told(2);
        assert_eq!((told["continued"].as_bool(), told["waiting"].is_null()), (Some(true), true));
        assert_eq!(told["just_said"], "Ah, well, so", "and the small words are there");
    }

    /// Waiting, and already called once.
    fn called_back() -> Call {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Sure. [wait]");
        c.talk.from_agent(FromAgent::Done { answer: n });
        until(|| { c.hear(1000); c.talk.transcript().iter().any(|l| l["agent"] == AWAY_WORDS[0]) });
        c
    }

    #[test]
    fn does_not_hang_up_on_someone_who_comes_back_during_the_farewell() {
        let c = called_back();
        until(|| c.talk.turn.lock().unwrap().left);
        c.owner("Non, je suis revenu.");
        assert_eq!(c.told(2)["called"], true);
        c.hear(3000);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!c.talk.left_alone());
    }

    #[test]
    fn does_not_hang_up_while_the_agent_has_not_answered_them() {
        for (text, said) in [("Oui, je suis là.", Some("Oui, je suis là.")), ("Ok.", Some("Ok.")), ("FAIL", Some(""))] {
            let c = called_back();
            c.owner(text);
            let told = c.told(2);
            assert_eq!((told["said"].as_str(), told["waiting"].as_bool()), (said, Some(true)));
            std::thread::sleep(AWAY_FOR + Duration::from_millis(200));
            c.hear(2000);
            assert!(!c.talk.turn.lock().unwrap().left, "{text}");
        }
    }

    #[test]
    fn more_time_is_a_whole_minute_and_silence_is_not() {
        let c = called_back();
        c.owner("Pas encore, réfléchis.");
        let n = c.told(2)["answer"].as_u64().unwrap();
        c.agent(n, "Okay, take your time. [wait]");
        assert!(!c.talk.turn.lock().unwrap().away.as_ref().unwrap().called);

        let c = called_back();
        c.owner("Oui maman, j'arrive.");
        let n = c.told(2)["answer"].as_u64().unwrap();
        c.agent(n, "[wait]");
        c.talk.from_agent(FromAgent::Done { answer: n });
        until(|| { c.hear(1000); c.talk.left_alone() });
    }

    #[test]
    fn two_overheard_sentences_do_not_end_the_wait() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Sure. [wait] The tests pass. More");
        c.talk.from_agent(FromAgent::Done { answer: n });
        std::thread::sleep(Duration::from_millis(100));
        c.hear(1000);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!c.talk.player.busy(), "what follows the mark is kept");
        c.owner("J'arrive bientôt.");
        assert_eq!(c.told(2)["interrupted"], "The tests pass. More");
        c.owner("Non, réfléchis encore.");
        let told = c.told(3);
        assert_eq!((told["said"].as_str(), told["waiting"].as_bool(), told["just_said"].is_null()), (Some("Non, réfléchis encore."), Some(true), true));
    }

    #[test]
    fn calls_once_then_leaves_when_nobody_comes_back() {
        let c = call("Hi.");
        let n = asked(&c);
        c.agent(n, "Sure. [wait]");
        c.talk.from_agent(FromAgent::Done { answer: n });
        let said = |text: &str| { c.hear(1000); c.talk.transcript().iter().any(|l| l["agent"] == text) };
        until(|| said(AWAY_WORDS[0]));
        assert!(!c.talk.left_alone());
        until(|| said(AWAY_WORDS[1]));
        until(|| c.talk.left_alone());
    }

    #[test]
    fn a_story_with_full_stops_is_not_cut_at_each_of_them() {
        let ms = Duration::from_millis;
        let (short, long) = (ms(2000), ms(9000));
        assert!(!may_go_on("Vas-y.", ms(480), short, false), "a short sentence is answered at once");
        assert!(may_go_on("Il a fini.", ms(480), long, false) && !may_go_on("Il a fini.", ms(950), long, false));
        assert!(may_go_on("Et voilà.", ms(480), short, true), "they have just been cut short");
        assert!(!may_go_on("Ça te va ?", ms(320), long, true), "a question waits for its answer");

        let c = call("Hi.");
        asked(&c);
        c.owner("La suite.");
        assert_eq!(c.told(2)["continued"], true);
        *c.tools.0.lock().unwrap() = vec!["Et encore."];
        c.sound(700, 0.004);
        c.sound(800, 0.0);
        std::thread::sleep(ms(150));
        assert_eq!(c.told.lock().unwrap().len(), 2, "more patient now");
        c.sound(400, 0.0);
        assert_eq!(c.told(3)["said"], "Raconte. La suite. Et encore.");
    }

    #[test]
    fn a_noise_is_not_a_goodbye() {
        let c = call("Hi.");
        asked(&c);
        *c.tools.0.lock().unwrap() = vec!["See you later."];
        c.sound(300, 0.004);
        c.sound(1000, 0.0);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(c.told.lock().unwrap().len(), 1);
        assert!(!c.talk.player.busy());
    }

    #[test]
    fn a_breath_taken_too_early_stops_when_the_owner_goes_on() {
        let c = call("Hi.");
        asked(&c);
        *c.tools.0.lock().unwrap() = vec!["Bon, réfléchis bien."];
        c.sound(700, 0.004);
        c.sound(240, 0.0);
        until(|| c.talk.turn.lock().unwrap().held.is_some());
        for _ in 0..2 {
            // Twice: the second time, it came no more.
            c.talk.breathe_in("Bon, réfléchis bien.", Duration::from_millis(320));
            assert!(c.talk.player.busy());
            c.sound(200, 0.004);
            until(|| !c.talk.player.busy());
            c.sound(240, 0.0);
            std::thread::sleep(Duration::from_millis(100));
        }
        c.sound(1000, 0.0);
        assert_eq!(c.told(2)["just_said"], "Ah, well, so");
        assert!(c.talk.player.busy());
    }

    #[test]
    fn one_more_word_while_the_agent_thinks_is_added() {
        let c = call("Hi.");
        asked(&c);
        *c.tools.0.lock().unwrap() = vec!["Demain."];
        c.sound(200, 0.004);
        c.sound(1000, 0.0);
        assert_eq!(c.told(2)["said"], "Raconte. Demain.");
    }

    #[test]
    fn the_voice_and_the_final_mark_both_count() {
        let ms = Duration::from_millis;
        assert!(trailing("from your,") && trailing("du coup...") && !trailing("Vas-y") && !trailing("Allô ?"));
        assert!(has_finished(Some("Vas-y."), Some(true), ms(320)));
        assert!(!has_finished(Some("Get rid of the words from your,"), Some(true), ms(960)) && has_finished(Some("Vas-y"), Some(true), ms(1440)), "no final mark: a little longer");
        assert!(!has_finished(Some("J'ai peur."), Some(false), ms(500)) && has_finished(Some("J'ai peur."), Some(false), ms(960)), "sounds unfinished: a little longer");
        assert!(!has_finished(Some("Allô ?"), None, ms(320)) && has_finished(Some("Allô ?"), None, ms(480)), "too short to tell");
        assert!(!has_finished(Some("c'est juste que"), Some(false), ms(2000)));
    }

    #[test]
    fn a_quick_sentence_is_never_lost() {
        let c = call("Hi.");
        asked(&c); // the agent is thinking
        *c.tools.0.lock().unwrap() = vec!["J'ai une question."];
        c.sound(300, 0.004);
        c.sound(1000, 0.0);
        assert!(c.told(2)["said"].as_str().unwrap().ends_with("J'ai une question."));
    }

    #[test]
    fn without_an_opening_the_first_words_go_to_the_agent() {
        let c = call("");
        c.owner("Allô ?");
        assert_eq!((c.told(1)["said"].as_str(), c.told(1).get("opening_not_said")), (Some("Allô ?"), None));
    }

    #[test]
    fn waits_longer_when_the_sentence_is_not_finished() {
        let c = call("Hi.");
        asked(&c);
        *c.tools.0.lock().unwrap() = vec!["En fait, c'est juste que"];
        c.sound(700, 0.004);
        c.sound(1500, 0.0);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(c.told.lock().unwrap().len(), 1, "a long hesitation");
        *c.tools.0.lock().unwrap() = vec!["En fait, c'est juste que j'hésite."];
        c.sound(700, 0.004);
        c.sound(1000, 0.0);
        assert!(c.told(2)["said"].as_str().unwrap().ends_with("En fait, c'est juste que j'hésite."));
        *c.tools.0.lock().unwrap() = vec!["Et puis"];
        c.sound(700, 0.004);
        c.sound(2300, 0.0);
        assert!(c.told(3)["said"].as_str().unwrap().ends_with("Et puis"), "not forever");
    }

    #[test]
    fn puts_a_sentence_back_together_when_the_answer_came_too_early() {
        let c = call("Hi.");
        asked(&c);
        c.owner("J'ai peur.");
        let n = c.told(2)["answer"].as_u64().unwrap();
        c.agent(n, "De quoi ? ");
        until(|| c.talk.player.busy());
        c.hear(100); // too little to be noticed
        c.owner("Que ma voix gêne.");
        let told = c.told(3);
        assert_eq!((told["said"].as_str(), told["continued"].as_bool(), told.get("interrupted")), (Some("Raconte. J'ai peur. Que ma voix gêne."), Some(true), None));
        let n = told["answer"].as_u64().unwrap();
        c.agent(n, "Un deux trois quatre cinq six sept huit. ");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(50));
        c.hear(600);
        c.owner("D'accord mais non.");
        let told = c.told(4);
        assert_eq!((told["said"].as_str(), told["interrupted"].as_str()), (Some("D'accord mais non."), Some("Un deux trois quatre cinq six sept huit.")));
    }

    #[test]
    fn a_noise_is_not_passed_on() {
        let c = call("Hi.");
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("");
        c.owner("Oui.");
        assert_eq!(c.told(1)["said"], "Oui.");
    }

    #[test]
    fn fills_a_long_silence_until_the_answer_comes() {
        let c = call("Hi.");
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        c.hear(500);
        c.owner("Cherche la facture.");
        let n = c.told(1)["answer"].as_u64().unwrap();
        c.talk.turn.lock().unwrap().asked_at = Some(Instant::now() - Duration::from_secs(9));
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(50));
        c.hear(2000);
        assert_eq!(c.talk.transcript().last().unwrap()["agent"], FILLERS[0]);
        c.agent(n, "Trouvée. Elle ");
        assert!(c.talk.turn.lock().unwrap().asked_at.is_none());
    }
}
