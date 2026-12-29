//! A live conversation: listens, transcribes, passes the words on, and says the answers as they are written.

use crate::ear::{Ear, Heard};
use crate::speaker::{Player, Sentences};
use anyhow::Result;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Silence from the agent after which something is said, so that the owner knows it is still there.
const FILLERS: [(f32, &str); 3] = [(3.0, "Attends, je regarde."), (12.0, "Je cherche encore, une seconde."), (30.0, "Toujours là, ça prend un peu de temps.")];
/// Speech to text, and text to sound. Tests replace them.
pub trait Tools: Send + Sync {
    fn recognize(&self, samples: &[f32]) -> Result<String>;
    fn say(&self, text: &str, sound: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()>;
}

/// What the agent's side sends during the call. `answer` is the number of the owner's words it replies to.
#[derive(Debug, Clone, PartialEq)]
pub enum FromAgent {
    Text { answer: u64, text: String },
    Done { answer: u64 },
}

struct Turn {
    /// Number of the owner's last words. Answers to earlier ones are dropped.
    asked: u64,
    asked_at: Option<Instant>,
    fillers: usize,
    sentences: Sentences,
    /// Sentences the owner did not hear to the end.
    cut: Vec<String>,
}

pub struct Conversation {
    pub player: Arc<Player>,
    tools: Arc<dyn Tools>,
    turn: Mutex<Turn>,
    to_say: Mutex<mpsc::Sender<(u64, String)>>,
    /// Everything said by both sides, for the summary given at the end.
    log: Mutex<Vec<Value>>,
    opening: Mutex<Option<String>>,
    clock: Mutex<Option<Instant>>,
    tell: Box<dyn Fn(Value) + Send + Sync>,
}

impl Conversation {
    /// `tell` passes the owner's words to the agent.
    pub fn start(player: Arc<Player>, tools: Arc<dyn Tools>, opening: String, tell: Box<dyn Fn(Value) + Send + Sync>) -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<(u64, String)>();
        let turn = Turn { asked: 0, asked_at: None, fillers: 0, sentences: Sentences::default(), cut: Vec::new() };
        let this = Arc::new(Self { player, tools, turn: Mutex::new(turn), to_say: Mutex::new(tx), log: Mutex::default(), opening: Mutex::new(Some(opening)), clock: Mutex::default(), tell });
        let voice = Arc::downgrade(&this);
        std::thread::spawn(move || {
            for (answer, text) in rx {
                let Some(this) = voice.upgrade() else { return };
                this.say(answer, &text);
            }
        });
        this
    }

    fn say(&self, answer: u64, text: &str) {
        {
            let turn = self.turn.lock().unwrap();
            if turn.asked != answer {
                return;
            }
            self.player.announce(text); // under the lock: an interruption cannot slip in between
        }
        let mut first = true;
        if let Err(e) = self.tools.say(text, &mut |sound| {
            if std::mem::take(&mut first) {
                self.timing("sound ready");
            }
            self.player.add(sound)
        }) {
            eprintln!("voice: {e:#}");
        }
        if self.turn.lock().unwrap().asked == answer {
            self.player.complete();
        }
    }

    /// Milliseconds since the owner stopped talking, in the log of the service.
    fn timing(&self, what: &str) {
        if let Some(since) = *self.clock.lock().unwrap() {
            eprintln!("{what}: {} ms", since.elapsed().as_millis());
        }
    }

    fn queue(&self, answer: u64, text: String) {
        let _ = self.to_say.lock().unwrap().send((answer, text));
    }

    pub fn from_agent(&self, message: FromAgent) {
        let mut turn = self.turn.lock().unwrap();
        let (answer, pieces) = match message {
            FromAgent::Text { answer, text } if answer == turn.asked => (answer, turn.sentences.push(&text)),
            FromAgent::Done { answer } if answer == turn.asked => (answer, turn.sentences.finish().into_iter().collect()),
            _ => return,
        };
        if !pieces.is_empty() {
            if turn.asked_at.take().is_some() {
                self.timing("first sentence written");
            }
        }
        for piece in pieces {
            self.queue(answer, piece);
        }
    }

    /// Runs the owner's side until `over` says the call has ended.
    pub fn listen(&self, heard: &mpsc::Receiver<Vec<f32>>, over: impl Fn() -> bool) {
        let mut ear = Ear::default();
        let mut ready: Option<std::thread::JoinHandle<String>> = None;
        while !over() {
            let samples = match heard.recv_timeout(Duration::from_millis(200)) {
                Ok(samples) => samples,
                Err(mpsc::RecvTimeoutError::Timeout) => Vec::new(),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            for event in ear.hear(&samples) {
                match event {
                    Heard::Start => self.interrupted(),
                    // Transcribed during the pause: when it turns out to be the end, the text is already there.
                    Heard::Pause(speech) => {
                        let tools = self.tools.clone();
                        ready = Some(std::thread::spawn(move || tools.recognize(&speech).unwrap_or_else(|e| {
                            eprintln!("recognition: {e:#}");
                            String::new()
                        })));
                    }
                    Heard::End => {
                        let text = ready.take().and_then(|r| r.join().ok()).unwrap_or_default();
                        self.owner_said(&text);
                    }
                }
            }
            self.fill_silence();
        }
    }

    fn interrupted(&self) {
        let mut turn = self.turn.lock().unwrap();
        self.keep_said();
        turn.cut = self.player.cut();
        turn.asked += 1; // whatever was still coming answers something older
        turn.asked_at = None;
        turn.sentences = Sentences::default();
    }

    fn owner_said(&self, text: &str) {
        let mut turn = self.turn.lock().unwrap();
        let text = text.trim();
        let mut words = json!({"answer": turn.asked, "said": text});
        let cut = std::mem::take(&mut turn.cut);
        if text.is_empty() && !cut.is_empty() {
            // Only a noise: go on where it stopped.
            for piece in cut {
                self.queue(turn.asked, piece);
            }
            return;
        }
        if let Some(cut) = cut.first() {
            self.log.lock().unwrap().push(json!({"agent": cut, "interrupted": true}));
            words["interrupted"] = cut.clone().into();
        }
        if !text.is_empty() {
            self.log.lock().unwrap().push(json!({"owner": text}));
        }
        if let Some(opening) = self.opening.lock().unwrap().take() {
            // "Hello?", or a sound that could not be read: the message is ready, no need to think.
            if text.split_whitespace().count() <= 5 {
                let mut sentences = Sentences::default();
                let mut pieces = sentences.push(&opening);
                pieces.extend(sentences.finish());
                for piece in pieces {
                    self.queue(turn.asked, piece);
                }
                return;
            }
            words["opening_not_said"] = opening.into();
        } else if text.is_empty() {
            return;
        }
        turn.asked_at = Some(Instant::now());
        turn.fillers = 0;
        *self.clock.lock().unwrap() = Some(Instant::now());
        (self.tell)(words);
    }

    fn fill_silence(&self) {
        self.keep_said();
        let mut turn = self.turn.lock().unwrap();
        let Some(since) = turn.asked_at else { return };
        if let Some((after, text)) = FILLERS.get(turn.fillers)
            && since.elapsed().as_secs_f32() >= *after
        {
            turn.fillers += 1;
            self.queue(turn.asked, text.to_string());
        }
    }

    fn keep_said(&self) {
        let said = self.player.take_said();
        self.log.lock().unwrap().extend(said.into_iter().map(|t| json!({"agent": t})));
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
        fn recognize(&self, _: &[f32]) -> Result<String> {
            Ok(self.0.lock().unwrap().first().copied().unwrap_or_default().into())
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
        let talk = Conversation::start(Arc::default(), tools.clone(), opening.into(), Box::new(move |v| t.lock().unwrap().push(v)));
        let (line, heard) = mpsc::channel();
        let c = talk.clone();
        std::thread::spawn(move || c.listen(&heard, || false));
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
            self.sound(400, 0.004);
            self.sound(900, 0.0);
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
    fn says_the_opening_only_after_the_owner_has_spoken() {
        let c = call("Tests pass. Ship it?");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!c.talk.player.busy());
        c.owner("Allô ?");
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(100));
        c.hear(1000);
        assert_eq!(c.talk.transcript(), [json!({"owner": "Allô ?"}), json!({"agent": "Tests pass."}), json!({"agent": "Ship it?"})]);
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
        c.hear(200);
        *c.tools.0.lock().unwrap() = vec!["Stop, plus court."];
        c.sound(400, 0.004);
        until(|| !c.talk.player.busy());
        c.agent(first, "Onze douze. ");
        c.sound(900, 0.0);
        let told = c.told(2);
        assert_eq!((told["said"].as_str(), told["interrupted"].as_str()), (Some("Stop, plus court."), Some("Un deux trois quatre cinq six.")));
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
        assert_eq!(c.talk.transcript()[3..], [json!({"agent": "Un deux trois quatre."}), json!({"agent": "Cinq six."})]);
        assert_eq!(c.told.lock().unwrap().len(), 1);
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
        c.talk.turn.lock().unwrap().asked_at = Some(Instant::now() - Duration::from_secs(4));
        until(|| c.talk.player.busy());
        std::thread::sleep(Duration::from_millis(50));
        c.hear(2000);
        assert_eq!(c.talk.transcript().last().unwrap()["agent"], FILLERS[0].1);
        c.agent(n, "Trouvée. Elle ");
        assert!(c.talk.turn.lock().unwrap().asked_at.is_none());
    }
}
