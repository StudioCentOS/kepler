//! The text side of the Kokoro voice: from phonemes to the numbers its model reads.

/// Phonemes the model takes in one go.
pub const LONGEST: usize = 500;
/// Samples per second of the voice.
pub const RATE: usize = 24_000;
/// Numbers in one style row; a voice has a row for each phoneme count.
pub const STYLE: usize = 256;

const PUNCTUATION: &str = ";:,.!?—…";

pub fn tokens(phonemes: &str) -> Vec<i64> {
    let known = phonemes
        .chars()
        .filter_map(|c| VOCABULARY.iter().find(|(p, _)| *p == c));
    known.map(|(_, number)| *number).take(LONGEST).collect()
}

/// The row of a voice file for this many phonemes.
pub fn style(voice: &[f32], count: usize) -> Option<&[f32]> {
    let rows = voice.len() / STYLE;
    let row = count.max(1).min(rows).checked_sub(1)?;
    voice.get(row * STYLE..(row + 1) * STYLE)
}

/// The words and the punctuation after them: the phonemiser loses punctuation, and the voice needs it to pause.
pub fn clauses(text: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(|c| PUNCTUATION.contains(c)).unwrap_or(rest.len());
        let marks: String = rest[end..]
            .chars()
            .take_while(|c| PUNCTUATION.contains(*c))
            .collect();
        out.push((rest[..end].trim(), marks.clone()));
        rest = rest[end + marks.len()..].trim_start();
    }
    out
}

#[rustfmt::skip]
const VOCABULARY: &[(char, i64)] = &[
    (';', 1),
    (':', 2),
    (',', 3),
    ('.', 4),
    ('!', 5),
    ('?', 6),
    ('—', 9),
    ('…', 10),
    ('"', 11),
    ('(', 12),
    (')', 13),
    ('“', 14),
    ('”', 15),
    (' ', 16),
    ('\u{303}', 17),
    ('ʣ', 18),
    ('ʥ', 19),
    ('ʦ', 20),
    ('ʨ', 21),
    ('ᵝ', 22),
    ('ꭧ', 23),
    ('A', 24),
    ('I', 25),
    ('O', 31),
    ('Q', 33),
    ('S', 35),
    ('T', 36),
    ('W', 39),
    ('Y', 41),
    ('ᵊ', 42),
    ('a', 43),
    ('b', 44),
    ('c', 45),
    ('d', 46),
    ('e', 47),
    ('f', 48),
    ('h', 50),
    ('i', 51),
    ('j', 52),
    ('k', 53),
    ('l', 54),
    ('m', 55),
    ('n', 56),
    ('o', 57),
    ('p', 58),
    ('q', 59),
    ('r', 60),
    ('s', 61),
    ('t', 62),
    ('u', 63),
    ('v', 64),
    ('w', 65),
    ('x', 66),
    ('y', 67),
    ('z', 68),
    ('ɑ', 69),
    ('ɐ', 70),
    ('ɒ', 71),
    ('æ', 72),
    ('β', 75),
    ('ɔ', 76),
    ('ɕ', 77),
    ('ç', 78),
    ('ɖ', 80),
    ('ð', 81),
    ('ʤ', 82),
    ('ə', 83),
    ('ɚ', 85),
    ('ɛ', 86),
    ('ɜ', 87),
    ('ɟ', 90),
    ('ɡ', 92),
    ('ɥ', 99),
    ('ɨ', 101),
    ('ɪ', 102),
    ('ʝ', 103),
    ('ɯ', 110),
    ('ɰ', 111),
    ('ŋ', 112),
    ('ɳ', 113),
    ('ɲ', 114),
    ('ɴ', 115),
    ('ø', 116),
    ('ɸ', 118),
    ('θ', 119),
    ('œ', 120),
    ('ɹ', 123),
    ('ɾ', 125),
    ('ɻ', 126),
    ('ʁ', 128),
    ('ɽ', 129),
    ('ʂ', 130),
    ('ʃ', 131),
    ('ʈ', 132),
    ('ʧ', 133),
    ('ʊ', 135),
    ('ʋ', 136),
    ('ʌ', 138),
    ('ɣ', 139),
    ('ɤ', 140),
    ('χ', 142),
    ('ʎ', 143),
    ('ʒ', 147),
    ('ʔ', 148),
    ('ˈ', 156),
    ('ˌ', 157),
    ('ː', 158),
    ('ʰ', 162),
    ('ʲ', 164),
    ('↓', 169),
    ('→', 171),
    ('↗', 172),
    ('↘', 173),
    ('ᵻ', 177),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_phonemes_become_numbers_and_the_others_are_dropped() {
        assert_eq!(tokens("a, b"), [43, 3, 16, 44]);
        assert_eq!(tokens("a@b"), [43, 44]);
        assert_eq!(tokens(&"a".repeat(900)).len(), LONGEST);
    }

    #[test]
    fn a_style_row_exists_for_every_length() {
        let voice: Vec<f32> = (0..3 * STYLE).map(|n| (n / STYLE) as f32).collect();
        assert_eq!(style(&voice, 1).unwrap()[0], 0.0);
        assert_eq!(style(&voice, 99).unwrap()[0], 2.0);
        assert!(style(&[], 4).is_none());
    }

    #[test]
    fn punctuation_stays_with_its_words() {
        let expected = [
            ("Hello", ", ".trim().to_string()),
            ("all", "?!".into()),
            ("Bye", String::new()),
        ];
        assert_eq!(clauses("Hello, all?! Bye"), expected);
    }
}
