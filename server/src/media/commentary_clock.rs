//! Le chrono NBA donne une durée. Une heure de diffusion, un score ou un
//! pourcentage de réussite peuvent figurer dans la même intervention.

use regex::{Captures, Regex};
use std::borrow::Cow;
use std::sync::LazyLock;

// Parakeet et Whisper peuvent écrire « 8:20 », « 8: 20 » ou « eight twenty ».
// Exiger un indice de jeu juste après le nombre, jamais le seul « 8:20 ».
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ix)\b
        (?:(1[0-2]|0?[0-9])(?:\s*:\s*|[-–.]|\s+)?([0-5][0-9])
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

pub(super) fn number(s: &str) -> Option<u8> {
    const WORDS: &str = "oh one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen";
    let mut total = 0;
    for word in s
        .to_ascii_lowercase()
        .split_whitespace()
        .flat_map(|w| w.split('-'))
    {
        total += match word {
            "zero" => 0,
            "twenty" => 20,
            "thirty" => 30,
            "forty" => 40,
            "fifty" => 50,
            "sixty" => 60,
            "seventy" => 70,
            "eighty" => 80,
            "ninety" => 90,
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
    // Sans séparateur, « 752 to go » peut être le chrono 7:52. L'exiger
    // en annonce autonome ou juste après un score, avec un décompte
    // explicite. « 105 in the first half » et « 100 to go with 12 rebounds »
    // peuvent être des statistiques.
    if time.as_str().bytes().all(|b| b.is_ascii_digit()) {
        static COUNTDOWN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?ix)^\s+(?:(to\s+(?:go|play)|on\s+the\s+(?:game\s+)?clock)|left|remaining)\b",
            )
            .unwrap()
        });
        let countdown = COUNTDOWN.captures(after)?;
        let rest = &after[countdown.get(0)?.end()..];
        // « left/remaining » seuls sont insuffisants. Exiger une vraie
        // période, pour distinguer « in the first half » de « in the first row ».
        let standalone =
            countdown.get(1).is_some() && rest.trim_matches([' ', '.', '!', '?']).is_empty();
        let before = &en[..time.start()];
        let lead = before.trim_end();
        // « Denver leads 98 to 95 with 307 to go » : ne pas toucher au
        // score ni à « 307 » si la suite annonce un total statistique.
        static AFTER_SCORE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\b[0-9]{1,3}(?:\s*[-–]\s*|\s+to\s+)[0-9]{1,3},?\s+with$").unwrap()
        });
        if !(lead.is_empty()
            || lead.eq_ignore_ascii_case("with")
            || AFTER_SCORE.is_match(lead)
            || (before.ends_with(char::is_whitespace) && lead.ends_with(['.', '!', '?'])))
            || !(standalone || PERIOD.is_match(rest))
            || c[1].starts_with('0')
        {
            return None;
        }
    }
    // Dans le même extrait, Parakeet écrit « 2-0, 3-20 to go » et Whisper
    // « 2-0, 3.20 to go ». Le tiret peut annoncer un score et le point des
    // dixièmes. Exiger une durée de jeu explicite et écarter un bilan.
    if c.get(1).is_some() && time.as_str().contains(['-', '–', '.']) {
        static DURATION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)^\s+(?:left|remaining|to (?:go|play))\s+(?:here )?in (?:the |this )?(?:first|second|third|fourth|[1-4](?:st|nd|rd|th)|quarter|half|game|overtime)\b").unwrap()
        });
        static SCORE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\b(?:leads?|trails?|up|down|score|record|shooting|went|are|is)\s+$")
                .unwrap()
        });
        if !DURATION.is_match(after)
            || SCORE_PREFIX.is_match(&en[..time.start()])
            || c[1].starts_with('0')
        {
            return None;
        }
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
    let timed = CLOCK.replace_all(en, |c: &Captures| match clock(en, c) {
        Some((m, s, period)) => {
            let left = if period { " left" } else { "" };
            format!("{}{left}", duration(m, s, false))
        }
        None => c[0].to_owned(),
    });
    if !timed.contains("100 ") {
        return timed;
    }
    // Avec le bruit de salle, Parakeet peut couper « one hundred and
    // four » en « 100 and 4 ». Exiger à la fois un verbe de score et
    // l'autre total. « 100 and 4 assists » reste donc inchangé.
    static SCORE: LazyLock<Regex> = LazyLock::new(|| {
        let points = r"(?:100 and [1-9][0-9]?|[5-9][0-9]|1[0-9]{2})";
        Regex::new(&format!(
            r"(?i)\b((?:leads?|leading|trails?|trailing|wins?|won|up|down|ahead|score is)(?: it)? )({points})(\s*[-–]\s*| to )({points})\b"
        )).unwrap()
    });
    let total = |n: &str| match n
        .split_whitespace()
        .nth(2)
        .and_then(|v| v.parse::<u16>().ok())
    {
        Some(rest) => (100 + rest).to_string(),
        None => n.to_string(),
    };
    match SCORE.replace_all(&timed, |c: &Captures| {
        format!("{}{}{}{}", &c[1], total(&c[2]), &c[3], total(&c[4]))
    }) {
        Cow::Owned(s) => Cow::Owned(s),
        Cow::Borrowed(_) => timed,
    }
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
    fn duree_apres_un_score_et_non_apres_un_total_individuel() {
        for (en, expected) in [
            (
                "Denver leads 98 to 95 with 307 to go.",
                "Denver leads 98 to 95 with 3 minutes and 7 seconds to go.",
            ),
            (
                "They trail 54–62, with 1130 left in the third.",
                "They trail 54–62, with 11 minutes and 30 seconds left in the third.",
            ),
            (
                "Still 7-5 with 428 to play here in the first quarter.",
                "Still 7-5 with 4 minutes and 28 seconds to play here in the first quarter.",
            ),
            (
                "Boston 115-112 with 100 on the clock.",
                "Boston 115-112 with 1 minute on the clock.",
            ),
        ] {
            assert_eq!(source(en), expected);
        }
        for en in [
            "Denver won 98-95 with 105 to go with 14 assists.",
            "They lead 10-6 with 563 to go.",
            "They lead 10-6 with 1301 to go.",
            "They shot 11-27 with 127 left on the bench.",
            "He is close to the record with 100 to go.",
            "He was plus-10 with 118 to go.",
            "An 11-0 run with 300 left.",
        ] {
            assert_eq!(source(en), en);
        }
    }

    #[test]
    fn chronos_sans_separateur_seulement_sur_une_annonce_de_temps() {
        for (en, expected) in [
            (
                "Ball to Denver. 752 to go.",
                "Ball to Denver. 7 minutes and 52 seconds to go.",
            ),
            (
                "With 101 to play in the first.",
                "With 1 minute and 1 second to play in the first.",
            ),
            (
                "1143 on the game clock.",
                "11 minutes and 43 seconds on the game clock.",
            ),
            ("1200 to go!", "12 minutes to go!"),
            (
                "With 528 remaining in the fourth quarter.",
                "With 5 minutes and 28 seconds remaining in the fourth quarter.",
            ),
            (
                "420 left here in the first half.",
                "4 minutes and 20 seconds left here in the first half.",
            ),
        ] {
            assert_eq!(source(en), expected);
        }
        assert_eq!(
            french("752 to go.", "Il reste 7:52."),
            "Il reste 7 minutes et 52 secondes."
        );
        for en in [
            "The Nuggets have 105 to go with 12 steals.",
            "752 points this year.",
            "Denver leads 105-101.",
            "105 in the first half.",
            "101 to go with 12 assists.",
            "He needs 100 to go past Jordan.",
            "With 100 remaining tickets.",
            "1,105 to go.",
            "5.101 to go.",
            "He has 101 left.",
            "752 remaining.",
            "524 left.",
            "With 302 left in the stands.",
            "100 left in the first row.",
            "They have 200 left in the second quarter.",
            "1300 to go.",
            "1260 to go.",
            "1201 to go.",
            "459 seats left.",
        ] {
            assert_eq!(source(en), en);
        }
    }

    #[test]
    fn chronometre_et_score_dans_la_meme_annonce() {
        for duration in ["3-20", "3.20", "3:20", "three twenty"] {
            assert_eq!(
                source(&format!("Still 2-0, {duration} to go here in the first.")),
                "Still 2-0, 3 minutes and 20 seconds to go here in the first."
            );
        }
        for s in [
            "They trail 3-20 in the first.",
            "He was 3-20 to go with 12 rebounds.",
            "They are 3-20 to go into the break.",
            "They are down 3-20 here in the first.",
            "He has 3.20 seconds left in the quarter.",
            "With 0.25 left in the fourth.",
            "They go on a 12-10 run.",
        ] {
            assert_eq!(source(s), s);
        }
    }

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
    fn score_dicte_en_deux_parties() {
        assert_eq!(
            source("The Nuggets lead 100 and 4-99."),
            "The Nuggets lead 104-99."
        );
        assert_eq!(
            source("They won it 100 and 14 to 100 and 8."),
            "They won it 114 to 108."
        );
        assert_eq!(source("They trail 98–100 and 1."), "They trail 98–101.");
        for line in [
            "They have 100 and 4 assists.",
            "Up 100 and 4-5 from deep.",
            "A 100 and 4-99 typo.",
        ] {
            assert_eq!(source(line), line);
        }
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
