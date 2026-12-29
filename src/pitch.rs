//! Makes a voice deeper or faster, one without the other, piece by piece as the sound arrives.
//! Overlapping slices are first put closer together (the voice gets faster), then everything is played slower.

const SLICE: usize = 1440; // 30 ms at 48 kHz
const HOP: usize = SLICE / 2;
/// How far a slice may move to line up with the previous one.
const SEARCH: usize = 384;

pub struct Pitch {
    factor: f64,
    speed: f64,
    input: Vec<f32>,
    /// Where the next slice should start in `input`.
    next: f64,
    /// Second half of the last slice, not yet mixed with the next one.
    tail: Vec<f32>,
    /// What would naturally have followed the last slice's first half.
    follow: usize,
    fast: Vec<f32>,
    at: f64,
}

impl Pitch {
    /// 1.0 changes nothing, 0.93 is slightly deeper.
    pub fn new(factor: f64, speed: f64) -> Self {
        Self { factor, speed, input: Vec::new(), next: 0.0, tail: Vec::new(), follow: 0, fast: Vec::new(), at: 0.0 }
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.factor == 1.0 && self.speed == 1.0 {
            return samples.to_vec();
        }
        self.input.extend(samples);
        while self.next as usize + SEARCH + SLICE <= self.input.len() && self.follow + HOP <= self.input.len() {
            self.slice();
        }
        // Forget what no slice will need again.
        let old = (self.next as usize).saturating_sub(SEARCH).min(self.follow);
        self.input.drain(..old);
        self.next -= old as f64;
        self.follow -= old;
        self.slower()
    }

    /// What is still held back, at the end of a sentence.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.factor == 1.0 && self.speed == 1.0 {
            return Vec::new();
        }
        let mut out = self.push(&vec![0.0; SEARCH + SLICE + HOP]);
        out.extend(self.slower());
        out
    }

    fn slice(&mut self) {
        let wanted = self.next as usize;
        let start = if self.tail.is_empty() {
            wanted
        } else {
            let follow = &self.input[self.follow..self.follow + HOP];
            let likeness = |from: usize| {
                let (mut dot, mut energy) = (0f32, 1e-9f32);
                for (a, b) in follow.iter().zip(&self.input[from..]).step_by(4) {
                    dot += a * b;
                    energy += b * b;
                }
                dot / energy.sqrt()
            };
            (wanted.saturating_sub(SEARCH)..=wanted + SEARCH).step_by(2).max_by(|a, b| likeness(*a).total_cmp(&likeness(*b))).unwrap_or(wanted)
        };
        let slice = &self.input[start..start + SLICE];
        if self.tail.is_empty() {
            self.fast.extend(&slice[..HOP]);
        } else {
            self.fast.extend(self.tail.iter().zip(slice).enumerate().map(|(i, (old, new))| {
                let mix = i as f32 / HOP as f32;
                old * (1.0 - mix) + new * mix
            }));
        }
        self.tail = slice[HOP..].to_vec();
        self.follow = start + HOP;
        self.next += HOP as f64 * self.speed / self.factor;
    }

    fn slower(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        while self.at as usize + 1 < self.fast.len() {
            let (i, part) = (self.at as usize, self.at.fract() as f32);
            out.push(self.fast[i] * (1.0 - part) + self.fast[i + 1] * part);
            self.at += self.factor;
        }
        let old = (self.at as usize).min(self.fast.len());
        self.fast.drain(..old);
        self.at -= old as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crossings(samples: &[f32]) -> usize {
        samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn deeper_but_not_slower() {
        let voice: Vec<f32> = (0..96_000).map(|i| (i as f32 / 48_000.0 * 200.0 * std::f32::consts::TAU).sin() * 0.5).collect();
        let mut pitch = Pitch::new(0.93, 1.0);
        let mut out: Vec<f32> = voice.chunks(777).flat_map(|c| pitch.push(c)).collect();
        out.extend(pitch.finish());
        assert!((96_000..99_500).contains(&out.len()), "same length, plus a short silence: {}", out.len());
        let hertz = crossings(&out[24_000..72_000]);
        assert!((183..=189).contains(&hertz), "{hertz} Hz instead of 186");
        let jump = out[..90_000].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        assert!(jump < 0.03, "no click: {jump}");
    }

    #[test]
    fn faster_but_not_higher() {
        let voice: Vec<f32> = (0..144_000).map(|i| (i as f32 / 48_000.0 * 200.0 * std::f32::consts::TAU).sin() * 0.5).collect();
        let mut pitch = Pitch::new(1.0, 1.5);
        let mut out: Vec<f32> = voice.chunks(777).flat_map(|c| pitch.push(c)).collect();
        out.extend(pitch.finish());
        assert!((95_000..99_500).contains(&out.len()), "{}", out.len());
        let hertz = crossings(&out[24_000..72_000]);
        assert!((197..=203).contains(&hertz), "{hertz} Hz instead of 200");
    }

    #[test]
    fn starts_quickly_and_can_be_off() {
        let mut pitch = Pitch::new(0.93, 1.0);
        assert!(!pitch.push(&vec![0.1; 48 * 50]).is_empty(), "50 ms of sound are enough to begin");
        assert_eq!(Pitch::new(1.0, 1.0).push(&[0.1, 0.2]), [0.1, 0.2]);
    }
}
