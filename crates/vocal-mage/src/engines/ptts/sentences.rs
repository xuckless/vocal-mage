//! Cuts text that arrives in arbitrary pieces into sentences ready to speak.

/// A sentence that runs longer than this is cut at a clause, so speech does not wait for it.
const MAX_CHARS: usize = 300;

const MARKS: [char; 4] = ['.', '!', '?', '…'];
/// Quotes, brackets and Markdown emphasis that stay with the sentence they follow.
const CLOSERS: &str = "\"'”’“«»)]}*_";
/// What a sentence may open with, ahead of its first letter.
const OPENERS: &[char] = &['"', '\'', '“', '‘', '„', '«', '»', '(', '[', '¿', '¡'];

/// Words whose full stop does not end a sentence, per language. Only words that come before a name or a number: ones
/// that often close a sentence ("etc.") rely on the next word being lower case instead. Initials need no entry.
const ABBREVIATIONS: &[(&str, &str)] = &[
    ("de", "dr prof hr fr bzw ca vgl nr str evtl ggf inkl sog z d u o"),
    ("en", "mr mrs ms dr prof rev sr jr st mt vs e.g i.e fig approx gen sgt capt lt col hon"),
    ("es", "sr sra srta dr dra prof p.ej núm pág av"),
    ("fr", "mm mme mlle dr pr st ste ex p.ex env cf av bd"),
    ("it", "sig sig.ra dott dr prof ing avv pag es"),
    ("nl", "dhr mevr dr prof bijv bv nl o.a d.w.z m.a.w"),
    ("pt", "sr sra dr dra prof p.ex av pág"),
];

/// A German number with a full stop is an ordinal after one of these words ("der 2. Stock") or before a month
/// ("ab 1. Mai"), and otherwise ends its sentence.
const ORDINAL_CUES: &str =
    "am im der die das den dem des vom zum zur beim jeden jedem jeder jedes ein eine einem einen einer";
const MONTHS: &str = "Januar Februar März April Mai Juni Juli August September Oktober November Dezember";

pub(super) struct Splitter {
    buffer: String,
    abbreviations: &'static str,
    /// German writes ordinals with a full stop: "am 3. Mai".
    ordinals: bool,
}

impl Splitter {
    pub(super) fn new(language: &str) -> Self {
        let abbreviations = ABBREVIATIONS.iter().find(|(code, _)| *code == language).map_or("", |(_, list)| list);
        Self { buffer: String::new(), abbreviations, ordinals: language == "de" }
    }

    /// The sentences `piece` completes. A sentence is complete once what follows it shows it has ended.
    pub(super) fn push(&mut self, piece: &str) -> Vec<String> {
        self.buffer.push_str(piece);
        let mut sentences = Vec::new();
        loop {
            let limit = self.buffer.char_indices().nth(MAX_CHARS).map(|(at, _)| at);
            let end = match (self.boundary(), limit) {
                (Some(end), None) => end,
                (Some(end), Some(limit)) if end <= limit => end,
                (_, Some(limit)) => cut(&self.buffer[..limit]),
                (None, None) => return sentences,
            };
            sentences.extend(trimmed(&self.buffer[..end]));
            self.buffer.drain(..end);
        }
    }

    /// The rest, once no more text will come.
    pub(super) fn finish(self) -> Option<String> {
        trimmed(&self.buffer)
    }

    /// Where the first complete sentence in the buffer ends.
    fn boundary(&self) -> Option<usize> {
        let text = self.buffer.as_str();
        text.char_indices().find_map(|(at, mark)| {
            if mark == '\n' {
                let next = text[at..].trim_start().chars().next()?;
                return (!next.is_lowercase()).then_some(at + 1);
            }
            if !MARKS.contains(&mark) {
                return None;
            }
            let after = &text[at + mark.len_utf8()..];
            let mut rest = after.trim_start_matches(|c| MARKS.contains(&c) || CLOSERS.contains(c));
            let mut closed = after[..after.len() - rest.len()].contains(|c| CLOSERS.contains(c));
            // French puts a space before the closing guillemet; an opening one (German »so«) is glued to its word.
            if let Some(tail) = rest.trim_start().strip_prefix(['»', '”'])
                && !tail.starts_with(char::is_alphanumeric)
            {
                (rest, closed) = (tail, true);
            }
            // No space yet, or none at all: "3.14", "www.example.org".
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            let next = rest.trim_start().trim_start_matches(OPENERS);
            // A lower-case word carries the sentence on: "approx. five", "“Stop!” he said".
            let goes_on = next.chars().next()?.is_lowercase() && (closed || mark == '.' || mark == '…');
            let abbreviated = mark == '.' && self.abbreviated(&text[..at], next);
            (!goes_on && !abbreviated).then_some(text.len() - rest.len())
        })
    }

    /// Whether the full stop between `before` and `next` belongs to the last word of `before`.
    fn abbreviated(&self, before: &str, next: &str) -> bool {
        let sentence = before.trim_start();
        let between = |c: char| c.is_whitespace() || OPENERS.contains(&c);
        let word = sentence.rsplit(between).next().unwrap_or_default();
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        // An initial or the end of an acronym: "J.", "U.S.", "z.B.". The English pronoun "I" is neither.
        let mut last = word.rsplit('.').next().unwrap_or_default().chars();
        let initial = last.next().is_some_and(char::is_uppercase) && last.next().is_none() && word != "I";
        let lower = word.to_lowercase();
        let ordinal = || {
            let previous = sentence[..sentence.len() - word.len()].rsplit(between).find(|w| !w.is_empty());
            let name = next.split(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
            // While text is still arriving, the next word may be the start of a month.
            let whole = name.len() < next.len();
            previous.is_some_and(|w| ORDINAL_CUES.split_whitespace().any(|cue| cue == w.to_lowercase()))
                || MONTHS.split_whitespace().any(|month| month == name || !whole && month.starts_with(name))
        };
        // A number alone is a list marker: "1. Apples".
        digits(sentence)
            || initial
            || (self.ordinals && word.len() <= 2 && digits(word) && ordinal())
            || self.abbreviations.split_whitespace().any(|known| known == lower)
    }
}

/// `text` trimmed, unless that leaves nothing. One without a word in it is kept, for the engine to report.
fn trimmed(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Where to cut an overlong sentence: after its last clause mark, else at its last space, else at its end.
fn cut(window: &str) -> usize {
    window
        .rmatch_indices([',', ';', ':', '—', '–'])
        .map(|(at, mark)| at + mark.len())
        .find(|&end| window[end..].starts_with(char::is_whitespace))
        .filter(|&end| end >= window.len() / 3)
        .or_else(|| window.rfind(char::is_whitespace).filter(|&at| at > 0))
        .unwrap_or(window.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split<'a>(language: &str, pieces: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut splitter = Splitter::new(language);
        let mut sentences: Vec<String> = pieces.into_iter().flat_map(|piece| splitter.push(piece)).collect();
        sentences.extend(splitter.finish());
        sentences
    }

    /// (name, language, text, sentences)
    #[rustfmt::skip]
    const ROWS: &[(&str, &str, &str, &[&str])] = &[
        ("empty", "en", "", &[]),
        ("whitespace", "en", " \n\t ", &[]),
        ("marks only", "en", "... !? — .", &["...", "!?", "— ."]),
        ("two sentences", "en", "Hello there. How are you?", &["Hello there.", "How are you?"]),
        ("no terminal punctuation", "en", "just a few words", &["just a few words"]),
        ("abbreviations", "en", "Dr. Smith met Mrs. Jones on St. Mark Road. They left.", &["Dr. Smith met Mrs. Jones on St. Mark Road.", "They left."]),
        ("e.g.", "en", "Bring fruit, e.g. Apples. Thanks.", &["Bring fruit, e.g. Apples.", "Thanks."]),
        ("initials", "en", "J. K. Rowling wrote it. The U.S. Army read it.", &["J. K. Rowling wrote it.", "The U.S. Army read it."]),
        ("pronoun I", "en", "So do I. Next one.", &["So do I.", "Next one."]),
        ("lower case goes on", "en", "It is approx. five p.m. or so. Yes.", &["It is approx. five p.m. or so.", "Yes."]),
        ("decimals", "en", "Pi is 3.14159. It costs $1,000.50 now.", &["Pi is 3.14159.", "It costs $1,000.50 now."]),
        ("web address", "en", "See www.example.org today. Bye.", &["See www.example.org today.", "Bye."]),
        ("ellipsis", "en", "Wait... what? Well… Fine.", &["Wait... what?", "Well…", "Fine."]),
        ("several marks", "en", "Really?! Yes!!! Good.", &["Really?!", "Yes!!!", "Good."]),
        ("quotes", "en", "\"Stop!\" he said. \"Go.\" Then silence.", &["\"Stop!\" he said.", "\"Go.\"", "Then silence."]),
        ("opening quote", "en", "He asked. \"Why?\" She shrugged.", &["He asked.", "\"Why?\"", "She shrugged."]),
        ("brackets", "en", "It rained (hard.) We stayed.", &["It rained (hard.)", "We stayed."]),
        ("newlines", "en", "Shopping list\n\n- Apples\n- Pears", &["Shopping list", "- Apples", "- Pears"]),
        ("hard wrap", "en", "this line is\nwrapped. Done.", &["this line is\nwrapped.", "Done."]),
        ("numbered list", "en", "1. Apples\n2. Pears", &["1. Apples", "2. Pears"]),
        ("french", "fr", "M. Dupont habite av. Foch. Il a dit « Oui. » Puis il est parti.", &["M. Dupont habite av. Foch.", "Il a dit « Oui. »", "Puis il est parti."]),
        ("french question", "fr", "Ça va ? Très bien, merci !", &["Ça va ?", "Très bien, merci !"]),
        ("german", "de", "Am 3. Mai kommt Dr. Müller, z. B. um 5 Uhr. Er sagt: „Gut.“ Dann geht er.", &["Am 3. Mai kommt Dr. Müller, z. B. um 5 Uhr.", "Er sagt: „Gut.“", "Dann geht er."]),
        ("german guillemets", "de", "Er ging. »Komm«, sagte sie. »Nein.« Dann ging er.", &["Er ging.", "»Komm«, sagte sie.", "»Nein.«", "Dann ging er."]),
        ("german number ends", "de", "Ich bin 25. Er ist 30. Wir gehen.", &["Ich bin 25.", "Er ist 30.", "Wir gehen."]),
        ("german ordinals", "de", "Ab 1. März gilt das. Er wohnt im 2. Stock. Gut.", &["Ab 1. März gilt das.", "Er wohnt im 2. Stock.", "Gut."]),
        ("french opening guillemet", "fr", "Il part. « Non », dit-il. Fin.", &["Il part.", "« Non », dit-il.", "Fin."]),
        ("german compact", "de", "Das gilt z.B. Montags bzw. Freitags. Ende.", &["Das gilt z.B. Montags bzw. Freitags.", "Ende."]),
        ("spanish", "es", "El Sr. García llegó. ¿Qué tal? ¡Muy bien!", &["El Sr. García llegó.", "¿Qué tal?", "¡Muy bien!"]),
        ("portuguese", "pt", "A Dra. Silva chegou. O Sr. Costa saiu.", &["A Dra. Silva chegou.", "O Sr. Costa saiu."]),
        ("italian", "it", "Il dott. Rossi è qui. Sì, lo è. Poi va.", &["Il dott. Rossi è qui.", "Sì, lo è.", "Poi va."]),
        ("dutch", "nl", "Dhr. Jansen en mevr. De Vries komen. Tot ziens.", &["Dhr. Jansen en mevr. De Vries komen.", "Tot ziens."]),
    ];

    #[test]
    fn splits_whatever_the_pieces() {
        for &(name, language, text, expected) in ROWS {
            assert_eq!(split(language, [text]), expected, "{name}, whole");
            for size in [1, 3] {
                let ends: Vec<usize> =
                    text.char_indices().step_by(size).map(|(at, _)| at).chain([text.len()]).collect();
                let pieces = ends.windows(2).map(|w| &text[w[0]..w[1]]);
                assert_eq!(split(language, pieces), expected, "{name}, pieces of {size}");
            }
        }
    }

    #[test]
    fn a_sentence_is_out_as_soon_as_it_has_ended() {
        let mut splitter = Splitter::new("en");
        for (piece, out) in [
            ("The firs", None),
            ("t one.", None),
            (" ", None),
            ("S", Some("The first one.")),
            ("econd costs 3.", None),
            ("5 euros\n", None),
            ("Third", Some("Second costs 3.5 euros")),
        ] {
            assert_eq!(splitter.push(piece), out.into_iter().collect::<Vec<_>>(), "after {piece:?}");
        }
        assert_eq!(splitter.finish().as_deref(), Some("Third"));
    }

    #[test]
    fn overlong_sentences_are_cut_without_losing_words() {
        let rows = [
            ("at a clause", "alpha beta gamma, ".repeat(40), ","),
            ("at a space", "alpha beta gamma ".repeat(40), "a"),
            ("inside a word", "x".repeat(1000), "x"),
        ];
        for (name, text, ending) in rows {
            let mut splitter = Splitter::new("en");
            let mut sentences = splitter.push(&text);
            assert!(!sentences.is_empty(), "{name}: nothing before finish");
            sentences.extend(splitter.finish());
            assert!(sentences.iter().all(|s| s.chars().count() <= MAX_CHARS), "{name}");
            assert!(sentences[0].ends_with(ending), "{name}: {:?}", sentences[0]);
            let squeeze = |s: &str| s.split_whitespace().collect::<String>();
            assert_eq!(squeeze(&sentences.concat()), squeeze(&text), "{name}");
        }
    }
}
