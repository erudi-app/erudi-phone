//! Decides when the other side starts talking, pauses, and has finished. Pure logic, no audio device.

use std::time::Duration;

/// Louder than this is speech. Seen on real calls: speech 0.0011 and more, line noise 0.0004 at most.
const SPEECH: f32 = 0.0008;
pub const RATE: usize = 48_000;
const FRAME: usize = RATE / 50; // 20 ms
/// This much speech is needed to count: shorter is a click or a breath.
const START: usize = 6;
/// A pause long enough to start transcribing, in case it is the end.
const PAUSE: usize = 10;
/// From here on, whoever listens is asked at every frame whether the sentence sounds finished.
const SILENCE: usize = 16;
/// Silence that ends it anyway.
const END: usize = 110;
/// After a pause, this much voice is not a click.
const RESUMES: usize = 3;
/// This much voice is someone who wants to speak, not an "ok" or a "hmm".
const INSISTS: usize = 25;
/// Nobody talks for 30 s without the shortest pause: this is a noise. What there is is transcribed, and listening starts again.
const ENDLESS: usize = 1500;
/// Kept from before the first loud frame, so that the first syllable is not cut.
const LEAD: usize = 15;

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Someone started to talk.
    Start,
    /// Sound of the turn, as it comes.
    Speech(Vec<f32>),
    /// Everything said so far in this turn. It may go on.
    Pause(Vec<f32>),
    /// They go on after a pause, in the same turn.
    Resumes,
    /// They have been talking for more than a word.
    Insists,
    /// Quiet for that long. If the sentence is complete, `finish` must be called.
    Silence(Duration),
    /// The turn is over. Nothing was added since the last `Pause`.
    End,
}

/// Tells a voice from a tap on the phone, a ringing tone or the noise of a street, which volume alone cannot do.
struct Voices {
    detector: Box<earshot::Detector>,
    level: Level,
    samples: Vec<i16>,
    /// Frames for which the last voice still counts: consonants and tiny gaps are part of speech.
    held: usize,
    /// How loud the owner is. Somebody talking behind them is much fainter.
    usual: f32,
}

/// Fainter than this part of the usual, it is somebody else.
const BEHIND: f32 = 0.2;

/// How sure the detector must be, for a voice to begin and to go on.
/// Measured: voices 0.9 and more, taps 0.2, ringing 0.4, street and hiss 0.55 at most.
const BEGINS: f32 = 0.8;
const GOES_ON: f32 = 0.6;
const HELD: usize = 4;

impl Voices {
    fn hear(&mut self, frame: &[f32], talking: bool) -> bool {
        self.samples.extend(self.level.apply(frame));
        self.held = self.held.saturating_sub(1);
        while self.samples.len() >= 256 {
            let piece: Vec<i16> = self.samples.drain(..256).collect();
            if self.detector.predict(piece.as_slice()).as_f32() >= if talking { GOES_ON } else { BEGINS } {
                self.held = HELD;
            }
        }
        let loud = loudness(frame);
        // Forgotten little by little, in case they put the phone down.
        self.usual *= 0.9995;
        if self.held > 0 && loud > self.usual * BEHIND {
            if talking {
                self.usual += (loud - self.usual) * 0.02;
            }
            return true;
        }
        false
    }
}

#[derive(Default)]
pub struct Ear {
    /// Without it, anything loud enough is a voice.
    voices: Option<Voices>,
    rest: Vec<f32>,
    turn: Vec<f32>,
    loud: usize,
    quiet: usize,
    voiced: usize,
    /// Frames since the last pause.
    breathless: usize,
    talking: bool,
    /// Frames of voice since the last pause, until it is certain that they go on.
    again: Option<usize>,
    /// How much of the turn has been given as `Speech`.
    given: usize,
}

pub fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

impl Ear {
    /// For real calls.
    pub fn attentive() -> Self {
        let mut detector = earshot::Detector::default_boxed();
        for _ in 0..60 {
            detector.predict([0i16; 256].as_slice()); // the first sound it ever hears always looks like a voice
        }
        Self { voices: Some(Voices { detector, level: Level::default(), samples: Vec::new(), held: 0, usual: 0.0 }), ..Self::default() }
    }

    pub fn hear(&mut self, samples: &[f32]) -> Vec<Heard> {
        self.rest.extend(samples);
        let whole = self.rest.len() / FRAME * FRAME;
        let ready: Vec<f32> = self.rest.drain(..whole).collect();
        let mut out = Vec::new();
        for frame in ready.chunks(FRAME) {
            let event = self.frame(frame);
            if let Some(Heard::Pause(_)) = event {
                out.extend(self.speech());
            }
            out.extend(event);
            if self.breathless >= ENDLESS {
                self.finish();
                out.push(Heard::End);
            }
        }
        out.extend(self.speech());
        out
    }

    fn speech(&mut self) -> Option<Heard> {
        let new = self.turn.get(self.given..).filter(|new| self.talking && !new.is_empty())?.to_vec();
        self.given = self.turn.len();
        Some(Heard::Speech(new))
    }

    fn frame(&mut self, frame: &[f32]) -> Option<Heard> {
        // Always asked, so that it follows the sound without a hole.
        let voice = self.voices.as_mut().is_none_or(|v| v.hear(frame, self.talking));
        let loud = voice && loudness(frame) > SPEECH;
        self.turn.extend(frame);
        if !self.talking {
            self.loud = if loud { self.loud + 1 } else { self.loud.saturating_sub(1) };
            if self.loud >= START {
                self.talking = true;
                self.quiet = 0;
                self.voiced = START;
                return Some(Heard::Start);
            }
            let keep = (LEAD + START) * FRAME;
            if self.turn.len() > keep {
                self.turn.drain(..self.turn.len() - keep);
            }
            return None;
        }
        self.breathless += 1;
        if loud && self.breathless >= ENDLESS {
            return Some(Heard::Pause(self.turn.clone()));
        }
        if loud {
            self.quiet = 0;
            self.voiced += 1;
            if let Some(again) = &mut self.again {
                *again += 1;
                if *again == RESUMES {
                    self.again = None;
                    if self.voiced != INSISTS {
                        return Some(Heard::Resumes);
                    }
                }
            }
            return (self.voiced == INSISTS).then_some(Heard::Insists);
        }
        self.quiet += 1;
        match self.quiet {
            PAUSE => {
                self.breathless = 0;
                self.again = Some(0);
                Some(Heard::Pause(self.turn.clone()))
            }
            END => {
                self.finish();
                Some(Heard::End)
            }
            quiet if quiet >= SILENCE => Some(Heard::Silence(Duration::from_millis(20 * quiet as u64))),
            _ => None,
        }
    }

    /// How long there has been a voice in this turn.
    pub fn voiced(&self) -> Duration {
        Duration::from_millis(20 * self.voiced as u64)
    }

    /// The turn that was going on, when the call ends in the middle of it.
    pub fn unfinished(&mut self) -> Option<Vec<f32>> {
        self.talking.then(|| std::mem::take(&mut self.turn))
    }

    /// Ready for the next turn.
    pub fn finish(&mut self) {
        self.turn.clear();
        self.given = 0;
        self.again = None;
        (self.talking, self.loud, self.quiet, self.breathless) = (false, 0, 0, 0);
    }
}

/// Brings a weak line to a comfortable level, piece by piece, without knowing what comes next.
pub struct Level(f32);

impl Default for Level {
    fn default() -> Self {
        Self(0.02) // seen on real calls
    }
}

impl Level {
    /// 48 kHz to 16 kHz.
    pub fn apply(&mut self, samples: &[f32]) -> Vec<i16> {
        let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        self.0 = peak.max(self.0 * 0.995).max(0.005);
        let gain = 0.5 / self.0;
        samples.as_chunks::<3>().0.iter().map(|c| ((c[0] + c[1] + c[2]) / 3.0 * gain * 32_767.0) as i16).collect()
    }
}

/// 48 kHz to the 16 kHz of speech recognition, at a comfortable level.
pub fn for_recognition(samples: &[f32]) -> Vec<i16> {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let gain = if peak > 0.0 { (0.5 / peak).min(200.0) } else { 1.0 };
    samples.as_chunks::<3>().0.iter().map(|c| ((c[0] + c[1] + c[2]) / 3.0 * gain * 32_767.0) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(ms: usize, level: f32) -> Vec<f32> {
        (0..RATE / 1000 * ms).map(|i| (i as f32 * 0.05).sin() * level).collect()
    }
    fn names(heard: &[Heard]) -> Vec<&'static str> {
        heard.iter().filter_map(|h| match h { Heard::Start => Some("start"), Heard::Pause(_) => Some("pause"), Heard::Insists => Some("insists"), Heard::Resumes => Some("resumes"), Heard::Silence(_) => Some("silence"), Heard::End => Some("end"), Heard::Speech(_) => None }).fold(Vec::new(), |mut all, name| { if all.last() != Some(&name) { all.push(name) } all })
    }

    #[test]
    fn a_sentence_with_a_hesitation_is_one_turn() {
        let mut ear = Ear::default();
        let audio = [sound(500, 0.0), sound(600, 0.004), sound(400, 0.0), sound(600, 0.004), sound(1000, 0.0)].concat();
        // Fed in odd pieces, as an audio device does.
        let heard: Vec<Heard> = audio.chunks(501).flat_map(|c| ear.hear(c)).collect();
        assert_eq!(names(&heard), ["start", "insists", "pause", "silence", "resumes", "pause", "silence"]);
        let last = heard.iter().rposition(|h| matches!(h, Heard::Pause(_))).unwrap();
        let Heard::Pause(all) = &heard[last] else { unreachable!() };
        let live: Vec<f32> = heard[..last].iter().flat_map(|h| if let Heard::Speech(s) = h { s.clone() } else { vec![] }).collect();
        assert_eq!(&live, all, "given as it came, nothing missing or repeated");
        let seconds = all.len() as f32 / RATE as f32;
        assert!((1.9..2.4).contains(&seconds), "both halves and a little silence: {seconds}");
        ear.finish();
        assert_eq!(names(&ear.hear(&[sound(300, 0.004), sound(2300, 0.0)].concat())), ["start", "pause", "silence", "end"], "ready for the next one, a short one");
    }

    /// On sounds of one's own: ERUDI_PHONE_WAVS="a.wav:b.wav" (48 kHz mono) cargo test what_it_hears -- --ignored --nocapture
    #[test]
    #[ignore]
    fn what_it_hears() {
        for file in std::env::var("ERUDI_PHONE_WAVS").unwrap().split(':') {
            let samples: Vec<f32> = hound::WavReader::open(file).unwrap().into_samples::<i16>().map(|s| s.unwrap() as f32 / 32_768.0).collect();
            for (name, mut ear) in [("volume", Ear::default()), ("voice ", Ear::attentive())] {
                let (mut out, mut spent) = (Vec::new(), Duration::ZERO);
                for (i, frame) in samples.chunks(FRAME).enumerate() {
                    let start = std::time::Instant::now();
                    let heard = ear.hear(frame);
                    spent += start.elapsed();
                    for h in heard {
                        match h {
                            Heard::Speech(_) | Heard::Silence(_) => {}
                            Heard::Pause(_) => out.push(format!("pause {:.2}", i as f32 / 50.0)),
                            Heard::Start => out.push(format!("START {:.2}", i as f32 / 50.0)),
                            Heard::Insists => out.push(format!("insists {:.2}", i as f32 / 50.0)),
                            Heard::Resumes => out.push(format!("resumes {:.2}", i as f32 / 50.0)),
                            Heard::End => out.push(format!("end {:.2}", i as f32 / 50.0)),
                        }
                    }
                }
                println!("{:24} {name} {:>5} µs/frame: {}", file.rsplit('/').next().unwrap(), spent.as_micros() / (samples.len() / FRAME) as u128, out.join(", "));
            }
        }
    }

    #[test]
    fn a_noise_without_end_does_not_make_it_deaf() {
        let mut ear = Ear::default();
        let heard = ear.hear(&sound(31_000, 0.0013));
        assert_eq!(names(&heard), ["start", "insists", "pause", "end", "start", "insists"]);
    }

    #[test]
    fn noise_and_clicks_are_not_speech() {
        let mut ear = Ear::default();
        let clicks: Vec<f32> = (0..20).flat_map(|_| [sound(40, 0.02), sound(300, 0.0)].concat()).collect();
        assert!(ear.hear(&clicks).is_empty());
        assert!(ear.hear(&sound(3000, 0.0005)).is_empty());
    }

    #[test]
    fn the_level_follows_the_voice() {
        let mut level = Level::default();
        let loud = |out: Vec<i16>| out.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((15_000..17_000).contains(&loud(level.apply(&sound(100, 0.3)))), "never saturated");
        for _ in 0..4000 {
            level.apply(&sound(20, 0.01));
        }
        assert!((15_000..17_000).contains(&loud(level.apply(&sound(100, 0.01)))));
        assert!(loud(level.apply(&sound(100, 0.0001))) < 1000, "noise stays noise");
    }

    #[test]
    fn a_weak_voice_is_made_louder_for_recognition() {
        let out = for_recognition(&sound(100, 0.01));
        assert_eq!(out.len(), 1600);
        assert!((15_000..17_000).contains(&out.iter().map(|s| s.unsigned_abs()).max().unwrap()));
        assert!(for_recognition(&vec![0.0; 300]).iter().all(|s| *s == 0));
    }
}
