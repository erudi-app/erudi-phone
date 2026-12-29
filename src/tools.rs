//! What a call listens and speaks with: Mistral, with Whisper on this Mac when it does not answer.

use crate::config::{Config, state_dir};
use crate::conversation::Tools;
use crate::ear::{Level, RATE, for_recognition};
use crate::live::Live;
use crate::recognizer::{Recognizer, wav};
use crate::speaker::{Voice, mistral_key};
use anyhow::Result;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Prices of Mistral: a million characters read aloud, a minute listened to.
const SPEAKING_USD: f64 = 13.0;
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
    samples: AtomicUsize,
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
        Ok(Self {
            config: config.clone(), voice: Voice::new(config)?, live: Mutex::new(live.map(Arc::new)), next: Arc::default(), connecting: Arc::default(),
            whisper: Mutex::new(whisper), level: Mutex::default(), characters: AtomicUsize::new(0), samples: AtomicUsize::new(0),
            kept: config.record_calls.then(folder).transpose()?, turn: AtomicUsize::new(0),
        })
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

    pub fn cost(&self) -> f64 {
        let speaking = if self.config.mistral_voice.is_some() { self.characters.load(Ordering::Relaxed) as f64 * SPEAKING_USD / 1e6 } else { 0.0 };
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
            *self.live.lock().unwrap() = None; // late words must not end up in the next turn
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

    fn say(&self, text: &str, sound: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()> {
        self.characters.fetch_add(text.chars().count(), Ordering::Relaxed);
        let mut begun = false;
        let said = self.voice.say(text, |samples| {
            begun |= !samples.is_empty();
            sound(samples)
        });
        match said {
            // Better a plain voice than a missing sentence.
            Err(e) if !begun => {
                eprintln!("voice: {e:#}, using the one of macOS");
                Voice::mac(&self.config).say(text, sound)
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Real service, as faint as a real call: HEYBOSS_WAVS="a.wav:b.wav" (48 kHz mono) cargo test faint_line -- --ignored --nocapture
    #[test]
    #[ignore]
    fn faint_line() {
        let tools = CallTools::new(&crate::config::load().unwrap()).unwrap();
        for file in std::env::var("HEYBOSS_WAVS").unwrap().split(':') {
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
