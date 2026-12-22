//! Le chrono NBA donne une durée. Une heure de diffusion, un score ou un
//! pourcentage de réussite peuvent figurer dans la même intervention.

use regex::{Captures, Regex};
use std::borrow::Cow;
use std::sync::LazyLock;

// Parakeet et Whisper peuvent écrire « 8:20 », « 8: 20 » ou « eight twenty ».
// Exiger un indice de jeu juste après le nombre, jamais le seul « 8:20 ».
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ix)\b
        (?:(1[0-2]|0?[0-9])(?:\s*:\s*|\s+)([0-5][0-9])
        |(one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve)
         [\s-]+((?:twenty|thirty|forty|fifty)(?:[\s-]+(?:one|two|three|four|five|six|seven|eight|nine))?
         |oh[\s-]+(?:one|two|three|four|five|six|seven|eight|nine)
         |ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen))
        \b").unwrap()
});

static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)^[\s,]+(?:here\s+)?in\s+(?:the\s+|this\s+)?
        (?:(?:(?:first|second|third|fourth|1st|2nd|3rd|4th|opening|final)\s+)?
            (?:quarter|half|period|game|overtime)\b
          |(?:first|second|third|fourth|1st|2nd|3rd|4th)(?:[,.!?;]|$))",
    )
    .unwrap()
});
static REMAINING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ix)^[\s,]+(?:still\s+)?(?:left|remaining|to\s+(?:go|play)|on\s+the\s+(?:game\s+)?clock|mark)\b").unwrap()
});

fn number(s: &str) -> Option<u8> {
    const WORDS: &str = "oh one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen";
    let mut total = 0;
    for word in s
        .to_ascii_lowercase()
        .split_whitespace()
        .flat_map(|w| w.split('-'))
    {
        total += match word {
            "twenty" => 20,
            "thirty" => 30,
            "forty" => 40,
            "fifty" => 50,
            _ => WORDS.split_whitespace().position(|w| w == word)? as u8,
        };
    }
    Some(total)
}

fn clock(en: &str, c: &Captures<'_>) -> Option<(u8, u8, bool)> {
    let time = c.get(0)?;
    let after = &en[time.end()..];
    let period = PERIOD.is_match(after);
    if !period && !REMAINING.is_match(after) {
        return None;
    }
    let (m, s): (u8, u8) = if c.get(1).is_some() {
        (c[1].parse().ok()?, c[2].parse().ok()?)
    } else {
        (number(&c[3])?, number(&c[4])?)
    };
    (m < 12 || s == 0).then_some((m, s, period))
}

fn duration(m: u8, s: u8, french: bool) -> String {
    let mut parts = Vec::new();
    if m > 0 {
        parts.push(format!("{m} minute{}", if m == 1 { "" } else { "s" }));
    }
    if s > 0 || m == 0 {
        let unit = if french { "seconde" } else { "second" };
        parts.push(format!("{s} {unit}{}", if s == 1 { "" } else { "s" }));
    }
    parts.join(if french { " et " } else { " and " })
}

/// Lever l'ambiguïté avant la traduction, sans changer la transcription.
pub(super) fn source(en: &str) -> Cow<'_, str> {
    CLOCK.replace_all(en, |c: &Captures| match clock(en, c) {
        Some((m, s, period)) => {
            let left = if period { " left" } else { "" };
            format!("{}{left}", duration(m, s, false))
        }
        None => c[0].to_owned(),
    })
}

/// Rattrape une heure écrite malgré la consigne, y compris au moment de
/// doubler d'anciens sous-titres. Ne changer que la valeur attestée en VO.
pub(super) fn french<'a>(en: &str, fr: &'a str) -> Cow<'a, str> {
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(il est\s+)?(1[0-2]|0?[0-9])\s*(?::|h(?:eures?)?|min(?:utes?)?)\s*([0-5]?[0-9])(?:\s*(?:min(?:utes?)?|s(?:econdes?)?))?\b").unwrap()
    });
    if !TIME.is_match(fr) {
        return Cow::Borrowed(fr);
    }
    let times: Vec<_> = CLOCK
        .captures_iter(en)
        .filter_map(|c| clock(en, &c))
        .collect();
    TIME.replace_all(fr, |c: &Captures| {
        let m = c[2].parse::<u8>().unwrap();
        let s = c[3].parse::<u8>().unwrap();
        if !times.iter().any(|&(a, b, _)| (a, b) == (m, s)) {
            return c[0].to_owned();
        }
        let time = c.get(0).unwrap();
        let prefix = match c.get(1) {
            Some(p) if p.as_str().starts_with('I') => "Il reste ",
            Some(_) => "il reste ",
            None if time.start() == 0 && fr[time.end()..].starts_with(" dans ") => "Il reste ",
            None => "",
        };
        format!("{prefix}{}", duration(m, s, true))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temps_de_jeu_et_non_heure_locale() {
        assert_eq!(
            source("8:20 in the first quarter."),
            "8 minutes and 20 seconds left in the first quarter."
        );
        assert_eq!(
            source("Eight twenty to play."),
            "8 minutes and 20 seconds to play."
        );
        assert_eq!(
            source("Eight oh five to go."),
            "8 minutes and 5 seconds to go."
        );
        assert_eq!(
            source("Two fifty-one remaining."),
            "2 minutes and 51 seconds remaining."
        );
        assert_eq!(
            source("With 1: 01 left."),
            "With 1 minute and 1 second left."
        );
        assert_eq!(source("0:08 remaining."), "8 seconds remaining.");
        assert_eq!(source("12:00 on the clock."), "12 minutes on the clock.");
        let en = "With 8:20 left in the first quarter.";
        for fr in [
            "Il est 8h20",
            "Il reste 8 h 20",
            "Il reste 8:20",
            "Il reste 8 heures 20 minutes",
        ] {
            assert_eq!(french(en, fr), "Il reste 8 minutes et 20 secondes");
        }
        assert_eq!(
            french(en, "À 9h30, il reste 8 min 20 s."),
            "À 9h30, il reste 8 minutes et 20 secondes."
        );
        assert_eq!(
            french(en, "8h20 dans le premier quart-temps."),
            "Il reste 8 minutes et 20 secondes dans le premier quart-temps."
        );
    }

    #[test]
    fn garde_les_horaires_les_scores_et_les_statistiques() {
        for s in [
            "Tip-off at 8:20 Eastern.",
            "8:20 p.m. in the first round.",
            "8-20 in the first.",
            "8 of 20 in the first.",
            "12:45 left",
            "28:20 remaining",
            "8.2 seconds to go",
            "8.20 remaining",
            "0:08.20 remaining",
            "8:20 in the first round.",
        ] {
            assert_eq!(source(s), s);
        }
        assert_eq!(
            french("Tonight at 8:20", "Ce soir à 8h20"),
            "Ce soir à 8h20"
        );
    }
}
