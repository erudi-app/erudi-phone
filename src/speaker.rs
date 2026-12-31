//! What the agent says: text cut into sentences, turned into sound, played, and cut short when interrupted.

use crate::{config::Config, pitch::Pitch, process};
use anyhow::{Context, Result, bail};
use base64::Engine;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::hash::{Hash, Hasher};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// Cuts a stream of text into pieces worth saying. The first one is short, so that the answer starts early.
#[derive(Default)]
pub struct Sentences {
    text: String,
    first_said: bool,
}

impl Sentences {
    pub fn push(&mut self, more: &str) -> Vec<String> {
        self.text.push_str(more);
        let mut out = Vec::new();
        while let Some(end) = self.cut() {
            let rest = self.text.split_off(end);
            let piece = plain(&std::mem::replace(&mut self.text, rest));
            if !piece.is_empty() {
                self.first_said = true;
                out.push(piece);
            }
        }
        out
    }

    /// The model has finished: whatever is left is said too.
    pub fn finish(&mut self) -> Option<String> {
        self.first_said = false;
        Some(plain(&std::mem::take(&mut self.text))).filter(|t| !t.is_empty())
    }

    /// Where the first complete piece ends. A mark only counts once something follows it: "3.5" is not two sentences.
    fn cut(&self) -> Option<usize> {
        let mut all = self.text.char_indices().peekable();
        while let Some((at, c)) = all.next() {
            let Some((next, after)) = all.peek().copied() else { return (c == '\n').then_some(at + 1) };
            let enough = self.text[..at].chars().count() >= if self.first_said { 160 } else { 25 };
            if c == '\n' || (after.is_whitespace() && (matches!(c, '.' | '!' | '?' | '…' | ':') || (enough && matches!(c, ',' | ';')))) {
                return Some(next);
            }
        }
        None
    }
}

/// Without what only makes sense on a screen.
fn plain(text: &str) -> String {
    let text = text.trim().trim_start_matches(['#', '-', '>', '|', ' ', '•']);
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find("](") {
        out.push_str(&rest[..open]);
        rest = rest[open..].split_once(')').map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out.replace(crate::conversation::WAIT_MARK, "").replace(['*', '`', '[', ']', '#', '|', '_'], "").trim().to_string()
}

pub fn mistral_key() -> Result<String> {
    key("erudi-phone-mistral")
}

fn key(service: &str) -> Result<String> {
    let found = process::run(Command::new("/usr/bin/security").args(["find-generic-password", "-s", service, "-w"]), Duration::from_secs(10))?;
    if !found.ok {
        bail!("the key is not in the keychain (service {service})");
    }
    Ok(found.out.trim().into())
}

impl Hash for Voice {
    /// What makes the sound different. Not the key.
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Voice::Mac { name } => name.hash(state),
            Voice::Mistral { voice, model, expressiveness, pitch, speed, .. } => (voice, model, expressiveness.map(f64::to_bits), pitch.to_bits(), speed.to_bits()).hash(state),
            Voice::Eleven { voice, model, pitch, speed, .. } => (voice, model, pitch.to_bits(), speed.to_bits()).hash(state),
        }
    }
}

pub enum Voice {
    /// The voice built into macOS: free, plain, always there. Without a name, the one of the system.
    Mac { name: String },
    Mistral { key: String, voice: String, model: String, expressiveness: Option<f64>, pitch: f64, speed: f64 },
    Eleven { key: String, voice: String, model: String, pitch: f64, speed: f64 },
}

impl Voice {
    pub fn mac(config: &Config) -> Self {
        Voice::Mac { name: config.mac_voice.clone().unwrap_or_default() }
    }

    /// The voice of a call. A missing key must not cost the call: the macOS voice speaks, and we say why.
    pub fn for_call(config: &Config) -> (Self, Option<String>) {
        Self::or_mac(Self::new(config), config)
    }

    fn or_mac(chosen: Result<Self>, config: &Config) -> (Self, Option<String>) {
        match chosen {
            Ok(voice) => (voice, None),
            Err(e) => (Self::mac(config), Some(format!("{e:#}"))),
        }
    }

    pub fn new(config: &Config) -> Result<Self> {
        let (pitch, speed) = (config.voice_pitch.unwrap_or(1.0).clamp(0.5, 1.5), config.voice_speed.unwrap_or(1.0).clamp(0.5, 2.0));
        if let Some(voice) = &config.eleven_voice {
            let model = config.eleven_model.clone().unwrap_or_else(|| "eleven_v4_turbo".into());
            return Ok(Voice::Eleven { key: key("erudi-phone-elevenlabs")?, voice: voice.clone(), model, pitch, speed });
        }
        let Some(voice) = &config.mistral_voice else {
            return Ok(Self::mac(config));
        };
        let model = config.mistral_model.clone().unwrap_or_else(|| "voxtral-mini-tts-3-1".into());
        Ok(Voice::Mistral { key: mistral_key()?, voice: voice.clone(), model, expressiveness: config.mistral_expressiveness, pitch, speed })
    }

    /// Calls `sound` with 48 kHz samples as soon as they exist, until it returns false.
    /// `patient` when nobody is waiting for it.
    pub fn say(&self, text: &str, patient: bool, mut sound: impl FnMut(Vec<f32>) -> bool) -> Result<()> {
        match self {
            Voice::Mac { name } => {
                let file = std::env::temp_dir().join(format!("erudi-phone-say-{}-{:?}.wav", std::process::id(), std::thread::current().id()));
                let done = process::run(Command::new("/usr/bin/say").args(if name.is_empty() { vec![] } else { vec!["-v", name] }).args(["--data-format=LEI16@48000", "-o"]).arg(&file).arg("--").arg(text), Duration::from_secs(30));
                let samples = hound::WavReader::open(&file).context("say produced nothing").and_then(|r| Ok(r.into_samples::<i16>().collect::<Result<Vec<_>, _>>()?));
                let _ = std::fs::remove_file(&file);
                done?;
                sound(samples?.into_iter().map(|s| s as f32 / 32_768.0).collect());
            }
            Voice::Eleven { key, voice, model, pitch, speed } => {
                let wait = Duration::from_secs(if patient { 20 } else { 4 });
                let mut answer = agent().post(format!("https://api.elevenlabs.io/v1/text-to-speech/{voice}/stream?output_format=pcm_24000"))
                    .header("xi-api-key", key).header("Content-Type", "application/json")
                    .config().timeout_recv_response(Some(wait)).build().send(serde_json::json!({"text": text, "model_id": model}).to_string())?;
                if answer.status() != 200 {
                    let why = answer.body_mut().read_to_string().unwrap_or_default();
                    bail!("ElevenLabs answered {}: {}", answer.status(), why.chars().take(300).collect::<String>());
                }
                let (mut body, mut decoder, mut deeper) = (answer.into_body().into_reader(), Pcm24::default(), Pitch::new(*pitch, *speed));
                let mut bytes = [0; 4800]; // a tenth of a second
                loop {
                    let n = body.read(&mut bytes)?;
                    if n == 0 {
                        break;
                    }
                    if !sound(deeper.push(&decoder.decode_16(&bytes[..n]))) {
                        return Ok(());
                    }
                }
                sound(deeper.finish());
            }
            Voice::Mistral { key, voice, model, expressiveness, pitch, speed } => {
                let mut body = serde_json::json!({"model": model, "voice_id": voice, "input": text, "response_format": "pcm", "stream": true});
                if let Some(value) = expressiveness {
                    body["expressiveness"] = (*value).into();
                }
                let mut answer = agent().post("https://api.mistral.ai/v1/audio/speech").header("Authorization", format!("Bearer {key}"))
                    .header("Content-Type", "application/json").send(body.to_string())?;
                if answer.status() != 200 {
                    let why = answer.body_mut().read_to_string().unwrap_or_default();
                    bail!("Mistral answered {}: {}", answer.status(), why.chars().take(300).collect::<String>());
                }
                let mut decoder = Pcm24::default();
                let mut deeper = Pitch::new(*pitch, *speed);
                for line in BufReader::new(answer.into_body().into_reader()).lines() {
                    let line = line?;
                    let Some(data) = line.strip_prefix("data:") else { continue };
                    let Ok(event) = serde_json::from_str::<serde_json::Value>(data.trim()) else { continue };
                    if let Some(audio) = event["audio_data"].as_str()
                        && !sound(deeper.push(&decoder.decode(&base64::engine::general_purpose::STANDARD.decode(audio)?)))
                    {
                        return Ok(());
                    }
                }
                sound(deeper.finish());
            }
        }
        Ok(())
    }
}

/// One for all requests: connections stay open, which saves a tenth of a second each time.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(3))).timeout_recv_response(Some(Duration::from_secs(4)))
            .timeout_global(Some(Duration::from_secs(40))).http_status_as_error(false).build().into()
    })
}

/// 24 kHz float samples to 48 kHz. Pieces can end in the middle of a sample.
#[derive(Default)]
struct Pcm24 {
    rest: Vec<u8>,
    last: f32,
}

impl Pcm24 {
    /// The same for 16-bit samples.
    fn decode_16(&mut self, bytes: &[u8]) -> Vec<f32> {
        self.rest.extend(bytes);
        let whole = self.rest.len() / 2 * 2;
        let ready: Vec<u8> = self.rest.drain(..whole).collect();
        ready.as_chunks::<2>().0.iter().flat_map(|b| {
            let s = i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0;
            let middle = (self.last + s) / 2.0;
            self.last = s;
            [middle, s]
        }).collect()
    }

    fn decode(&mut self, bytes: &[u8]) -> Vec<f32> {
        self.rest.extend(bytes);
        let whole = self.rest.len() / 4 * 4;
        let ready: Vec<u8> = self.rest.drain(..whole).collect();
        ready.as_chunks::<4>().0.iter().flat_map(|b| {
            let s = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let middle = (self.last + s) / 2.0;
            self.last = s;
            [middle, s]
        }).collect()
    }
}

struct Piece {
    id: u64,
    text: String,
    /// "Right", "Hmm": said to fill the wait, it is not an answer.
    aside: bool,
    samples: VecDeque<f32>,
    /// Silence at the end so far: played if more sound follows, shortened if this is the end.
    quiet: Vec<f32>,
    played: usize,
    /// Samples of silence just played.
    pause: usize,
    complete: bool,
}

/// A pause between two small words: the answer can take over there.
const BETWEEN_WORDS: usize = crate::ear::RATE / 10;

/// A recorded take, ready to follow the owner's last word: no silence before it, and a breath one can hear.
/// The voice service gives breaths 15 dB below the voice, which is lost on a phone line.
pub fn small_words(mut samples: Vec<f32>, breath: bool) -> Vec<f32> {
    let begins = samples.iter().position(|s| s.abs() >= SILENT / 2.0).unwrap_or(0);
    samples.drain(..begins);
    if breath {
        let mut quiet = 0;
        let end = samples.iter().position(|s| { quiet = if s.abs() < SILENT / 2.0 { quiet + 1 } else { 0 }; quiet >= BETWEEN_WORDS }).unwrap_or(0);
        let peak = |part: &[f32]| part.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let (its, voice) = (peak(&samples[..end]), peak(&samples[end..]));
        if its > 0.0 {
            let louder = (voice * 0.2 / its).clamp(1.0, 4.0);
            samples[..end].iter_mut().for_each(|s| *s *= louder);
        }
    }
    samples
}

/// Below this there is no voice.
const SILENT: f32 = 0.008;
/// Left between two pieces, in place of what the voice service puts around them.
const BREATH: usize = crate::ear::RATE / 7;

/// The voice stops for up to 0.7 s between two sentences, which sounds like a machine reading. Short pauses stay as they are.
fn shorter(quiet: &[f32]) -> Vec<f32> {
    const KEPT: usize = crate::ear::RATE / 10;
    if quiet.len() <= KEPT {
        return quiet.to_vec();
    }
    let half = (KEPT + (quiet.len() - KEPT) / 4) / 2;
    [&quiet[..half], &quiet[quiet.len() - half..]].concat()
}

/// Separates what was heard from what was not, at the beginning of the sentence that was cut.
fn split_heard(text: &str, heard: usize) -> (String, String) {
    let upto = text.char_indices().nth(heard).map_or(text.len(), |(i, _)| i);
    let start = text[..upto].rmatch_indices(['.', '!', '?', '…', ':']).map(|(i, c)| i + c.len()).find(|i| text[*i..].starts_with(' ')).unwrap_or(0);
    (text[..start].trim().into(), text[start..].trim().into())
}

/// While the owner makes a sound that may or may not be an interruption.
const LOW: f32 = 0.35;

/// A quarter of a second.
const FADE: usize = crate::ear::RATE / 4;

/// The queue between the voice and the call. It remembers what has really been heard.
#[derive(Default)]
pub struct Player {
    pieces: Mutex<VecDeque<Piece>>,
    last: AtomicU64,
    said: Mutex<Vec<String>>,
    /// The end of a sentence cut short, getting quieter.
    fading: Mutex<VecDeque<f32>>,
    lowered: AtomicBool,
    volume: Mutex<Volume>,
}

struct Volume(f32);

impl Default for Volume {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Player {
    /// The next thing to be said. Its sound is added under the number returned.
    pub fn announce(&self, text: &str) -> u64 {
        let id = self.last.fetch_add(1, Ordering::Relaxed);
        self.pieces.lock().unwrap().push_back(Piece { id, text: text.into(), aside: false, samples: VecDeque::new(), quiet: Vec::new(), played: 0, pause: 0, complete: false });
        id
    }

    /// Something small, ready to be played at once.
    pub fn aside(&self, samples: Vec<f32>) {
        let id = self.last.fetch_add(1, Ordering::Relaxed);
        self.pieces.lock().unwrap().push_back(Piece { id, text: String::new(), aside: true, samples: samples.into(), quiet: Vec::new(), played: 0, pause: 0, complete: true });
    }

    /// Something that matters is being said, or about to be.
    pub fn answering(&self) -> bool {
        self.pieces.lock().unwrap().iter().any(|p| !p.aside)
    }

    /// False when it was cut meanwhile.
    pub fn add(&self, id: u64, samples: &[f32]) -> bool {
        let mut pieces = self.pieces.lock().unwrap();
        let Some(piece) = pieces.iter_mut().find(|p| p.id == id && !p.complete) else { return false };
        for part in samples.chunks(crate::ear::RATE / 200) {
            if part.iter().all(|s| s.abs() < SILENT) {
                piece.quiet.extend(part);
            } else {
                let quiet = std::mem::take(&mut piece.quiet);
                if piece.played + piece.samples.len() > 0 {
                    piece.samples.extend(shorter(&quiet));
                }
                piece.samples.extend(part);
            }
        }
        true
    }

    pub fn complete(&self, id: u64) {
        if let Some(piece) = self.pieces.lock().unwrap().iter_mut().find(|p| p.id == id) {
            if piece.played + piece.samples.len() > 0 {
                piece.samples.extend(std::iter::repeat_n(0.0, BREATH));
            }
            piece.complete = true;
        }
    }

    /// Seconds of sound ready to be played. Nothing when more is on its way.
    pub fn left(&self) -> Option<f32> {
        let pieces = self.pieces.lock().unwrap();
        pieces.iter().all(|p| p.complete).then(|| pieces.iter().map(|p| p.samples.len()).sum::<usize>() as f32 / crate::ear::RATE as f32)
    }

    /// Called by the audio device.
    pub fn fill(&self, out: &mut [f32], channels: usize) {
        let mut pieces = self.pieces.lock().unwrap();
        let mut fading = self.fading.lock().unwrap();
        let mut volume = self.volume.lock().unwrap();
        for frame in out.chunks_mut(channels) {
            if pieces.front().is_some_and(|p| p.aside && p.pause >= BETWEEN_WORDS) && pieces.get(1).is_some_and(|p| !p.samples.is_empty()) {
                pieces.pop_front();
            }
            while pieces.front().is_some_and(|p| p.samples.is_empty() && p.complete) {
                let done = pieces.pop_front().unwrap();
                if done.played > 0 && !done.aside {
                    self.said.lock().unwrap().push(done.text);
                }
            }
            let sample = pieces.front_mut().and_then(|p| {
                let s = p.samples.pop_front();
                p.played += s.is_some() as usize;
                p.pause = if s.is_some_and(|s| s.abs() < SILENT) { p.pause + 1 } else { 0 };
                s
            });
            volume.0 += (if self.lowered.load(Ordering::Relaxed) { LOW } else { 1.0 } - volume.0) * 0.001;
            frame.fill(fading.pop_front().or(sample.map(|s| s * volume.0)).unwrap_or(0.0));
        }
    }

    /// Speaks lower, as one does when the other seems about to talk.
    pub fn lower(&self, low: bool) {
        self.lowered.store(low, Ordering::Relaxed);
    }

    /// Enough of the current sentence has been played for the owner to have noticed it.
    pub fn noticed(&self) -> bool {
        self.pieces.lock().unwrap().front().is_some_and(|p| !p.aside && p.played > crate::ear::RATE * 2 / 5)
    }

    pub fn busy(&self) -> bool {
        !self.pieces.lock().unwrap().is_empty()
    }

    /// Fades out quickly. Returns what was not heard in full: the sentence cut in the middle, then those that were waiting.
    pub fn cut(&self) -> Vec<String> {
        let mut pieces = self.pieces.lock().unwrap();
        if let Some(piece) = pieces.front().filter(|p| p.played > 0) {
            let length = piece.samples.len().min(FADE);
            *self.fading.lock().unwrap() = piece.samples.iter().take(length).enumerate().map(|(i, s)| s * (1.0 - i as f32 / length as f32)).collect();
        }
        let mut unheard: Vec<String> = pieces.iter().map(|p| p.text.clone()).collect();
        if let Some(piece) = pieces.front().filter(|p| p.played > 0) {
            let all = piece.text.chars().count();
            // While the end of the sound is unknown, at the usual pace of a voice.
            let heard = if piece.complete { all * piece.played / (piece.played + piece.samples.len()) } else { piece.played * 16 / crate::ear::RATE };
            let (heard, rest) = split_heard(&piece.text, heard.min(all));
            if !heard.is_empty() {
                self.said.lock().unwrap().push(heard);
            }
            unheard[0] = rest;
        }
        pieces.clear();
        unheard.retain(|t| !t.is_empty());
        unheard
    }

    /// Sentences heard in full since the last time.
    pub fn take_said(&self) -> Vec<String> {
        std::mem::take(&mut *self.said.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real service: cargo test real_voice -- --ignored --nocapture. Writes /tmp/erudi-phone-voice.wav.
    #[test]
    fn a_missing_key_does_not_cost_the_call() {
        let config = Config { mac_voice: Some("Daniel".into()), ..Config::default() };
        let (voice, trouble) = Voice::or_mac(Err(anyhow::anyhow!("the key is not in the keychain")), &config);
        assert!(matches!(voice, Voice::Mac { name } if name == "Daniel"));
        assert_eq!(trouble.as_deref(), Some("the key is not in the keychain"));
        assert!(Voice::or_mac(Ok(Voice::mac(&config)), &config).1.is_none());
    }

    #[test]
    #[ignore]
    fn real_voice() {
        let mut config = crate::config::load().unwrap();
        for (expressiveness, pitch, speed) in [(None, None, None), (config.mistral_expressiveness, config.voice_pitch, config.voice_speed)] {
            (config.mistral_expressiveness, config.voice_pitch, config.voice_speed) = (expressiveness, pitch, speed);
            let voice = Voice::new(&config).unwrap();
            let mut firsts = Vec::new();
            let mut all = Vec::new();
            for _ in 0..6 {
                let (start, mut first) = (std::time::Instant::now(), None);
                all.clear();
                voice.say("Salut, c'est la voix que tu as choisie, un peu plus grave. Alors, tu en penses quoi ?", false, |s| {
                    if !s.is_empty() {
                        first.get_or_insert_with(|| start.elapsed().as_millis());
                    }
                    all.extend(s);
                    true
                }).unwrap();
                firsts.push(first.unwrap());
            }
            firsts.sort();
            println!("expressive {expressiveness:?}, pitch {pitch:?}, speed {speed:?}: first sound {firsts:?} ms, {:.1} s", all.len() as f32 / 48_000.0);
            let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut wav = hound::WavWriter::create("/tmp/erudi-phone-voice.wav", spec).unwrap();
            all.iter().for_each(|s| wav.write_sample((s.clamp(-1.0, 1.0) * 32_767.0) as i16).unwrap());
        }
    }

    fn cut(pieces: &[&str]) -> Vec<String> {
        let mut s = Sentences::default();
        let mut out: Vec<String> = pieces.iter().flat_map(|p| s.push(p)).collect();
        out.extend(s.finish());
        out
    }

    #[test]
    fn speaks_as_soon_as_a_sentence_is_complete() {
        assert_eq!(cut(&["Sal", "ut ! La version 3", ".5 est prête", ". Je liv", "re ?"]), ["Salut !", "La version 3.5 est prête.", "Je livre ?"]);
        assert_eq!(cut(&["Alors, j'ai regardé le journal des erreurs, et tout est bon."]), ["Alors, j'ai regardé le journal des erreurs,", "et tout est bon."]);
        assert_eq!(cut(&["Oui bien sûr, je m'en occupe."]), ["Oui bien sûr, je m'en occupe."], "too short to be said on its own");
        assert!(cut(&["", " \n"]).is_empty());
    }

    #[test]
    fn says_nothing_that_belongs_on_a_screen() {
        assert_eq!(cut(&["## Bilan\n- **Trois** tests [ici](https://x.y/z) avec `cargo`\n"]), ["Bilan", "Trois tests ici avec cargo"]);
    }

    #[test]
    fn remembers_what_was_heard() {
        let p = Player::default();
        let ids: Vec<u64> = ["one", "two", "three"].iter().map(|t| p.announce(t)).collect();
        for id in ids.iter().rev() {
            assert!(p.add(*id, &vec![0.5; 12_000]), "in any order: they are prepared together");
            p.complete(*id);
        }
        let mut out = vec![9.0; 2 * (12_000 + BREATH + 6_000)];
        p.fill(&mut out, 2); // all of "one", half of "two"
        assert_eq!((out[0], out[1], p.take_said(), p.busy()), (0.5, 0.5, vec!["one".to_string()], true));
        assert_eq!(p.cut(), ["two", "three"]);
        assert!(!p.busy() && p.take_said().is_empty() && !p.add(ids[2], &[0.1]), "late sound of a cut answer is dropped");
        let mut out = vec![9.0; 2 * 14_000];
        p.fill(&mut out, 2); // what was left of "two" fades out instead of stopping dead
        assert!(out[0] > 0.4 && out[6_000] < 0.4 && out[24_100..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn knows_which_sentence_was_cut() {
        assert_eq!(split_heard("Oui. Je livre ce soir. Et demain ?", 25), ("Oui. Je livre ce soir.".into(), "Et demain ?".into()));
        assert_eq!(split_heard("La 3.5 est prête.", 6), (String::new(), "La 3.5 est prête.".into()));
        let p = Player::default();
        let id = p.announce("Un deux trois. Quatre cinq six.");
        p.add(id, &vec![0.5; 48_000]);
        p.complete(id);
        p.fill(&mut vec![0.0; 36_000], 1);
        assert_eq!((p.cut(), p.take_said()), (vec!["Quatre cinq six.".to_string()], vec!["Un deux trois.".to_string()]));
    }

    #[test]
    fn an_aside_is_not_an_answer() {
        let p = Player::default();
        p.aside(vec![0.5; 48_000]);
        p.fill(&mut vec![0.0; 40_000], 1);
        assert!(p.busy() && !p.answering() && !p.noticed());
        assert!(p.cut().is_empty() && p.take_said().is_empty());
    }

    #[test]
    fn a_breath_is_made_audible_and_nothing_comes_before_it() {
        let take = [vec![0.0; 9600], vec![0.02; 9600], vec![0.0; 9600], vec![0.4; 9600]].concat();
        let ready = small_words(take.clone(), true);
        assert_eq!(ready.len(), take.len() - 9600);
        assert!((ready[0] - 0.08).abs() < 0.001 && ready[ready.len() - 1] == 0.4);
        assert_eq!(small_words(take, false)[0], 0.02);
    }

    #[test]
    fn long_pauses_are_shortened_and_short_ones_are_not() {
        let ms = |n: usize| shorter(&vec![0.001; 48 * n]).len() / 48;
        assert_eq!([50, 100, 300, 700].map(ms), [50, 100, 150, 250]);
    }

    #[test]
    fn no_long_blank_between_two_pieces() {
        let p = Player::default();
        for _ in 0..2 {
            let id = p.announce("x");
            p.add(id, &[vec![0.0; 20_000], vec![0.5; 100], vec![0.0; 5_000], vec![0.5; 100], vec![0.0; 30_000]].concat());
            p.complete(id);
        }
        assert!((p.left().unwrap() * 48_000.0) < 2.0 * (5_700.0 + BREATH as f32), "silences inside are kept, those around are not");
    }

    #[test]
    fn joins_samples_split_between_pieces() {
        let bytes: Vec<u8> = [0.5f32, -0.5].iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut d = Pcm24::default();
        let mut all = d.decode(&bytes[..3]);
        all.extend(d.decode(&bytes[3..]));
        assert_eq!(all, [0.25, 0.5, 0.0, -0.5]);
        let mut d = Pcm24::default();
        assert_eq!([d.decode_16(&[0, 64, 0]), d.decode_16(&[192])].concat(), [0.25, 0.5, 0.0, -0.5]);
    }
}
