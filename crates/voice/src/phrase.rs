//! Cuts the microphone into phrases from the speech probability of each frame.

/// Samples per second of the microphone and of the recogniser.
pub const RATE: usize = 16_000;
/// Samples per frame: what the speech detector wants, 32 ms.
pub const FRAME: usize = 512;

const START: f32 = 0.6;
const STAY: f32 = 0.35;
/// Frames of speech in a row that open a phrase: a click or a cough is shorter.
const OPENING: usize = 4;
/// Frames kept from before the opening, so the first letter is not cut.
const BEFORE: usize = 14;
const LONGEST: usize = 30 * RATE / FRAME;

#[derive(Debug, PartialEq)]
pub enum Heard {
    Nothing,
    Started,
    Phrase(Vec<f32>),
}

pub struct Phrases {
    silence_to_end: usize,
    before: Vec<f32>,
    phrase: Vec<f32>,
    speaking: usize,
    silent: usize,
    open: bool,
}

impl Phrases {
    pub fn new(end_silence_seconds: f32) -> Self {
        let frames = (end_silence_seconds * RATE as f32 / FRAME as f32).round() as usize;
        Self {
            silence_to_end: frames.max(5),
            before: Vec::new(),
            phrase: Vec::new(),
            speaking: 0,
            silent: 0,
            open: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self {
            silence_to_end: self.silence_to_end,
            ..Self::new(1.0)
        };
    }

    pub fn push(&mut self, frame: &[f32], probability: f32) -> Heard {
        if !self.open {
            self.before.extend_from_slice(frame);
            let extra = self.before.len().saturating_sub(BEFORE * FRAME);
            self.before.drain(..extra);
            self.speaking = if probability >= START {
                self.speaking + 1
            } else {
                0
            };
            if self.speaking < OPENING {
                return Heard::Nothing;
            }
            self.open = true;
            self.silent = 0;
            self.phrase = std::mem::take(&mut self.before);
            return Heard::Started;
        }
        self.phrase.extend_from_slice(frame);
        self.silent = if probability >= STAY {
            0
        } else {
            self.silent + 1
        };
        if self.silent < self.silence_to_end && self.phrase.len() < LONGEST * FRAME {
            return Heard::Nothing;
        }
        let phrase = std::mem::take(&mut self.phrase);
        self.reset();
        Heard::Phrase(phrase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(probabilities: &[(f32, usize)]) -> Vec<Heard> {
        let mut phrases = Phrases::new(0.8);
        let mut out = Vec::new();
        for (probability, times) in probabilities {
            for _ in 0..*times {
                match phrases.push(&[0.1; FRAME], *probability) {
                    Heard::Nothing => {}
                    heard => out.push(heard),
                }
            }
        }
        out
    }

    #[test]
    fn a_phrase_keeps_its_start_and_ends_after_the_silence() {
        let heard = run(&[(0.0, 50), (0.9, 40), (0.1, 10), (0.5, 5), (0.0, 25)]);
        assert_eq!(heard[0], Heard::Started);
        let Heard::Phrase(samples) = &heard[1] else {
            panic!("no phrase")
        };
        assert_eq!(samples.len(), (BEFORE + 36 + 10 + 5 + 25) * FRAME);
        assert_eq!(heard.len(), 2);
    }

    #[test]
    fn a_click_opens_nothing_and_an_endless_voice_is_cut() {
        assert!(run(&[(0.9, 3), (0.0, 40), (0.9, 2), (0.0, 40)]).is_empty());
        let heard = run(&[(0.9, LONGEST + 10)]);
        assert!(matches!(heard[1], Heard::Phrase(_)));
    }
}
