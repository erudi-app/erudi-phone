//! Decides when the other side starts talking, pauses, and has finished. Pure logic, no audio device.

/// Louder than this is speech. Seen on real calls: speech 0.0011 and more, line noise 0.0004 at most.
const SPEECH: f32 = 0.0008;
pub const RATE: usize = 48_000;
const FRAME: usize = RATE / 50; // 20 ms
/// This much speech is needed to count: shorter is a click or a breath.
const START: usize = 6;
/// A pause long enough to start transcribing, in case it is the end.
const PAUSE: usize = 15;
/// Silence that ends a turn.
const END: usize = 35;
/// Kept from before the first loud frame, so that the first syllable is not cut.
const LEAD: usize = 15;

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Someone started to talk.
    Start,
    /// Everything said so far in this turn. It may go on.
    Pause(Vec<f32>),
    /// The turn is over. Nothing was added since the last `Pause`.
    End,
}

#[derive(Default)]
pub struct Ear {
    rest: Vec<f32>,
    turn: Vec<f32>,
    loud: usize,
    quiet: usize,
    talking: bool,
}

pub fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

impl Ear {
    pub fn hear(&mut self, samples: &[f32]) -> Vec<Heard> {
        self.rest.extend(samples);
        let whole = self.rest.len() / FRAME * FRAME;
        let ready: Vec<f32> = self.rest.drain(..whole).collect();
        ready.chunks(FRAME).filter_map(|frame| self.frame(frame)).collect()
    }

    fn frame(&mut self, frame: &[f32]) -> Option<Heard> {
        let loud = loudness(frame) > SPEECH;
        self.turn.extend(frame);
        if !self.talking {
            self.loud = if loud { self.loud + 1 } else { self.loud.saturating_sub(1) };
            if self.loud >= START {
                self.talking = true;
                self.quiet = 0;
                return Some(Heard::Start);
            }
            let keep = (LEAD + START) * FRAME;
            if self.turn.len() > keep {
                self.turn.drain(..self.turn.len() - keep);
            }
            return None;
        }
        if loud {
            self.quiet = 0;
            return None;
        }
        self.quiet += 1;
        match self.quiet {
            PAUSE => Some(Heard::Pause(self.turn.clone())),
            END => {
                self.turn.clear();
                (self.talking, self.loud, self.quiet) = (false, 0, 0);
                Some(Heard::End)
            }
            _ => None,
        }
    }
}

/// 48 kHz to the 16 kHz of speech recognition, at a comfortable level.
pub fn for_recognition(samples: &[f32]) -> Vec<i16> {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let gain = if peak > 0.0 { (0.5 / peak).min(200.0) } else { 1.0 };
    samples.chunks_exact(3).map(|c| ((c[0] + c[1] + c[2]) / 3.0 * gain * 32_767.0) as i16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(ms: usize, level: f32) -> Vec<f32> {
        (0..RATE / 1000 * ms).map(|i| (i as f32 * 0.05).sin() * level).collect()
    }
    fn names(heard: &[Heard]) -> Vec<&'static str> {
        heard.iter().map(|h| match h { Heard::Start => "start", Heard::Pause(_) => "pause", Heard::End => "end" }).collect()
    }

    #[test]
    fn a_sentence_with_a_hesitation_is_one_turn() {
        let mut ear = Ear::default();
        let audio = [sound(500, 0.0), sound(600, 0.004), sound(400, 0.0), sound(600, 0.004), sound(900, 0.0)].concat();
        // Fed in odd pieces, as an audio device does.
        let heard: Vec<Heard> = audio.chunks(501).flat_map(|c| ear.hear(c)).collect();
        assert_eq!(names(&heard), ["start", "pause", "pause", "end"]);
        let Heard::Pause(all) = &heard[2] else { unreachable!() };
        let seconds = all.len() as f32 / RATE as f32;
        assert!((1.9..2.4).contains(&seconds), "both halves and a little silence: {seconds}");
        assert_eq!(names(&ear.hear(&[sound(300, 0.004), sound(900, 0.0)].concat())), ["start", "pause", "end"], "ready for the next one");
    }

    #[test]
    fn noise_and_clicks_are_not_speech() {
        let mut ear = Ear::default();
        let clicks: Vec<f32> = (0..20).flat_map(|_| [sound(40, 0.02), sound(300, 0.0)].concat()).collect();
        assert!(ear.hear(&clicks).is_empty());
        assert!(ear.hear(&sound(3000, 0.0005)).is_empty());
    }

    #[test]
    fn a_weak_voice_is_made_louder_for_recognition() {
        let out = for_recognition(&sound(100, 0.01));
        assert_eq!(out.len(), 1600);
        assert!((15_000..17_000).contains(&out.iter().map(|s| s.unsigned_abs()).max().unwrap()));
        assert!(for_recognition(&vec![0.0; 300]).iter().all(|s| *s == 0));
    }
}
