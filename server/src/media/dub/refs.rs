//! Références de clonage : pour chaque commentateur d'un match, 3 à 12 s
//! (idéal 5 à 9 s) de parole continue d'UNE seule voix, avec la transcription
//! anglaise exacte de l'extrait. Les bornes sont celles du premier et du
//! dernier mot (jamais un bout de mot voisin : une référence qui déborde fait
//! prononcer un mot parasite, « Et » ou « Oui », en tête de chaque réplique).
//! Sans extrait propre, le moteur prend une voix de sa bibliothèque, dont le
//! genre est estimé d'après la hauteur de la voix (f0 médiane).

use crate::media::commentary_ai::sentence_end;

/// Durée minimale / maximale / idéale d'une référence (s).
pub const REF_MIN_SEC: f64 = 3.0;
pub const REF_MAX_SEC: f64 = 12.0;
pub const REF_IDEAL_SEC: f64 = 7.0;
/// Silence maximal (s) entre deux mots d'une même parole continue.
const MAX_GAP: f64 = 0.5;
/// Aucun autre locuteur (mot ou prise de parole) à moins de 0,3 s de l'extrait.
const MARGIN: f64 = 0.3;
/// Nombre minimal de mots d'une référence.
const MIN_WORDS: usize = 5;
/// f0 médiane (Hz) au-dessus de laquelle la voix est celle d'une femme.
pub const FEMALE_F0_HZ: f64 = 165.0;

/// Mot horodaté (temps absolus de la vidéo) et commentateur du doublage qui le dit.
#[derive(Debug, Clone, PartialEq)]
pub struct RefWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Commentateur du doublage ; `None` : voix non reconnue.
    pub speaker: Option<u32>,
}

/// Extrait choisi (temps absolus de la vidéo).
#[derive(Debug, Clone, PartialEq)]
pub struct RefClip {
    pub start: f64,
    pub end: f64,
    /// Transcription exacte de l'extrait.
    pub text: String,
    pub words: usize,
}

fn clean(words: &[RefWord]) -> String {
    words
        .iter()
        .map(|w| w.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// Une référence qui se termine sur « in the … » ou « the … » peut
// faire réapparaître ce mot anglais avant chaque réplique française.
// « Puts it in » reste possible en fin d'action.
fn unfinished(words: &[RefWord], j: usize) -> bool {
    let word = &words[j];
    let Some(next) = words.get(j + 1).filter(|n| n.start - word.end < MARGIN) else {
        return false;
    };
    let last = word.text.trim().to_ascii_lowercase();
    matches!(last.as_str(), "the" | "a" | "an" | "his" | "her" | "their")
        || (matches!(
            last.as_str(),
            "in" | "at" | "on" | "of" | "for" | "to" | "with" | "from"
        ) && matches!(
            next.text.trim().to_ascii_lowercase().as_str(),
            "the" | "a" | "an" | "his" | "her" | "their" | "this" | "that"
        ))
}

/// L'horodatage d'un mot peut précéder le son de plusieurs dixièmes.
/// Finir sur « up the » a fait répéter « the » en tête des répliques
/// françaises. Préférer une phrase complète de 4 s à 7 s coupées au milieu.
/// Le modèle reste utilisable quand la ponctuation manque entièrement.
fn reference_score(words: &[RefWord], i: usize, j: usize, duration: f64) -> f64 {
    let start =
        i == 0 || words[i].start - words[i - 1].end >= MARGIN || sentence_end(&words[i - 1].text);
    let last = words[j].text.trim();
    let boundary = if sentence_end(last) {
        3.5
    } else if matches!(
        last.to_ascii_lowercase().as_str(),
        "the" | "a" | "an" | "and" | "his" | "her" | "their" | "to" | "of" | "with" | "from"
    ) {
        -1.5
    } else {
        0.0
    };
    -(duration - REF_IDEAL_SEC).abs() + boundary + if start { 1.0 } else { 0.0 }
}

/// Meilleure référence du commentateur `target` dans `words` (triés par
/// début). `turns` : prises de parole (début, fin, commentateur) de tous les
/// locuteurs, pour écarter les extraits où quelqu'un d'autre parle autour.
pub fn pick_reference(
    words: &[RefWord],
    target: u32,
    turns: &[(f64, f64, Option<u32>)],
) -> Option<RefClip> {
    let mine = |w: &RefWord| w.speaker == Some(target);
    let mut best: Option<(f64, RefClip)> = None;
    for i in 0..words.len() {
        if !mine(&words[i]) {
            continue;
        }
        let mut j = i;
        loop {
            let (a, b) = (words[i].start, words[j].end);
            let dur = b - a;
            if dur > REF_MAX_SEC {
                break;
            }
            if dur >= REF_MIN_SEC && j + 1 - i >= MIN_WORDS && !unfinished(words, j) {
                let score = reference_score(words, i, j, dur);
                // Ne parcourir les tours du match et recopier la transcription
                // que si cette fenêtre peut améliorer la référence courante.
                if best.as_ref().is_none_or(|(s, _)| score > *s + 1e-9)
                    && clean_around(words, turns, target, i, j)
                {
                    best = Some((
                        score,
                        RefClip {
                            start: a,
                            end: b,
                            text: clean(&words[i..=j]),
                            words: j + 1 - i,
                        },
                    ));
                }
            }
            // Parole continue du même commentateur seulement.
            match words.get(j + 1) {
                Some(n) if mine(n) && n.start - words[j].end <= MAX_GAP => j += 1,
                _ => break,
            }
        }
    }
    best.map(|(_, c)| c)
}

/// Conserver le relâchement du dernier mot dans l'audio réel. Ne pas
/// inclure le mot suivant ni entamer la marge d'un autre commentateur.
pub(super) fn reference_end(
    clip: &RefClip,
    words: &[RefWord],
    target: u32,
    turns: &[(f64, f64, Option<u32>)],
) -> f64 {
    let mut end = (clip.end + 0.56).min(clip.start + REF_MAX_SEC);
    for w in words.iter().filter(|w| w.end > clip.end) {
        let margin = if w.speaker == Some(target) {
            0.08
        } else {
            MARGIN
        };
        end = end.min(w.start - margin);
    }
    for &(start, stop, who) in turns {
        if who != Some(target) && stop > clip.end {
            end = end.min(start - MARGIN);
        }
    }
    end.max(clip.end)
}

/// Personne d'autre ne parle à moins de [`MARGIN`] de l'extrait `[i, j]`.
fn clean_around(
    words: &[RefWord],
    turns: &[(f64, f64, Option<u32>)],
    target: u32,
    i: usize,
    j: usize,
) -> bool {
    let (a, b) = (words[i].start - MARGIN, words[j].end + MARGIN);
    // Mots proches (triés par début : on regarde un peu avant et après).
    let lo = words.partition_point(|w| w.start < a - 15.0);
    for (k, w) in words.iter().enumerate().skip(lo) {
        if w.start > b {
            break;
        }
        if (i..=j).contains(&k) || w.speaker == Some(target) {
            continue;
        }
        if w.end > a && w.start < b {
            return false;
        }
    }
    turns
        .iter()
        .all(|(s, e, who)| *who == Some(target) || *e <= a || *s >= b)
}

/// f0 médiane (Hz) d'un signal mono ; `None` si trop peu de parole voisée.
/// Autocorrélation sur des fenêtres de 40 ms (pas de 20 ms), 70 à 400 Hz.
pub fn estimate_f0(samples: &[f32], sample_rate: u32) -> Option<f64> {
    let sr = f64::from(sample_rate);
    let win = (0.04 * sr) as usize;
    let hop = (0.02 * sr) as usize;
    let (lag_min, lag_max) = ((sr / 400.0) as usize, (sr / 70.0) as usize);
    if samples.len() < win + lag_max || hop == 0 {
        return None;
    }
    let energy = |f: &[f32]| f.iter().map(|x| f64::from(*x) * f64::from(*x)).sum::<f64>();
    let frames: Vec<&[f32]> = (0..)
        .map(|k| k * hop)
        .take_while(|s| s + win + lag_max <= samples.len())
        .map(|s| &samples[s..s + win + lag_max])
        .collect();
    let loudest = frames
        .iter()
        .map(|f| energy(&f[..win]))
        .fold(0.0_f64, f64::max);
    if loudest <= 0.0 {
        return None;
    }
    let mut f0s: Vec<f64> = Vec::new();
    for f in frames {
        let r0 = energy(&f[..win]);
        if r0 < 0.05 * loudest {
            continue;
        }
        let rs: Vec<f64> = (lag_min..=lag_max)
            .map(|lag| {
                (0..win)
                    .map(|n| f64::from(f[n]) * f64::from(f[n + lag]))
                    .sum()
            })
            .collect();
        let top = rs.iter().copied().fold(0.0_f64, f64::max);
        // Le plus petit décalage presque aussi bon que le meilleur : évite l'octave en dessous.
        let best = rs
            .iter()
            .position(|r| *r >= 0.98 * top && top > 0.0)
            .map_or((0.0, 0), |i| (rs[i], lag_min + i));
        if best.1 > 0 && best.0 / r0 > 0.5 {
            f0s.push(sr / best.1 as f64);
        }
    }
    if f0s.len() < 10 {
        return None;
    }
    f0s.sort_by(f64::total_cmp);
    Some(f0s[f0s.len() / 2])
}

/// `female` si la hauteur médiane dépasse [`FEMALE_F0_HZ`], sinon `male`.
pub fn gender_from_f0(f0: Option<f64>) -> &'static str {
    if f0.is_some_and(|f| f > FEMALE_F0_HZ) {
        "female"
    } else {
        "male"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(t: &str, a: f64, b: f64, s: Option<u32>) -> RefWord {
        RefWord {
            text: format!(" {t}"),
            start: a,
            end: b,
            speaker: s,
        }
    }

    /// Une phrase de `n` mots de 0,5 s (0,1 s d'écart) à partir de `t0`.
    fn phrase(t0: f64, n: usize, s: u32) -> Vec<RefWord> {
        (0..n)
            .map(|k| {
                let a = t0 + k as f64 * 0.6;
                w(if k == 0 { "Curry" } else { "drives" }, a, a + 0.5, Some(s))
            })
            .collect()
    }

    #[test]
    fn prefere_une_phrase_complete_a_une_reference_finissant_sur_un_article() {
        let mut words = phrase(0.0, 13, 0);
        words[6].text = " quarter.".into(); // 4,1 s
        words[7].text = " Tatum".into();
        words[11].text = " the".into(); // 7,1 s
        words[12].text = " floor.".into();
        words.push(w("Boston", 7.8, 8.3, Some(1)));
        let reference = pick_reference(&words, 0, &[]).unwrap();
        assert_eq!(reference.end, words[6].end);
        assert!(reference.text.ends_with("quarter."));
        // Pas de ponctuation exploitable. Éviter au moins l'article final.
        words[6].text = " quarter".into();
        let other = pick_reference(&words, 0, &[]).unwrap();
        assert_eq!(other.end, words[10].end);
    }

    #[test]
    fn ne_pas_cloner_la_moitie_d_un_groupe_de_mots() {
        // Il n'y a pas de fenêtre complète de trois secondes pour la
        // première voix. Ne pas garder « in » faute de mieux.
        let mut words = phrase(0.0, 6, 0);
        words[5].text = " in".into();
        words.push(w("the", 3.6, 3.8, Some(0)));
        words.push(w("last", 3.9, 4.2, None));
        assert!(pick_reference(&words, 0, &[]).is_none());
        words[5].text = " in!".into();
        assert!(pick_reference(&words, 0, &[])
            .unwrap()
            .text
            .ends_with("in!"));
    }

    #[test]
    fn fin_de_reference_sans_mot_ni_voix_en_plus() {
        let mut words = phrase(0.0, 10, 0);
        let c = pick_reference(&words, 0, &[]).unwrap();
        let end = |words: &[RefWord], turns: &[_]| reference_end(&c, words, 0, turns);
        assert_eq!(end(&words, &[]), c.end + 0.56);
        assert!(end(&words, &[(c.end + 0.45, 9.0, None)]) <= c.end + 0.151);
        words.push(w("ball", c.end + 0.20, c.end + 0.7, Some(0)));
        assert!(end(&words, &[]) <= c.end + 0.121);
    }

    #[test]
    fn bornes_sur_les_mots_et_duree_voisine_de_7_secondes() {
        let words = phrase(10.0, 20, 0); // 12 s de parole continue
        let r = pick_reference(&words, 0, &[]).unwrap();
        let dur = r.end - r.start;
        assert!((3.0..=12.0).contains(&dur), "{dur}");
        assert!((dur - 7.0).abs() < 1.0, "{dur}");
        // Bornes = début d'un mot et fin d'un mot, jamais entre deux.
        assert!(words.iter().any(|x| x.start == r.start));
        assert!(words.iter().any(|x| x.end == r.end));
        assert!(r.text.starts_with("Curry") || r.text.starts_with("drives"));
    }

    #[test]
    fn evite_les_extraits_ou_un_autre_parle_dans_les_trois_dixiemes() {
        // Voix 0 : deux phrases ; la première est collée (0,1 s) à la voix 1.
        let mut words = phrase(0.0, 11, 0); // 0 – 6,5
        words.push(w("What", 6.6, 7.0, Some(1))); // voix 1 juste après
        words.extend(phrase(30.0, 11, 0)); // 30 – 36,5, propre
        words.sort_by(|a, b| a.start.total_cmp(&b.start));
        let r = pick_reference(&words, 0, &[]).unwrap();
        assert!(r.start >= 30.0 - 1e-9, "{r:?}");
        // Mot de voix inconnue (None) : même règle.
        let mut words = phrase(0.0, 6, 0); // 3,5 s, assez juste
        assert!(pick_reference(&words, 0, &[]).is_some());
        words.push(w("Hm", 3.6, 3.9, None));
        assert!(pick_reference(&words, 0, &[]).is_none());
    }

    #[test]
    fn prises_de_parole_des_autres_ecartent_aussi() {
        let words = phrase(0.0, 11, 0);
        let turns = [(6.6, 8.0, Some(1))];
        // L'extrait choisi s'arrête au moins 0,3 s avant l'autre voix.
        let r = pick_reference(&words, 0, &turns);
        assert!(
            r.as_ref().is_none_or(|c| c.end <= 6.6 - 0.3 + 1e-9),
            "{r:?}"
        );
        // Un extrait plus court qui s'arrête assez tôt reste possible.
        let turns = [(9.0, 12.0, Some(1))];
        assert!(pick_reference(&words, 0, &turns).is_some());
    }

    #[test]
    fn trop_court_ou_pas_continu_donne_rien() {
        assert!(pick_reference(&phrase(0.0, 4, 0), 0, &[]).is_none()); // 2,3 s
                                                                       // Deux bouts séparés par un silence de 2 s : jamais un seul extrait.
        let mut words = phrase(0.0, 4, 0);
        words.extend(phrase(6.0, 4, 0));
        assert!(pick_reference(&words, 0, &[]).is_none());
        assert!(pick_reference(&phrase(0.0, 20, 0), 3, &[]).is_none());
    }

    #[test]
    fn f0_d_un_sinus_et_genre() {
        let sr = 16_000;
        let tone = |hz: f64| -> Vec<f32> {
            (0..sr)
                .map(|n| {
                    (2.0 * std::f64::consts::PI * hz * n as f64 / f64::from(sr)).sin() as f32 * 0.5
                })
                .collect()
        };
        let low = estimate_f0(&tone(110.0), sr).unwrap();
        assert!((low - 110.0).abs() < 4.0, "{low}");
        let high = estimate_f0(&tone(220.0), sr).unwrap();
        assert!((high - 220.0).abs() < 6.0, "{high}");
        assert_eq!(gender_from_f0(Some(low)), "male");
        assert_eq!(gender_from_f0(Some(high)), "female");
        assert_eq!(gender_from_f0(None), "male");
        assert!(estimate_f0(&vec![0.0; 16_000], sr).is_none());
    }
}
