//! What a call listens and speaks with: Mistral, with Whisper on this Mac when it does not answer.

use crate::config::{Config, state_dir};
use crate::conversation::Tools;
use crate::ear::{Level, RATE, for_recognition};
use crate::live::Live;
use crate::recognizer::{Recognizer, wav};
use crate::speaker::{Voice, mistral_key, small_words};
use anyhow::Result;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Prices of Mistral: a million characters read aloud, a minute listened to.
const SPEAKING_USD: f64 = 13.0;
/// The same for ElevenLabs, at the listed price of its fast models.
const ELEVEN_USD: f64 = 40.0;
const LISTENING_USD: f64 = 0.008;
/// Beyond this, Whisper takes over for the turn. Usually 0.2 s.
const LATE: Duration = Duration::from_millis(1500);

pub struct CallTools {
    config: Config,
    voice: Voice,
    /// Shared, so that waiting for words never stops the listening.
    live: Mutex<Option<Arc<Live>>>,
    /// A new connection, used from the next turn on: it has not heard the beginning of this one.
    next: Arc<Mutex<Option<Live>>>,
    connecting: Arc<AtomicBool>,
    whisper: Mutex<Option<Recognizer>>,
    level: Mutex<Level>,
    characters: AtomicUsize,
    /// Why the plain voice of macOS had to be used, if it was.
    trouble: Mutex<Option<String>>,
    /// Sentences known in advance, already turned into sound.
    prepared: Mutex<HashMap<String, Vec<f32>>>,
    samples: AtomicUsize,
    /// Questions and remarks answered so far, to vary the small words.
    asides: AtomicUsize,
    /// Where this call is kept, and the number of the turn.
    kept: Option<PathBuf>,
    turn: AtomicUsize,
}

fn folder() -> Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let dir = state_dir().join("calls").join(now.to_string());
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(state_dir().join("calls"), std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

fn connect(config: &Config) -> Option<Live> {
    let model = config.mistral_ear.as_ref()?;
    mistral_key().and_then(|key| Live::connect(&key, model, config.language.as_deref(), &config.vocabulary))
        .inspect_err(|e| eprintln!("listening: {e:#}")).ok()
}

impl CallTools {
    /// Everything is ready when this returns, so that the first answer is not kept waiting.
    pub fn new(config: &Config) -> Result<Self> {
        let live = connect(config);
        let whisper = if live.is_none() { Some(Recognizer::start(config)?) } else { None };
        let (voice, trouble) = Voice::for_call(config);
        Ok(Self {
            config: config.clone(), voice, live: Mutex::new(live.map(Arc::new)), next: Arc::default(), connecting: Arc::default(),
            whisper: Mutex::new(whisper), level: Mutex::default(), characters: AtomicUsize::new(0), trouble: Mutex::new(trouble), prepared: Mutex::default(), asides: AtomicUsize::new(0), samples: AtomicUsize::new(0),
            kept: config.record_calls.then(folder).transpose()?, turn: AtomicUsize::new(0),
        })
    }

    /// What is known in advance, so that it can be said without any delay: the opening first, then the small words.
    /// Kept on disk from one call to the next. It also wakes the voice up: one that has not been used for long takes ten seconds to answer.
    pub fn prepare(self: &Arc<Self>, opening: &str) {
        let (this, opening) = (self.clone(), opening.trim().to_string());
        std::thread::spawn(move || {
            let words = [&this.config.thinking_words, &this.config.listening_words];
            // An opening is a message like any other: it does not stay on the disk. Only what is said at each call does.
            let greeting = this.config.greeting.as_deref().map(str::trim) == Some(&opening);
            let kept: Vec<PathBuf> = words.into_iter().flatten().chain(&this.config.greeting).map(|t| this.file(t.trim())).collect();
            for old in std::fs::read_dir(state_dir()).into_iter().flatten().flatten().map(|f| f.path()) {
                if old.file_name().is_some_and(|n| n.to_string_lossy().starts_with("said-")) && !kept.contains(&old) {
                    let _ = std::fs::remove_file(old);
                }
            }
            // One after the other: the service only takes a few requests at a time.
            let fetched: usize = std::iter::once(&opening).chain(words.into_iter().flatten()).filter(|t| !t.is_empty()).map(|t| this.keep(t, *t != opening || greeting) as usize).sum();
            if fetched == 0 {
                let _ = this.voice.say("Yes.", true, |_| true);
            }
        });
    }

    fn file(&self, text: &str) -> PathBuf {
        let mut hash = DefaultHasher::new();
        (&self.voice, text).hash(&mut hash);
        state_dir().join(format!("said-{:016x}.pcm", hash.finish()))
    }

    /// True when it had to be asked for.
    fn keep(&self, text: &str, on_disk: bool) -> bool {
        let file = self.file(text);
        if let Some(bytes) = std::fs::read(&file).ok().filter(|b| !b.is_empty()) {
            let samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            self.prepared.lock().unwrap().insert(text.into(), samples);
            return false;
        }
        self.characters.fetch_add(text.len(), Ordering::Relaxed);
        let mut all = Vec::new();
        // Not `self.say`: the voice of macOS must not be kept in place of this one.
        match self.voice.say(text, true, |sound| { all.extend(sound); true }) {
            Ok(()) => {
                if on_disk {
                    let whole = file.with_extension("new"); // never half a sound
                    let _ = std::fs::write(&whole, all.iter().flat_map(|s: &f32| s.to_le_bytes()).collect::<Vec<u8>>()).and_then(|()| std::fs::rename(&whole, &file));
                }
                self.prepared.lock().unwrap().insert(text.into(), all);
            }
            Err(e) => eprintln!("preparing the voice: {e:#}"),
        }
        true
    }

    fn reconnect(&self) {
        if self.config.mistral_ear.is_none() || self.connecting.swap(true, Ordering::SeqCst) {
            return;
        }
        let (config, next, connecting) = (self.config.clone(), self.next.clone(), self.connecting.clone());
        std::thread::spawn(move || {
            if let Some(live) = connect(&config) {
                *next.lock().unwrap() = Some(live);
            }
            connecting.store(false, Ordering::SeqCst);
        });
    }

    pub fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap().clone()
    }

    pub fn cost(&self) -> f64 {
        let price = if self.config.eleven_voice.is_some() { ELEVEN_USD } else if self.config.mistral_voice.is_some() { SPEAKING_USD } else { 0.0 };
        let speaking = self.characters.load(Ordering::Relaxed) as f64 * price / 1e6;
        let listening = self.samples.load(Ordering::Relaxed) as f64 / RATE as f64 / 60.0 * LISTENING_USD;
        ((speaking + listening) * 1e4).round() / 1e4
    }
}

impl Tools for CallTools {
    fn hear(&self, samples: &[f32]) {
        let live = self.live.lock().unwrap().clone();
        if let Some(live) = live {
            self.samples.fetch_add(samples.len(), Ordering::Relaxed);
            live.hear(&self.level.lock().unwrap().apply(samples));
        }
    }

    fn recognize(&self, turn: &[f32]) -> Result<String> {
        if let Some(dir) = &self.kept {
            // The same turn is given again when it goes on: the last one is whole.
            let name = format!("{:03}.wav", self.turn.load(Ordering::Relaxed));
            if let Err(e) = wav(&for_recognition(turn)).and_then(|w| Ok(std::fs::write(dir.join(name), w)?)) {
                eprintln!("recording: {e:#}");
            }
        }
        let live = self.live.lock().unwrap().clone();
        if let Some(live) = live {
            live.hurry();
            match live.text(LATE) {
                Ok(text) => return Ok(text),
                Err(e) => eprintln!("{e:#}, using Whisper"),
            }
            // Late words must not end up in the next turn. A connection made meanwhile has none.
            let mut current = self.live.lock().unwrap();
            if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &live)) {
                *current = None;
            }
        }
        self.reconnect();
        let mut whisper = self.whisper.lock().unwrap();
        if whisper.is_none() {
            *whisper = Some(Recognizer::start(&self.config)?);
        }
        whisper.as_ref().map_or(Ok(String::new()), |w| w.recognize(turn))
    }

    fn next_turn(&self) {
        self.turn.fetch_add(1, Ordering::Relaxed);
        let mut live = self.live.lock().unwrap();
        if let Some(new) = self.next.lock().unwrap().take() {
            *live = Some(Arc::new(new));
        }
        match &*live {
            Some(l) if !l.broken() => l.next_turn(),
            _ => {
                *live = None;
                self.reconnect();
            }
        }
    }

    fn ended(&self) -> Option<bool> {
        self.live.lock().unwrap().as_ref().and_then(|l| l.ended())
    }

    /// Never after a word or two: there is nothing to think about.
    fn aside(&self, said: &str) -> Option<(String, Vec<f32>)> {
        if said.split_whitespace().count() < 3 {
            return None;
        }
        let words = if said.trim_end().ends_with('?') { &self.config.thinking_words } else { &self.config.listening_words };
        // Each list in turn, so that the same word never comes twice in a row.
        let word = words.get(self.asides.fetch_add(1, Ordering::Relaxed) % words.len().max(1))?;
        let sound = self.prepared.lock().unwrap().get(word.as_str()).cloned()?;
        // Without its directions to the voice: "[inhales]".
        let text: Vec<&str> = word.split('[').map(|part| part.split_once(']').map_or(part, |(_, text)| text).trim()).filter(|t| !t.is_empty()).collect();
        Some((text.join(" "), small_words(sound, word.contains("[inhale") || word.contains("[breath"))))
    }

    fn say(&self, text: &str, sound: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()> {
        if let Some(ready) = self.prepared.lock().unwrap().remove(text) {
            sound(ready);
            return Ok(());
        }
        self.characters.fetch_add(text.chars().count(), Ordering::Relaxed);
        let mut begun = false;
        let said = self.voice.say(text, false, |samples| {
            begun |= !samples.is_empty();
            sound(samples)
        });
        match said {
            // Better a plain voice than a missing sentence.
            Err(e) if !begun => {
                eprintln!("voice: {e:#}, using the one of macOS");
                self.trouble.lock().unwrap().get_or_insert(format!("{e:#}"));
                Voice::mac(&self.config).say(text, false, sound)
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Real service: a whole answer, written at the speed of a model and played as in a call. Prints the blanks one hears.
    #[test]
    #[ignore]
    fn blanks_in_an_answer() {
        use crate::conversation::{Conversation, FromAgent};
        use crate::speaker::Player;
        let answer = "Oui, on peut. Je garde le premier bout très court, pour répondre vite, et je dis la suite en phrases entières. Comme ça, la voix respire normalement. Pendant que tu écoutes le début, j'ai le temps de préparer le reste. Tu veux que je le fasse maintenant ?";
        let config = crate::config::load().unwrap();
        for round in 0..3 {
            let player = Arc::new(Player::default());
            let (tx, rx) = std::sync::mpsc::channel();
            let tools = Arc::new(CallTools::new(&config).unwrap());
            let talk = Conversation::start(player.clone(), tools, String::new(), None, None, Box::new(move |w| { let _ = tx.send(w); }));
            let (line, heard) = std::sync::mpsc::channel::<Vec<f32>>();
            let t = talk.clone();
            std::thread::spawn(move || t.listen(&[], &heard, || false));
            let voice: Vec<f32> = hound::WavReader::open(std::env::var("ERUDI_PHONE_WAVS").unwrap()).unwrap().into_samples::<i16>().map(|s| s.unwrap() as f32 / 32_768.0 * 0.03).collect();
            for part in voice.chunks(960).map(<[f32]>::to_vec).chain(std::iter::repeat_n(vec![0.0; 960], 120)) {
                let _ = line.send(part);
                std::thread::sleep(Duration::from_millis(5));
            }
            let n = rx.recv_timeout(Duration::from_secs(5)).unwrap()["answer"].as_u64().unwrap();
            let start = Instant::now();
            let t = talk.clone();
            std::thread::spawn(move || {
                for word in answer.split_inclusive(' ') {
                    t.from_agent(FromAgent::Text { answer: n, text: word.into() });
                    std::thread::sleep(Duration::from_millis(11));
                }
                t.from_agent(FromAgent::Done { answer: n });
            });
            let (mut all, mut first) = (Vec::new(), None);
            while first.is_none() || player.busy() {
                let mut out = vec![0.0; 960];
                player.fill(&mut out, 1);
                if first.is_none() && out.iter().any(|s| s.abs() > 0.01) {
                    first = Some(start.elapsed());
                }
                if first.is_some() {
                    all.extend(out);
                }
                std::thread::sleep((start + Duration::from_millis(20 * (start.elapsed().as_millis() as u64 / 20 + 1))).saturating_duration_since(Instant::now()));
            }
            let (mut blanks, mut run) = (Vec::new(), 0);
            for frame in all.chunks(480) {
                if frame.iter().all(|s| s.abs() < 0.01) { run += 10 } else { if run >= 120 { blanks.push(run) } run = 0 }
            }
            println!("round {round}: first sound {:?} ms, {:.1} s, blanks {blanks:?} = {} ms", first.unwrap().as_millis(), all.len() as f32 / 48_000.0, blanks.iter().sum::<i32>());
        }
    }

    /// Where the small words are kept, to put a chosen take there (48 kHz, 32-bit float).
    #[test]
    #[ignore]
    fn where_small_words_are_kept() {
        let config = crate::config::load().unwrap();
        let tools = CallTools::new(&config).unwrap();
        for text in config.thinking_words.iter().chain(&config.listening_words) {
            println!("KEPT\t{}\t{text}", tools.file(text).display());
        }
    }

    /// Real service, as faint as a real call: ERUDI_PHONE_WAVS="a.wav:b.wav" (48 kHz mono) cargo test faint_line -- --ignored --nocapture
    #[test]
    #[ignore]
    fn faint_line() {
        let tools = CallTools::new(&crate::config::load().unwrap()).unwrap();
        for file in std::env::var("ERUDI_PHONE_WAVS").unwrap().split(':') {
            let samples: Vec<f32> = hound::WavReader::open(file).unwrap().into_samples::<i16>().map(|s| s.unwrap() as f32 / 32_768.0 * 0.03).collect();
            let start = Instant::now();
            for (i, part) in samples.chunks(960).enumerate() {
                std::thread::sleep((start + Duration::from_millis(20 * i as u64)).saturating_duration_since(Instant::now()));
                tools.hear(part);
            }
            let end = Instant::now();
            let text = tools.recognize(&samples);
            println!("{} ms: {text:?}", end.elapsed().as_millis());
            tools.next_turn();
        }
        println!("cost {}", tools.cost());
    }
}
