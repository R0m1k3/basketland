//! Jargon du basket que les commentateurs français gardent en anglais
//! (« close-out », « pick-and-roll », « step-back »…).
//!
//! Deux usages :
//! - [`jargon_in`] repère ces termes dans une ligne anglaise : ils sont
//!   rappelés au traducteur avec la ligne (`"jargon"` dans la requête), pour
//!   qu'il les recopie au lieu de les traduire mot à mot (« écran et
//!   roulement », « fermeture »…) ;
//! - [`strip_jargon`] les retire d'une traduction avant de chercher l'anglais
//!   resté : « pick and roll » n'est pas une phrase restée en anglais, même
//!   avec son « and ».

use crate::js::jsre;
use regex::Regex;
use std::sync::OnceLock;

/// Un terme : sa forme d'usage en français, et les formes anglaises qui le
/// désignent (expressions régulières, insensibles à la casse ; `SEP` entre
/// les mots : espace, tiret ou rien).
struct Term {
    fr: &'static str,
    en: &'static [&'static str],
}

/// Séparateur entre les mots d'un terme : « pick and roll », « pick-and-roll »,
/// « pick n roll », « closeout ».
const SEP: &str = r"[\s\-‐]*";

/// Termes gardés en anglais par les commentateurs français. Le sens ne
/// change jamais : un terme n'est rappelé que pour une forme sans ambiguïté
/// (« close out the game » = plier le match, pas un close-out).
const TERMS: &[Term] = &[
    Term {
        fr: "pick-and-roll",
        en: &[r"pick_(?:and|n|&)_rolls?", r"p_&_r"],
    },
    Term {
        fr: "pick-and-pop",
        en: &[r"pick_(?:and|n|&)_pops?"],
    },
    Term {
        fr: "close-out",
        en: &[
            r"closeouts?",
            r"close-outs?",
            r"(?:the|a|hard|bad|late|long|great|good|short) close_outs?",
        ],
    },
    Term {
        fr: "step-back",
        en: &[r"step_backs?", r"stepped_back three", r"steps_back"],
    },
    Term {
        fr: "crossover",
        en: &[r"cross_overs?", r"crossed (?:him|her) over"],
    },
    Term {
        fr: "alley-oop",
        en: &[r"alley_oops?"],
    },
    Term {
        fr: "catch-and-shoot",
        en: &[r"catch_(?:and|n)_shoot"],
    },
    Term {
        fr: "give-and-go",
        en: &[r"give_(?:and|n)_go"],
    },
    Term {
        fr: "pull-up",
        en: &[r"pull_ups?", r"pulls_up", r"pulled_up", r"pulling_up"],
    },
    Term {
        fr: "fadeaway",
        en: &[r"fade_aways?", r"fades away"],
    },
    Term {
        fr: "floater",
        en: &[r"floaters?", r"floats? (?:it|one) up"],
    },
    Term {
        fr: "euro step",
        en: &[r"euro_steps?"],
    },
    Term {
        fr: "spin move",
        en: &[r"spin_moves?"],
    },
    Term {
        fr: "hesitation",
        en: &[r"hesitation dribble", r"hesi"],
    },
    Term {
        fr: "no-look",
        en: &[r"no_look"],
    },
    Term {
        fr: "backdoor",
        en: &[r"back_door"],
    },
    Term {
        fr: "and-one",
        en: &[r"and_one", r"and_1"],
    },
    Term {
        fr: "buzzer-beater",
        en: &[r"buzzer_beaters?"],
    },
    Term {
        fr: "game-winner",
        en: &[r"game_winners?", r"game_winning shot"],
    },
    Term {
        fr: "clutch",
        en: &[r"clutch"],
    },
    Term {
        fr: "box-out",
        en: &[r"box_outs?", r"boxe[ds]_out", r"boxing_out"],
    },
    Term {
        fr: "hand-off",
        en: &[r"hand_offs?", r"dribble hand_offs?"],
    },
    Term {
        fr: "switch",
        en: &[r"switch(?:es|ed|ing)?"],
    },
    Term {
        fr: "drop",
        en: &[r"drop coverage"],
    },
    Term {
        fr: "hedge",
        en: &[r"hedge[ds]?", r"hedging"],
    },
    Term {
        fr: "blitz",
        en: &[r"blitz(?:es|ed|ing)?"],
    },
    Term {
        fr: "spacing",
        en: &[r"spacing"],
    },
    Term {
        fr: "iso",
        en: &[r"iso", r"isos"],
    },
    Term {
        fr: "post-up",
        en: &[r"post_ups?", r"posts_up", r"posting_up", r"posted_up"],
    },
    Term {
        fr: "small ball",
        en: &[r"small_ball"],
    },
    Term {
        fr: "stretch four",
        en: &[r"stretch_(?:four|4)s?"],
    },
    Term {
        fr: "playmaker",
        en: &[r"playmakers?", r"playmaking"],
    },
    Term {
        fr: "mismatch",
        en: &[r"mismatch(?:es)?"],
    },
    Term {
        fr: "lob",
        en: &[r"lobs?"],
    },
    Term {
        fr: "poster",
        en: &[r"posterize[ds]?", r"posterizing", r"poster dunk"],
    },
    Term {
        fr: "trash-talk",
        en: &[r"trash_talk(?:ing)?"],
    },
    Term {
        fr: "flop",
        en: &[r"flops?", r"flopp(?:ed|ing)"],
    },
    Term {
        fr: "heat check",
        en: &[r"heat_checks?"],
    },
    Term {
        fr: "back-to-back",
        en: &[r"back_to_backs?"],
    },
    Term {
        fr: "box-and-one",
        en: &[r"box_(?:and|n)_one"],
    },
    Term {
        fr: "turnaround",
        en: &[r"turn_arounds?"],
    },
    Term {
        fr: "3-and-D",
        en: &[r"(?:3|three)_(?:and|n)_d"],
    },
    Term {
        fr: "airball",
        en: &[r"air_balls?", r"air_balled"],
    },
    Term {
        fr: "goaltending",
        en: &[r"goaltending", r"goal_tending"],
    },
    Term {
        fr: "rookie",
        en: &[r"rookies?"],
    },
    Term {
        fr: "mid-range",
        en: &[r"mid_range", r"midrange"],
    },
];

/// Formes françaises tolérées en plus des termes (anglicismes d'usage, déjà
/// connus de la consigne) : ne comptent pas comme de l'anglais resté.
const EXTRA_FR: &[&str] = &[
    "lay-up",
    "layup",
    "dunk",
    "money time",
    "triple-double",
    "double-double",
    "corner",
    "all-star",
    "putback",
    "tip-in",
    "shooteur",
    "shoot",
    "timing",
];

/// `motif` du terme : `_` devient le séparateur souple, bornes de mot autour.
fn compile(pattern: &str) -> String {
    format!(r"\b(?:{})\b", pattern.replace('_', SEP))
}

struct Compiled {
    /// (forme française, motif des formes anglaises).
    terms: Vec<(&'static str, Regex)>,
    /// Toutes les formes françaises et anglaises, pour [`strip_jargon`].
    any: Regex,
}

fn compiled() -> &'static Compiled {
    static C: OnceLock<Compiled> = OnceLock::new();
    C.get_or_init(|| {
        let terms = TERMS
            .iter()
            .map(|t| {
                let alt =
                    t.en.iter()
                        .map(|p| compile(p))
                        .collect::<Vec<_>>()
                        .join("|");
                let re = Regex::new(&format!("(?i){alt}")).expect("motif du jargon");
                (t.fr, re)
            })
            .collect();
        let mut all: Vec<String> = TERMS
            .iter()
            .flat_map(|t| t.en.iter().map(|p| compile(p)))
            .collect();
        for fr in TERMS.iter().map(|t| t.fr).chain(EXTRA_FR.iter().copied()) {
            let words: Vec<String> = jsre!(r"[\s\-]+").split(fr).map(regex::escape).collect();
            all.push(format!(r"\b{}\b", words.join(SEP)));
        }
        let any = Regex::new(&format!("(?i){}", all.join("|"))).expect("motif du jargon");
        Compiled { terms, any }
    })
}

/// Termes du jargon présents dans ces lignes anglaises (forme française
/// d'usage, sans doublon, dans l'ordre de la liste).
pub fn jargon_in<S: AsRef<str>>(lines: &[S]) -> Vec<&'static str> {
    let c = compiled();
    c.terms
        .iter()
        .filter(|(_, re)| lines.iter().any(|l| re.is_match(l.as_ref())))
        .map(|(fr, _)| *fr)
        .collect()
}

/// Texte sans ses termes de jargon (remplacés par un blanc).
pub fn strip_jargon(s: &str) -> String {
    compiled().any.replace_all(s, " ").into_owned()
}

/// « Got it! » isolé peut aussi vouloir dire « compris ». On ne tranche
/// que lorsque la dernière action annoncée est sans ambiguïté un tir.
pub(crate) fn shot_reaction(en: &str, previous: &str) -> Option<&'static str> {
    let fr = match en
        .trim()
        .trim_end_matches(['!', '.'])
        .to_ascii_lowercase()
        .as_str()
    {
        "got it" | "it's good" | "it’s good" => "Et ça rentre !",
        "no good" => "C'est raté !",
        _ => return None,
    };
    if jsre!(
        r"\b(?:[0-9]+|oh|zero|one|two|three)\s+for three[.!,…\s]*$",
        "i"
    )
    .is_match(previous)
    {
        return None;
    }
    jsre!(r"\b(?:shoots|pulls up|for three|from (?:way )?(?:downtown|deep)|(?:a|the) (?:jumper|three-pointer))[.!,…\s]*$", "i")
        .is_match(previous)
        .then_some(fr)
}

/// Traductions propres au commentaire sportif, seulement quand la forme
/// anglaise est présente. Les expressions composées passent avant les mots.
pub(crate) fn basketball_terms(en: &str) -> Vec<(&str, &'static str)> {
    static TABLE: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        [
            // Une pénétration, une ouverture et une ligne de passe sont
            // trois emplois différents de « lane ».
            (r"(?:looks|is looking|searches) for (?:a|his) (?:way|path) (?:down|into|through) the lane", "cherche une ouverture pour pénétrer dans la raquette"),
            ("(?:drives|cuts|goes|gets|penetrates) (?:down|into|through) the lane", "pénètre dans la raquette"),
            ("(?:down|into|through|in) the lane", "dans la raquette"),
            ("(?:has|finds) (?:an open|a) lane to the (?:basket|rim)", "a le champ libre pour attaquer le cercle"),
            ("passing lane", "ligne de passe"),
            ("passing lanes", "lignes de passe"),
            ("driving lane", "axe de pénétration"),
            ("drives baseline", "attaque par la ligne de fond"),
            ("(?:kicks|passes) it out to", "ressort le ballon pour"),
            ("kicks it out", "ressort le ballon"),
            ("brings it up the (?:floor|court)", "remonte le ballon"),
            ("high screen", "écran haut"),
            ("(?:from|at) the elbow", "à l’angle de la raquette"),
            ("(?:finishes|scores) off the glass", "marque avec la planche"),
            ("banks it in", "marque avec la planche"),
            ("(?:throws|slams) it down", "dunke"),
            ("(?:hits|drains|buries|knocks down) (?:a|the) (?:three(?:_pointer)?|triple)", "marque à trois points"),
            ("(?:hits|drains|buries|knocks down) another (?:three(?:_pointer)?|triple)", "marque encore à trois points"),
            ("(?:knocks it down|buries it)", "marque"),
            ("pulls up (?:from downtown|for three)", "s’arrête et dégaine à trois points"),
            ("pulls up (?:from|at) the elbow", "s’arrête et tire à l’angle de la raquette"),
            ("from way downtown", "de très loin"),
            ("corner three", "tir à trois points dans le corner"),
            ("from the floor", "aux tirs"),
            ("(?:to the line|at the line) for two", "pour deux lancers francs"),
            ("in the bonus", "bénéficie du bonus"),
            ("nothing but net", "ficelle"),
            ("can['’]t buy a bucket", "n’arrive plus à mettre un panier"),
            ("picks his pocket", "lui chipe le ballon"),
            ("off to the races", "part en contre-attaque"),
            ("swats it away", "contre le tir"),
            ("turned it over", "perdu le ballon"),
            ("shot_clock winding down", "on arrive au bout des 24 secondes"),
            ("calls timeout", "demande un temps mort"),
            ("call timeout", "demander un temps mort"),
            ("at the buzzer", "au buzzer"),
            ("(?:is|['’]s) cooking right now", "est en feu"),
            ("first quarter", "premier quart-temps"),
            ("second quarter", "deuxième quart-temps"),
            ("third quarter", "troisième quart-temps"),
            ("fourth quarter", "quatrième quart-temps"),
            ("paint area", "raquette"),
            ("in the paint", "dans la raquette"),
            ("into the paint", "dans la raquette"),
            ("points in the paint", "points dans la raquette"),
            ("three_ball", "tir à trois points"),
            ("three_pointer", "tir à trois points"),
            ("from downtown", "à trois points"),
            ("from deep", "de loin"),
            ("beyond the arc", "derrière la ligne à trois points"),
            ("off the glass", "avec la planche"),
            ("finger_roll", "finger roll"),
            ("shot_clock", "chrono des 24 secondes"),
            ("free_throws", "lancers francs"),
            (
                "two for two on the free throws",
                "deux sur deux aux lancers francs",
            ),
            ("free_throw line", "ligne des lancers francs"),
            ("free_throw", "lancer franc"),
            ("loose ball", "ballon disputé"),
            ("offensive board", "rebond offensif"),
            ("defensive board", "rebond défensif"),
            ("offensive boards", "rebonds offensifs"),
            ("defensive boards", "rebonds défensifs"),
            ("boards", "rebonds"),
            ("blocks", "contres"),
            ("blocked shot", "tir contré"),
            ("turnovers", "pertes de balle"),
            ("turnover", "perte de balle"),
            ("assists", "passes décisives"),
            ("the assist", "la passe décisive"),
            ("an assist", "une passe décisive"),
            ("fouled out", "exclu pour fautes"),
            ("in foul trouble", "pénalisé par les fautes"),
            ("shooting foul", "faute sur un tir"),
            ("steals", "interceptions"),
            ("the steal", "l’interception"),
            ("gets the steal", "réussit l’interception"),
            ("a steal", "une interception"),
            ("bucket", "panier"),
            ("buckets", "paniers"),
            ("at the rim", "près du cercle"),
            ("to the rim", "vers le cercle"),
            ("fast break", "contre-attaque"),
            ("out of bounds", "en touche"),
            ("put_back", "claquette"),
            ("second_chance points", "points sur seconde chance"),
            ("double_team", "prise à deux"),
            ("shot clock violation", "violation des 24 secondes"),
            ("offensive foul", "faute offensive"),
            ("technical foul", "faute technique"),
            ("jump ball", "entre-deux"),
            ("shooting from the field", "réussite aux tirs"),
            ("three_point play", "action à trois points"),
            ("four_point play", "action à quatre points"),
            ("from three_point range", "à trois points"),
            ("on the shot_clock", "pour déclencher le tir"),
            ("field goals", "paniers marqués dans le jeu"),
            ("field goal percentage", "pourcentage de réussite aux tirs"),
            ("lay_up", "lay-up"),
            ("pick_(?:and|n|&)_roll", "pick-and-roll"),
            ("alley_oop", "alley-oop"),
            ("step_back", "step-back"),
            ("catch_and_shoot", "catch-and-shoot"),
            ("fade_away", "fadeaway"),
            ("pull_up jumper", "tir en sortie de dribble"),
        ]
        .into_iter()
        .map(|(pat, fr)| (Regex::new(&format!("(?i){}", compile(pat))).unwrap(), fr))
        .collect()
    });
    let lower = en.to_ascii_lowercase();
    let mut hits: Vec<_> = table
        .iter()
        .filter_map(|(re, fr)| re.find(en).map(|m| (m, *fr)))
        .filter(|(_, fr)| match *fr {
            "panier" | "paniers" => !lower.contains("bucket of") && !lower.contains("buckets of"),
            "contres" => !lower.contains("blocks away") && !lower.contains("blocks the"),
            "rebonds" => !lower.contains("advertising boards"),
            "aux tirs" => {
                jsre!(r"\b(shoots?|shooting|shot|percent|for|made|makes|goes|went|[0-9]+)\b")
                    .is_match(&lower)
            }
            _ => true,
        })
        .collect();
    hits.sort_by_key(|(m, _)| (m.start(), std::cmp::Reverse(m.len())));
    let mut end = 0;
    let mut terms = Vec::new();
    for (m, fr) in hits {
        if m.start() >= end {
            terms.push((m.as_str(), fr));
            end = m.end();
        }
    }
    terms.truncate(8);
    terms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_apres_un_tir() {
        let tir = "White pulls up from downtown.";
        assert_eq!(shot_reaction("Got it!", tir), Some("Et ça rentre !"));
        assert_eq!(shot_reaction("No good.", tir), Some("C'est raté !"));
        assert_eq!(shot_reaction("Got it?", tir), None);
        assert_eq!(shot_reaction("I got it.", tir), None);
        assert_eq!(shot_reaction("Got it!", "He's two for three."), None);
        assert_eq!(
            shot_reaction("Got it!", "They've been here for three years."),
            None
        );
    }

    #[test]
    fn sens_de_lane_et_expressions_de_jeu() {
        for (en, expected) in [
            (
                "He is looking for a path down the lane.",
                "cherche une ouverture pour pénétrer dans la raquette",
            ),
            ("Brown drives down the lane.", "pénètre dans la raquette"),
            ("White gets in the passing lane.", "ligne de passe"),
            (
                "He has a lane to the basket.",
                "a le champ libre pour attaquer le cercle",
            ),
            (
                "He can't buy a bucket tonight.",
                "n’arrive plus à mettre un panier",
            ),
            ("White knocks down the three!", "marque à trois points"),
            (
                "White pulls up from downtown.",
                "s’arrête et dégaine à trois points",
            ),
            ("He is two for seven from the floor.", "aux tirs"),
        ] {
            let terms = basketball_terms(en);
            assert_eq!(terms.len(), 1, "{en}: {terms:?}");
            assert_eq!(terms[0].1, expected, "{en}");
        }
        for en in [
            "He's in the fast lane.",
            "Back on the road.",
            "He gets up from the floor.",
        ] {
            assert!(basketball_terms(en).is_empty(), "{en}");
        }
    }

    #[test]
    fn reperage() {
        assert_eq!(
            jargon_in(&["Great closeout by Smart, and now the pick and roll."]),
            ["pick-and-roll", "close-out"]
        );
        assert_eq!(jargon_in(&["Step-back three, bang!"]), ["step-back"]);
        assert_eq!(jargon_in(&["He pulls up from deep"]), ["pull-up"]);
        assert_eq!(jargon_in(&["and one!"]), ["and-one"]);
        assert_eq!(jargon_in(&["they switch everything"]), ["switch"]);
        assert_eq!(jargon_in(&["catch and shoot three"]), ["catch-and-shoot"]);
        // Sens courant : pas de jargon.
        assert!(jargon_in(&["They need to close out the game."]).is_empty());
        assert!(jargon_in(&["He's one of the best in the league."]).is_empty());
        assert!(jargon_in(&["Isolated on the wing"]).is_empty());
    }

    #[test]
    fn retrait() {
        let s = strip_jargon("Le pick and roll, puis un catch and shoot dans le corner.");
        assert!(!s.contains("and"), "{s}");
        assert!(!strip_jargon("Un and-one !").contains("and"));
        assert!(strip_jargon("Bon close-out de Smart").contains("Smart"));
    }
}
