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
use std::borrow::Cow;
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
    let words = en.trim().trim_end_matches(['!', '.']).to_ascii_lowercase();
    // Dans deux lancers successifs, « gets the second » signifie une
    // réussite. « Gets the second » sans ce contexte reste ambigu.
    if matches!(words.as_str(), "he gets the second" | "she gets the second")
        && jsre!(r"\b(?:first (?:one |free throw )?(?:is |was )?in and out|misses the first free throw)[.!]*$", "i")
            .is_match(previous.trim())
    {
        return Some("Le deuxième est bon.");
    }
    if matches!(
        words.as_str(),
        "the first one is in and out" | "the first is in and out"
    ) && jsre!(
        r"\b(?:two (?:free throws|shots)|(?:at|to) the line for (?:a pair|two))\b",
        "i"
    )
    .is_match(previous)
    {
        return Some("Le premier ressort du cercle.");
    }
    let fr = match words.as_str() {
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
    jsre!(r"\b(?:shoots|pulls up|puts it up|for three|from (?:way )?(?:downtown|deep)|(?:a|the) (?:jumper|three-pointer))(?: at the (?:horn|buzzer))?[.!,…\s]*$", "i")
        .is_match(previous)
        .then_some(fr)
}

/// À la table de marque, l'annonce enchaîne le nom du joueur, sa faute
/// personnelle et souvent celle de l'équipe. Un simple « that's on me »
/// ou « his first » ne permet pas de trancher entre un tir et une faute.
fn foul_announcement(text: &str, names: &[String]) -> Option<String> {
    let c = jsre!(r"(?x)
        ^(?i:(?:it|that|that\ one)(?:['’]s|\ is)\ on\ )
        (?P<name>\p{Lu}[\p{L}’'.-]*(?:\ \p{Lu}[\p{L}’'.-]*){0,3})
        (?P<number>,?\ (?:number|no\.?)\ [a-z0-9-]+(?:\ [a-z]+)??)?
        ,?\ (?:and\ )?(?:(?:it|that)(?:['’]s|\ is)\ )?
        (?P<rank>(?:his|her)\ (?:first|second|third|fourth|fifth|sixth))
        (?P<team>,?\ and\ (?:the|their)\ (?:first|second|third|fourth|fifth|sixth)
          (?:\ team\ foul)?(?:\ of\ the\ (?:night|game|quarter|half))?(?:\ (?:for|on)\ [\p{L}’'.\ -]+)?)?
        (?P<end>[.!]?)$").captures(text)?;
    // Sans numéro ni total collectif, exiger un joueur de l'effectif
    // et la reprise explicite de la décision (« and that's his fourth »).
    if c.name("number").is_none()
        && c.name("team").is_none()
        && !(names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&c["name"]))
            && jsre!(r"\band (?:that|it)(?:['’]s| is) (?:his|her)\b", "i").is_match(text))
    {
        return None;
    }
    let mut result = String::new();
    // « The foul is on X » a tendance à devenir « faute sur X » en
    // français, ce qui inverse le rôle du joueur. Conserver un sujet actif.
    c.expand(
        "$name$number commits $rank personal foul$team$end",
        &mut result,
    );
    Some(result)
}

/// Un libellé isolé, sans négation ni interrogation.
pub(super) fn shot_clock_violation(en: &str) -> bool {
    jsre!(r"^(?:a )?shot[ -]clock (?:turnover|violation)[.!]?$", "i").is_match(en.trim())
}

// « The six and three Chicago Bulls host… » décrit le bilan avant le
// match. Sans nom propre suivi d'un verbe de rencontre, « two and three »
// peut aussi désigner des postes ou des numéros de maillot.
fn team_record(en: &str) -> Option<String> {
    let c = jsre!(
        r"\b([Tt]he) ([a-z]+(?:-[a-z]+)?|[0-9]{1,2}) and ([a-z]+(?:-[a-z]+)?|[0-9]{1,2}) ((?:[A-Z][a-z]+ ){1,3}[A-Z][a-z]+) (?:host|face|beat|stun|defeat|upset|take on|travel to|win|lose|play)\b"
    )
    .captures(en)?;
    let parse = |s: &str| {
        s.parse::<u8>()
            .ok()
            .or_else(|| super::commentary_clock::number(s))
    };
    let (a, b) = (parse(&c[2])?, parse(&c[3])?);
    if u16::from(a) + u16::from(b) > 82 {
        return None;
    }
    let (win, loss) = (
        if a == 1 { "win" } else { "wins" },
        if b == 1 { "loss" } else { "losses" },
    );
    Some(format!(
        "{}{} ({a} {win}, {b} {loss}){}",
        &en[..c.get(2)?.start()],
        &c[4],
        &en[c.get(4)?.end()..]
    ))
}

/// Numéro employé comme sujet (« 23 drives »). Ne pas toucher à
/// « 23 points », « 23 seconds », aux paires de scores ni aux distances.
pub(super) fn jersey_action(en: &str) -> Option<regex::Match<'_>> {
    jsre!(
        r"^(?:(?:and|but|now|then|here) )?([0-9]{1,2}) (?:dishes (?:it|off|to)|tries (?:it|a|the)|goes (?:up|to|for)|takes (?:it|a|the)|shoots|drives (?:baseline|into|to|through|left|right|down)|passes (?:it|the ball)|kicks (?:it|to)|picks up|fakes|grabs|blocks (?:it|a|the)|feeds|lays|draws|pulls up|attacks|is (?:open|fouled)|with the ball)\b",
        "i"
    )
    .captures(en.trim_end())?
    .get(1)
}

/// Expliciter les libellés de jeu elliptiques avant la traduction. Le
/// contrôle des chiffres lit la même phrase. La transcription reste intacte.
pub(super) fn english_commentary<'a>(en: &'a str, names: &[String]) -> Cow<'a, str> {
    let mut text = super::commentary_clock::source(en);
    if let Some(record) = team_record(&text) {
        text = Cow::Owned(record);
    }
    if let Some(call) = foul_announcement(&text, names) {
        return Cow::Owned(call);
    }
    // Dans le libellé isolé, le motif de la perte de balle est essentiel.
    // Ne pas ajouter de décompte précis, l'horloge peut repartir à 14 s.
    if shot_clock_violation(&text) {
        return Cow::Borrowed("They lose possession because the shot clock has expired.");
    }
    if let Some(number) = jersey_action(&text) {
        return Cow::Owned(format!(
            "{}{} number {}",
            &text[..number.start()],
            if number.start() == 0 {
                "Player"
            } else {
                "player"
            },
            &text[number.start()..],
        ));
    }
    let player = |s: &str| names.iter().any(|name| name.eq_ignore_ascii_case(s));
    // Aux États-Unis « called a foul on X » désigne le joueur sanctionné.
    // Le calque « une faute sur X » en fait la victime en français.
    if let Some(c) = jsre!(r"^(?:the )?((?:referee|ref|official)s?) called (an? (?:(?:shooting|personal|offensive|defensive|technical) )?foul) on ([\p{L}’'. -]+?)[.!]?$", "i").captures(text.trim()) {
        if player(&c[3]) {
            return Cow::Owned(format!("The {} penalized {} for {}.", &c[1], &c[3], &c[2]));
        }
    }
    // Le commentaire reprend après une coupure, sans nommer l'arbitre.
    if !text.contains('?') {
        if let Some(call) = jsre!(r"^called a foul\b", "i").find(&text) {
            return Cow::Owned(format!("The referee called a foul{}", &text[call.end()..]));
        }
    }
    // « Five all now » annonce le score. Ne pas traiter « five all
    // season » ni « all five » comme une égalité.
    if let Some(c) = jsre!(r"^(?:it['’]s )?([0-9]{1,3}|(?:(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)[ -])?[a-z]+)[ -]all(?: now| here)?[.!]?$", "i").captures(&text) {
        if let Some(n) = c[1].parse::<u16>().ok().or_else(|| super::commentary_clock::number(&c[1]).map(u16::from)) {
            return Cow::Owned(format!("The score is tied at {n}."));
        }
    }
    // Ces annonces très courtes ne sont explicitées que si le joueur
    // appartient à l'effectif. « Number five on the court » reste intact.
    if let Some(c) =
        jsre!(r"^out to the corner for ([\p{L}’'. -]+?)[.!]?$", "i").captures(text.trim())
    {
        if player(&c[1]) {
            return Cow::Owned(format!("The ball is passed to {} in the corner.", &c[1]));
        }
    }
    // La feuille d'actions juxtapose le joueur et le libellé. Expliciter
    // le verbe évite « Perd le ballon en touche de ... » et distingue le
    // rebond d'une récupération sur interception.
    if let Some(c) = jsre!(r"^(.+?) (offensive rebound|defensive rebound|out of bounds (?:lost ball|bad pass) turnover)[.!]?$")
        .captures(text.trim())
    {
        if player(&c[1]) {
            let action = match &c[2] {
                "offensive rebound" => "grabs the offensive rebound",
                "defensive rebound" => "grabs the defensive rebound",
                "out of bounds bad pass turnover" => "throws a bad pass out of bounds",
                _ => "loses the ball out of bounds",
            };
            return Cow::Owned(format!("{} {action}.", &c[1]));
        }
    }
    if let Some(c) = jsre!(r"^(?:that['’]s |that is |it['’]s )?(?:foul )?number (one|two|three|four|five|six|[1-6]) on ([\p{L}’' -]+)[.!]?$", "i").captures(&text) {
        if player(&c[2]) {
            let ordinal = match c[1].to_ascii_lowercase().as_str() {
                "one" | "1" => "first",
                "two" | "2" => "second",
                "three" | "3" => "third",
                "four" | "4" => "fourth",
                "five" | "5" => "fifth",
                _ => "sixth",
            };
            return Cow::Owned(format!("That's {}'s {ordinal} personal foul.", &c[2]));
        }
    }
    if let Some(c) = jsre!(r"^(two|three|[23]) shots for ([\p{L}’' -]+)[.!]?$", "i").captures(&text)
    {
        if player(&c[2]) {
            return Cow::Owned(format!("{} free throws for {}.", &c[1], &c[2]));
        }
    }
    if let Some(c) = jsre!(
        r"^((?:\p{Lu}[\p{L}’'.-]* ){1,5})(shooting|loose ball|personal|offensive|technical) foul([.!]?)$"
    )
    .captures(&text)
    {
        // « No shooting foul » ne désigne évidemment aucun joueur.
        if player(c[1].trim()) {
            let article = if &c[2] == "offensive" { "an" } else { "a" };
            return Cow::Owned(format!("{}commits {article} {} foul{}", &c[1], &c[2], &c[3]));
        }
    }
    // « misses free throw 2 of 2 » n'annonce pas un 2/2 aux lancers.
    if let Some(c) =
        jsre!(r"^(.+\b(?:makes|misses) )free throw ([123]) of ([123])([.!]?)$").captures(&text)
    {
        let phrase = match (&c[2], &c[3]) {
            ("1", "1") => "the only free throw",
            ("1", "2") => "the first of two free throws",
            ("2", "2") => "the second of two free throws",
            ("1", "3") => "the first of three free throws",
            ("2", "3") => "the second of three free throws",
            ("3", "3") => "the third of three free throws",
            _ => return text,
        };
        return Cow::Owned(format!("{}{phrase}{}", &c[1], &c[4]));
    }
    if !text.contains("-foot ") {
        return text;
    }
    // Distance du tir, jamais la taille du joueur. Conserver un dixième de
    // mètre. « 1-foot dunk » précise la distance et pas le pied d'appel.
    let shot = jsre!(
        r"\b(?:(an? )|((?:makes|misses) ))?([1-9][0-9]?)-foot ((?:(?:two|three)[ -]point )?(?:(?:step[ -]?back|pull[ -]?up|driving|fadeaway|bank|alley[ -]oop) )?(?:jump ?shot|jumper|shot|dunk|lay[ -]?up))\b"
    );
    match shot.replace_all(&text, |c: &regex::Captures| {
        let verb = c.get(2).map_or("", |v| v.as_str());
        let article = if c.get(1).is_none() && verb.is_empty() {
            ""
        } else if c[4].starts_with("alley") {
            "an "
        } else {
            "a "
        };
        let feet = c[3].parse::<u32>().unwrap_or_default();
        let m = (feet * 3048 + 500) / 1000;
        if m < 10 {
            format!("{verb}{article}{} from {} centimeters", &c[4], m * 10)
        } else {
            format!(
                "{verb}{article}{} from {} meters",
                &c[4],
                f64::from(m) / 10.0
            )
        }
    }) {
        Cow::Owned(s) => Cow::Owned(s),
        Cow::Borrowed(_) => text,
    }
}

// « That's a flagrant one on Green » désigne le joueur sanctionné.
// Dans « he committed a flagrant one on Green », Green peut être la
// victime. Ne déduire le sens de « on » que pour une décision explicite.
fn flagrant_call(en: &str) -> Option<&str> {
    let c = jsre!(
        r"(?:^|\b(?:that['’]s|that is|it['’]s|it is|call(?:ed)?|rule[ds]?|upgrade (?:it|the call|the foul) to)\s+)(?:a )?flagrant (?:one|two|[12]) on ([\p{L}’'.-]+)",
        "i"
    )
    .captures(en)?;
    Some(c.get(1)?.as_str().trim_end_matches('.'))
}

/// Retouches communes aux moteurs et à la relecture vocale d'anciens
/// sous-titres. « Il le passe » reste un verbe.
pub(super) fn french_commentary(en: &str, fr: &str) -> String {
    let timed = super::commentary_clock::french(en, fr);
    let timed = crate::vf::elide_names(&timed);
    // La frontière \b de JavaScript ne considère pas « é » comme une lettre.
    let timed =
        jsre!(r"\b([Ii]l|[Ee]lle|[Oo]n) est été([^\p{L}]|$)").replace_all(&timed, "$1 a été$2");
    let timed =
        jsre!(r"\b([Ii]ls|[Ee]lles) sont été([^\p{L}]|$)").replace_all(&timed, "$1 ont été$2");
    let timed = jsre!(r"\b([Pp]our (?:le|la|les|nous|vous)) ramène(?:nt)?\b")
        .replace_all(&timed, "$1 ramener");
    // « Contre » est également un nom. Après l'auxiliaire, seule la
    // construction verbale convient pour décrire le geste sur le tir.
    let timed = if jsre!(r"\bgoal[ -]?tended\b", "i").is_match(en) {
        jsre!(r"\b(a|ait|avait|aurait) un contre (ce|le|son) tir\b")
            .replace_all(&timed, "$1 contré $2 tir")
    } else {
        Cow::Borrowed(timed.as_ref())
    };
    let timed = jsre!(r"\ben l['’]espace de ([0-9]+) dernières (secondes|minutes)\b")
        .replace_all(&timed, "dans les $1 dernières $2");
    // L'ordre anglais de « their last N games » passe parfois en français.
    // Un bilan aux tirs s'annonce « il est à quatre sur six ».
    let timed = jsre!(r"\b(derniers) (\d+) (matchs|tirs|lancers|essais|paniers)\b")
        .replace_all(&timed, "$2 $1 $3");
    let timed = jsre!(r"\b(dernières) (\d+) (secondes|minutes|tentatives|rencontres)\b")
        .replace_all(&timed, "$2 $1 $3");
    let timed = jsre!(r"\bdepuis les ([0-9]+|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|onze|douze) dernières (secondes|minutes)\b")
        .replace_all(&timed, "depuis $1 $2");
    let timed = jsre!(r"^[Ll]e (New York|Boston|Chicago|Denver|Miami|Golden State|Oklahoma City|Los Angeles|Dallas|Phoenix|Orlando|Houston|Toronto|Cleveland|Brooklyn) (n['’]a|a|est|mène|joue|demande|prend|passe)\b")
        .replace(&timed, "$1 $2");
    let timed =
        jsre!(r"\b(n['’]est|ne sont) que (\d+ sur \d+)\b").replace_all(&timed, "$1 qu’à $2");
    let timed = jsre!(r"\b([Ll])e tir (est|était) (encore|toujours) dans (sa main|ses mains)\b")
        .replace_all(&timed, "${1}e ballon $2 $3 dans $4");
    let timed =
        jsre!(r"\b([Ff])oul sifflée?(?:$|([^\p{L}]))").replace_all(&timed, "${1}aute sifflée$2");
    let timed = jsre!(r"\b([Uu])ne frappe à (trois|deux|[23]) points\b")
        .replace_all(&timed, "${1}n tir à $2 points");
    // L'article peut être présent à la fois dans la consigne de vocabulaire
    // et dans la réponse. Préserver « un un contre un » et « un un-deux ».
    let timed = jsre!(
        r"\b([Uu]n) un (coup de sifflet|tir|lancer|panier|rebond|écran|dunk|temps mort|marcher)\b"
    )
    .replace_all(&timed, "$1 $2");
    let timed = jsre!(r"\b([Pp])remier faute\b").replace_all(&timed, "${1}remière faute");
    let timed = jsre!(
        r"\b([Cc])e (première|seconde|deuxième|troisième|quatrième|cinquième|sixième) faute\b"
    )
    .replace_all(&timed, "${1}ette $2 faute");
    // Dans une double annonce le premier compteur concerne la personne
    // sanctionnée et le second toute l'équipe.
    let timed = jsre!(
        r"\bfaute personnelle(?:,? et|,) sa (première|seconde|deuxième|troisième|quatrième|cinquième|sixième) faute collective\b"
    )
    .replace_all(&timed, "faute personnelle, la $1 faute collective");
    let timed = jsre!(r"\b([Uu])ne? (mauvais|excellent|joli)e? passe([^\p{L}-]|$)")
        .replace_all(&timed, "${1}ne ${2}e passe$3");
    // L'article devant le nom « passe » est féminin. Limiter la retouche
    // aux constructions nominales de la source (« un contre un passe… »
    // peut décrire une action, et un passe peut aussi être un badge).
    let timed = if jsre!(r"\b(?:[Aa]|[Tt]he|[Aa]nother) pass (?:over |out |inside )?to \p{Lu}")
        .is_match(en)
    {
        jsre!(r"\b([Uu])n passe (pour|vers|à) ").replace_all(&timed, "${1}ne passe $2 ")
    } else {
        Cow::Borrowed(timed.as_ref())
    };
    let timed = if jsre!(r"\bfoul\b", "i").is_match(en) {
        jsre!(r"^([Ff])oul (commis|sifflé)([^\p{L}]|$)").replace(&timed, "${1}aute ${2}e$3")
    } else {
        Cow::Borrowed(timed.as_ref())
    };
    let timed = jsre!(r"\bont a sifflé([^\p{L}]|$)").replace_all(&timed, "ont sifflé$1");
    let corrected = jsre!(r"\b([Uu]n|[Ll]e|[Cc]e) (faute|passe (?:aveugle|décisive|supplémentaire|de plus|sans regard)|perte de balle|claquette|interception)\b")
        .replace_all(&timed, |c: &regex::Captures| {
            let article = match &c[1] {
                "Un" => "Une",
                "un" => "une",
                "Le" => "La",
                "le" => "la",
                "Ce" => "Cette",
                _ => "cette",
            };
            if &c[2] == "interception" && article.eq_ignore_ascii_case("la") {
                format!("{}’{}", &article[..1], &c[2])
            } else {
                format!("{article} {}", &c[2])
            }
        });
    if let Some(player) = flagrant_call(en) {
        return jsre!(r"([Ff]aute flagrante (?:de type |de niveau )?[12]) sur ([\p{L}’'.-]+)")
            .replace(&corrected, |c: &regex::Captures| {
                if c[2].trim_end_matches('.').eq_ignore_ascii_case(player) {
                    format!("{} contre {}", &c[1], &c[2])
                } else {
                    c[0].to_owned()
                }
            })
            .into_owned();
    }
    if jsre!(r"\ba travel on\b", "i").is_match(en) {
        return corrected.replace("marcher de sur ", "marcher de ");
    }
    if let Some(suffix) = corrected
        .strip_prefix("c’est raté")
        .filter(|_| en.starts_with("No good"))
    {
        return format!("C’est raté{suffix}");
    }
    corrected.into_owned()
}

/// Traductions propres au commentaire sportif, seulement quand la forme
/// anglaise est présente. Les expressions composées passent avant les mots.
pub(crate) fn basketball_terms(en: &str) -> Vec<(&str, String)> {
    static TABLE: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        [
            // Une pénétration, une ouverture et une ligne de passe sont
            // trois emplois différents de « lane ».
            (r"(?:looks|is looking|searches) for (?:a|his) (?:way|path) (?:down|into|through) the lane", "cherche une ouverture pour pénétrer dans la raquette"),
            ("(?:drives|cuts|goes|gets|penetrates) (?:down|into|through) the lane", "pénètre dans la raquette"),
            ("(?:down|into|through|in) the lane", "dans la raquette"),
            ("(?:has|finds) (?:an open|a) lane to the (?:basket|rim)", "a le champ libre pour attaquer le cercle"),
            ("jumps (?:the|that) passing lane", "coupe la ligne de passe"),
            ("passing lane", "ligne de passe"),
            ("passing lanes", "lignes de passe"),
            ("driving lane", "axe de pénétration"),
            ("drives baseline", "attaque par la ligne de fond"),
            ("baseline jumper", "tir en suspension en ligne de fond"),
            ("jumper from the free_throw line", "tir à mi-distance à hauteur des lancers francs"),
            ("(?:nails|hits|makes|sinks|drains|knocks down) (?:the|a) jumper", "réussit un tir en suspension"),
            ("lays (?:it|that|the ball) in", "marque en double pas"),
            ("first half", "première mi-temps"),
            ("second half", "deuxième mi-temps"),
            ("full_court press", "pressing tout terrain"),
            ("(?:crosses|crossed|passed) the timeline", "franchit la ligne médiane"),
            ("taking the ball out", "fait la remise en jeu"),
            ("(?:is |will be )?taking it out", "effectue la remise en jeu"),
            ("to inbound", "à la remise en jeu"),
            ("inbounds (?:it|the ball)", "effectue la remise en jeu"),
            ("foul line", "ligne des lancers francs"),
            ("scorer['’]?s? table", "table de marque"),
            ("at the table discussing", "à la table de marque pour discuter de"),
            ("score_book", "feuille de match"),
            ("they(?:['’]re| are) (?:looking|checking) in the book", "ils consultent la feuille de match"),
            // Le ballon peut aussi avoir été touché par un attaquant.
            ("(?:an )?offensive goal_tend(?:ing)?(?: violation)?", "une intervention illégale en attaque"),
            ("(?:a )?defensive goal_tend(?:ing)?(?: violation)?", "un contre illégal"),
            ("(?:a )?goal_tend", "un contre illégal"),
            ("goal_tended (?:that|it)", "a contré ce tir illégalement"),
            ("goal_tended", "a commis un contre illégal"),
            ("(?:a )?goal_tending violation", "un contre illégal"),
            ("pass out of bounce", "passe en touche"),
            ("(?:give|gave|gives) (?:him|her) a travel", "lui sifflent un marcher"),
            ("(?:a )?(?:traveling|travelling) violation", "un marcher"),
            ("they(?:['’]re| are) in the penalty", "ils ont atteint la limite de fautes collectives"),
            ("they must be in the penalty", "ils doivent avoir atteint la limite de fautes collectives"),
            ("in the penalty", "à la limite des fautes collectives"),
            ("(?:shooting|shoots) (?:a )?one_and_one", "tire un lancer franc, puis un deuxième en cas de réussite"),
            ("(?:dishes|passes) (?:it |the ball )?off", "fait la passe"),
            ("(?:it's|it’s|it is|the ball is) stripped", "le ballon lui est arraché"),
            ("(?:gets|is) stripped of the ball", "se fait prendre le ballon"),
            ("puts up (?:a|the|another) three(?:_pointer)?", "tente un tir à trois points"),
            ("(?:that's|that’s|that is) no good", "c’est raté"),
            ("(?:will go|goes) to the line for (?:a pair|two)", "va tirer deux lancers francs"),
            ("steps (?:to )?the line", "se présente sur la ligne des lancers"),
            ("(?:is|gets) fouled", "subit une faute"),
            ("foul (?:is |was )?on the floor", "faute hors action de tir"),
            ("(?:officials|refs|referees) called a foul", "arbitres ont sifflé une faute"),
            ("called a foul", "a sifflé une faute"),
            ("on (?:this|that) play", "sur cette action"),
            ("rebound down by", "rebond pour"),
            ("pass inside to", "passe à l’intérieur pour"),
            ("pass over to", "passe pour"),
            ("puts it up", "tente sa chance"),
            ("they go underneath", "ils jouent sous le panier"),
            ("pushes (?:it|the ball) up the floor", "remonte le ballon"),
            ("the extra pass", "la passe de plus"),
            ("what a find", "quelle passe"),
            ("(?:an )?easy bucket", "un panier facile"),
            ("working against", "en un contre un face à"),
            ("who['’]s guarding", "qui défend sur"),
            ("gets a screen from", "profite d’un écran de"),
            ("turns the corner", "déborde son défenseur"),
            ("(?:kicks|passes) it out to", "ressort le ballon pour"),
            ("^out to$", "le ballon ressort pour"),
            ("kicks it out", "ressort le ballon"),
            ("with (?:the|a) no_look pass", "fait une passe aveugle"),
            ("no_look pass", "passe aveugle"),
            ("cuts back_door", "coupe dans le dos de la défense"),
            ("hits (?:him|her) in stride", "lui donne le ballon dans la course"),
            ("chase_down block", "contre en poursuite"),
            ("gets switched onto", "se retrouve en défense sur"),
            ("takes (?:him|her) to the block", "l’emmène au poste bas"),
            ("posts up", "joue dos au panier"),
            ("spins baseline", "pivote côté ligne de fond"),
            ("a tough whistle", "un coup de sifflet sévère"),
            ("a tough call", "un coup de sifflet sévère"),
            ("(?:was|went) straight up", "est resté bien vertical"),
            ("has (?:still )?a foul to give", "peut encore faire faute sans donner de lancers francs"),
            ("have (?:still )?a foul to give", "peuvent encore faire faute sans donner de lancers francs"),
            ("is out of time_outs", "n’a plus de temps mort"),
            ("are out of time_outs", "n’ont plus de temps mort"),
            ("one_point game", "un point d’écart"),
            ("with the hesitation", "feinte le départ"),
            ("gets to the cup", "attaque le cercle"),
            ("and the foul", "et la faute en prime"),
            ("blows by", "déborde"),
            ("finishes with (?:the|his|her) left hand over the top", "conclut main gauche par-dessus la défense"),
            ("finishes with (?:the|his|her) right hand over the top", "conclut main droite par-dessus la défense"),
            ("finishes with (?:the|his|her) left hand", "conclut main gauche"),
            ("finishes with (?:the|his|her) right hand", "conclut main droite"),
            ("in (?:the|this) quarter", "dans ce quart-temps"),
            ("what an effort play", "quel effort"),
            ("double clutch", "double clutch"),
            ("wide open", "complètement démarqué"),
            ("(?:in|from) the corner", "dans le corner"),
            ("from the wing", "sur l'aile"),
            ("pops (?:out )?to the top of the key", "s’écarte en tête de raquette"),
            ("(?:to|at) the top of the key", "en tête de raquette"),
            ("trailing", "en deuxième vague"),
            ("go small", "jouer avec un cinq de petite taille"),
            ("at the four", "au poste 4"),
            ("at the five", "au poste 5"),
            ("brings (?:it|the ball) up the (?:floor|court)", "remonte le ballon"),
            ("brings the ball up", "remonte le ballon"),
            // Une détente pour capter le ballon, sans indication de tir.
            ("way up to (?:get|catch|grab) (?:it|that one|the ball)", "très haut pour récupérer le ballon"),
            ("way up to (?:get|grab) (?:that|the) (?:rebound|board)", "très haut pour prendre le rebond"),
            ("(?:takes|grabs|gets|with) the rebound", "prend le rebond"),
            ("no good", "c’est raté"),
            ("needs a stop", "doit réussir un stop défensif"),
            ("need a stop", "doivent réussir un stop défensif"),
            ("high screen", "écran haut"),
            ("(?:from|at) the elbow", "à l’angle de la raquette"),
            ("(?:finishes|scores) off the glass", "marque avec la planche"),
            ("banks it in", "marque avec la planche"),
            ("gets (?:the|a friendly) roll", "marque avec un peu de réussite"),
            ("tips it in", "marque sur une claquette"),
            ("(?:it|that) rolls out", "le ballon ressort du cercle"),
            ("(?:it|that) won['’]t count", "le panier est refusé"),
            ("no basket", "panier refusé"),
            ("(?:throws it down|slams it down|dunks) with (?:two|both) hands", "dunke à deux mains"),
            ("(?:throws it down|slams it down|dunks) with one hand", "dunke à une main"),
            ("(?:throws|slams) it down", "dunke"),
            ("slam", "dunk"),
            ("got it", "ça rentre"),
            ("splash", "ficelle"),
            ("(?:hits|drains|buries|knocks down|nails) (?:a|the) (?:three(?:_pointer)?|triple)", "marque à trois points"),
            ("(?:hits|drains|buries|knocks down) another (?:three(?:_pointer)?|triple)", "marque encore à trois points"),
            ("(?:knocks it down|buries it)", "marque"),
            ("pulls up (?:from downtown|for three)", "s’arrête et dégaine à trois points"),
            ("pulls up (?:from|at) the elbow", "s’arrête et tire à l’angle de la raquette"),
            ("from way downtown", "de très loin"),
            ("corner three", "tir à trois points dans le corner"),
            ("from the (?:floor|field)", "aux tirs"),
            ("(?:to the line|at the line) for two", "pour deux lancers francs"),
            ("he['’]ll shoot two", "il va tirer deux lancers francs"),
            ("she['’]ll shoot two", "elle va tirer deux lancers francs"),
            ("splits (?:the pair|his free_throws|her free_throws)", "réussit un lancer franc sur deux"),
            ("first one is short", "le premier est trop court"),
            ("second one is short", "le deuxième est trop court"),
            ("in the bonus", "bénéficie du bonus"),
            ("nothing but net", "ficelle"),
            ("can['’]t buy a bucket", "n’arrive plus à mettre un panier"),
            ("picks his pocket", "lui chipe le ballon"),
            ("off to the races", "part en contre-attaque"),
            ("swats it away", "contre le tir"),
            ("turned it over", "perdu le ballon"),
            ("(?:lead|deficit) is down to single digits", "écart retombe sous les dix points"),
            ("throw up a prayer", "tenter un tir désespéré"),
            ("throws up a prayer", "tente un tir désespéré"),
            ("are you kidding me", "c’est incroyable"),
            ("shot_clock winding down", "on arrive au bout des 24 secondes"),
            ("calls timeout", "demande un temps mort"),
            ("full timeout", "temps mort"),
            ("shot clock turnover", "ballon perdu, les 24 secondes sont écoulées"),
            ("out of bounds lost ball turnover", "perd le ballon en touche"),
            ("call timeout", "demander un temps mort"),
            ("at the (?:buzzer|horn)", "au buzzer"),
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
            ("dimes", "passes décisives"),
            ("fouled out", "exclu pour fautes"),
            ("in foul trouble", "pénalisé par les fautes"),
            ("picks up his fourth foul", "commet sa quatrième faute"),
            ("picks up his fifth foul", "commet sa cinquième faute"),
            ("picks up his sixth foul", "commet sa sixième faute"),
            ("shooting foul", "faute sur un tir"),
            ("loose ball foul", "faute dans la lutte pour le ballon"),
            ("personal foul", "faute personnelle"),
            ("team foul", "faute collective"),
            ("step_back jump_shot", "tir en step-back"),
            ("driving float(?:er|ing jump_shot)", "floater en pénétration"),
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
            ("a travel on", "un marcher de"),
            // Une charge est un passage en force. Une faute offensive
            // peut aussi sanctionner un écran illégal, par exemple.
            ("is called for a charge", "commet un passage en force"),
            ("was called for a charge", "a commis un passage en force"),
            ("is called for an offensive foul", "commet une faute offensive"),
            ("(?:officials|refs|referees) upgrade (?:it|the call|the foul) to a", "arbitres requalifient la faute en"),
            ("flagrant (?:one|1) on", "faute flagrante de type 1 contre"),
            ("flagrant (?:two|2) on", "faute flagrante de type 2 contre"),
            ("flagrant (?:one|1)", "faute flagrante de type 1"),
            ("flagrant (?:two|2)", "faute flagrante de type 2"),
            ("the call (?:on the floor )?stands", "la décision est maintenue"),
            ("the call is overturned", "la décision est annulée"),
            ("(?:it|that) was off", "le dernier à toucher le ballon était"),
            ("technical foul", "faute technique"),
            ("jump ball", "entre-deux"),
            ("shooting from the field", "réussite aux tirs"),
            ("three_point play", "action à trois points"),
            ("four_point play", "action à quatre points"),
            ("from three_point range", "à trois points"),
            ("on the shot_clock", "pour déclencher le tir"),
            ("field goals", "paniers marqués dans le jeu"),
            ("field goal", "tir dans le jeu"),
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
        .filter(|(m, fr)| match *fr {
            "lui sifflent un marcher" => !jsre!(r"^ (?:agent|bag|pass|voucher|day|allowance|guide|schedule)\b").is_match(&lower[m.end()..]),
            "à la limite des fautes collectives" | "ils ont atteint la limite de fautes collectives"
                | "ils doivent avoir atteint la limite de fautes collectives" =>
                !jsre!(r"^ (?:box|area|shootout)\b").is_match(&lower[m.end()..]),
            "fait la passe" => !jsre!(r"^ (?:as|on|to the side|the court)\b").is_match(&lower[m.end()..]),
            "le ballon lui est arraché" => jsre!(r"^(?:[.!?,…]|$| by\b)").is_match(&lower[m.end()..]),
            "tente un tir à trois points" => !jsre!(r"^[ -](?:points?|assists?|rebounds?|shots?)\b").is_match(&lower[m.end()..]),
            "réussit un tir en suspension" => !jsre!(r"^ from the free[ -]?throw line\b").is_match(&lower[m.end()..]),
            "marque en double pas" => jsre!(r"^(?:$|[.,!…]| (?:and|off|with|on|for|over|at|as)\b)").is_match(&lower[m.end()..]),
            "effectue la remise en jeu" => !jsre!(r"^ (?:on|of|for)\b").is_match(&lower[m.end()..]),
            "à la remise en jeu" => !lower[m.end()..].starts_with(" traffic"),
            "passe en touche" => jsre!(r"\blast touch(?:ed)? by\b").is_match(&lower),
            "un contre illégal" | "a contré ce tir illégalement" | "a commis un contre illégal"
                | "une intervention illégale en attaque" =>
                !jsre!(r"\b(?:hockey|goalie|goalkeeper|soccer)\b").is_match(&lower),
            "très haut pour récupérer le ballon" | "très haut pour prendre le rebond" => {
                let before = lower[..m.start()].trim_end();
                before.is_empty() || jsre!(r"\b(?:goes|went|gets|got|jumps|jumped|rises|rose|leaps|leapt|climbs)$").is_match(before)
            }
            "panier" | "paniers" => !lower.contains("bucket of") && !lower.contains("buckets of"),
            "marque avec un peu de réussite" => {
                !jsre!(r"^ (?:man|player|going|started)\b").is_match(&lower[m.end()..])
                    && !jsre!(r"\b(?:if|unless|never|not|doesn['’]t)\b").is_match(&lower)
            }
            "dunk" => jsre!(r"\b(?:lob|alley[- ]oop|rim|dunk)\b").is_match(&lower),
            "ça rentre" | "ficelle" if !m.as_str().eq_ignore_ascii_case("nothing but net") =>
                jsre!(r"\b(?:pulls up|for three|three[- ]pointer|downtown|shoots|wide open|from deep|jumper|corner|elbow)\b").is_match(&lower),
            "dans le corner" => jsre!(r"\b(?:drives|three|shoots|kicks|pass(?:es)?|finds|open|shot|ball)\b").is_match(&lower),
            "subit une faute" => !lower[m.end()..].starts_with(" out"),
            "première mi-temps" | "deuxième mi-temps" => {
                !jsre!(r"^ of (?:this|the|that|a) (?:quarter|season|year|period|shot clock)\b").is_match(&lower[m.end()..])
            }
            "ils jouent sous le panier" => jsre!(r"^[.,!…\s]*$").is_match(&lower[m.end()..]),
            "tente sa chance" => !lower[m.end()..].starts_with(" on the board"),
            "déborde son défenseur" => jsre!(r"\b(?:drive|drives|foul|screen|pick|rim|basket|lay.up)\b").is_match(&lower),
            "en un contre un face à" => !jsre!(r"\b(?:clock|time|odds|everything)\b").is_match(&lower),
            "arbitres requalifient la faute en" => lower[m.end()..].starts_with(" flagrant"),
            "faute flagrante de type 1 contre" | "faute flagrante de type 2 contre" => flagrant_call(en).is_some(),
            "en deuxième vague" => {
                jsre!(r"\b(?:finds?|hits?|feeds?|passes? to|kicks? it (?:back )?to) (?:[\p{L}.’'-]+ ){1,3}$").is_match(&lower[..m.start()])
                    && jsre!(r"^(?:[.,!…\s]*$|[,.!…]| (?:on the break|in transition)\b)").is_match(&lower[m.end()..])
            }
            "c’est raté" if !m.as_str().eq_ignore_ascii_case("no good") => {
                jsre!(r"^(?:[.!?,…]|$)").is_match(&lower[m.end()..])
            }
            "c’est raté" => {
                jsre!(r"\b(?:rebound|shot|jumper|three.pointer|lay.up|free throw|for three|from deep|dunk)\b").is_match(&lower)
                    && !lower.contains("no good reason")
            }
            "doit réussir un stop défensif" | "doivent réussir un stop défensif" => {
                jsre!(r"^(?:[.,!…\s]*| (?:here|now|on (?:this|the next) possession)[.,!…\s]*)$").is_match(&lower[m.end()..])
            }
            "contres" => !lower.contains("blocks away") && !lower.contains("blocks the"),
            "rebonds" => !lower.contains("advertising boards"),
            "passes décisives" if lower.contains("dimes") => !lower.contains("nickels"),
            "le dernier à toucher le ballon était" => {
                jsre!(r"\b(?:review|call|challeng\w*|out of bounds|last touch)\b").is_match(&lower)
            }
            "dans ce quart-temps" => {
                jsre!(r"\b(?:already|right now|so far|score[sd]?|points?|rebounds?|assists?|steals?|turnovers?|has \d+)\b").is_match(&lower)
                    && !jsre!(r"\b(?:end|late|left|remaining|clock|to go)\b").is_match(&lower)
            }
            "conclut main gauche par-dessus la défense" | "conclut main droite par-dessus la défense" => {
                !lower[m.end()..].starts_with(" of ")
            }
            "au poste 4" | "au poste 5" => {
                !jsre!(r"\bat the (?:four|five)[- ](?:minute|second)\b").is_match(&lower)
            }
            "et la faute en prime" => {
                jsre!(r"^[!.,…\s]*$").is_match(&lower[m.end()..])
                    && jsre!(r"\b(?:rim|cup|bucket|basket|score[sd]?|dunks?|lay[- ]?up|finishe[sd]|puts it in|makes it|it.s good)\b").is_match(&lower)
            }
            "est resté bien vertical" => {
                jsre!(r"\b(?:foul|call|whistle|contact|defense|defender|block|challenge|referees?)\b").is_match(&lower)
            }
            "un coup de sifflet sévère" if m.as_str().eq_ignore_ascii_case("a tough call") => {
                jsre!(r"\b(?:foul|whistle|contact|defense|block|straight up|referees?|officials?)\b").is_match(&lower)
            }
            "aux tirs" => {
                jsre!(r"\b(shoots?|shooting|shot|percent|for|made|makes|goes|went|[0-9]+)\b|%")
                    .is_match(&lower)
            }
            _ => true,
        })
        .map(|(m, fr)| (m, fr.to_owned()))
        .collect();
    // Dans le jeu, un « 12-2 run » est une série de points. Conserver les
    // deux valeurs dans la consigne, sans traiter un bilan de saison ainsi.
    if lower.contains("run") {
        for (pair, a, b) in super::commentary_facts::scoring_runs(en) {
            hits.push((pair, format!("série de {a}-{b}")));
        }
    }
    // Dans le décompte des paniers, « that's her fifth three of the game »
    // désigne le cinquième panier de loin. « She takes her fifth three »
    // ne décrit qu'une tentative. Garder la distinction jusque dans le lexique.
    if lower.contains("three")
        && !en.contains('?')
        && !jsre!(r"\b(?:miss(?:ed|es)?|attempts?|short|off|blocked|doesn['’]t|not|won['’]t)\b")
            .is_match(&lower)
    {
        if let Some(c) = jsre!(
            concat!(
                r"\b(?:(?:it|that)['’]s|(?:it|that|this) is) (?:already )?(?:his|her|their)\s+",
                r"(?:first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth|",
                r"eleventh|twelfth|thirteenth|fourteenth|[0-9]{1,2}(?:st|nd|rd|th))\s+",
                r"(three(?:[ -]pointer)? (?:of the (night|game|quarter|half|season)|tonight))\b"
            ),
            "i"
        )
        .captures(en)
        {
            let period = match c.get(2).map(|p| &lower[p.range()]) {
                Some("game") => "du match",
                Some("quarter") => "du quart-temps",
                Some("half") => "de la mi-temps",
                Some("season") => "de la saison",
                _ => "de la soirée",
            };
            // Conserver la période dans le terme pour ne pas modifier
            // un autre « three » de la même phrase, par exemple l'écart.
            hits.push((c.get(1).unwrap(), format!("panier à trois points {period}")));
        }
    }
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
    fn charge_et_decompte_des_paniers_de_loin() {
        for (en, expected) in [
            (
                "Reaves is called for a charge.",
                "commet un passage en force",
            ),
            (
                "He was called for a charge.",
                "a commis un passage en force",
            ),
            (
                "She is called for an offensive foul.",
                "commet une faute offensive",
            ),
            (
                "That's her fifth three of the game.",
                "panier à trois points du match",
            ),
            (
                "It is their third three-pointer of the half!",
                "panier à trois points de la mi-temps",
            ),
            (
                "That's his fourth three of the night, his team leads by three.",
                "panier à trois points de la soirée",
            ),
        ] {
            assert!(
                basketball_terms(en).iter().any(|(_, t)| t == expected),
                "{en}"
            );
        }
        for en in [
            "She takes her fifth three of the game.",
            "That's his third three of the game, all missed.",
            "It's her second three-point attempt tonight.",
            "He draws a charge on defense.",
            "That's his first three of the game?",
        ] {
            assert!(
                !basketball_terms(en).iter().any(|(_, t)| {
                    t.starts_with("panier à trois points") || t.contains("commet un passage")
                }),
                "{en}"
            );
        }
    }

    #[test]
    fn les_fautes_le_temps_de_jeu_et_les_prises_de_rebond() {
        for (en, french) in [
            ("She is fouled.", "subit une faute"),
            ("Early in the second half.", "deuxième mi-temps"),
            ("Rebound down by Smart.", "rebond pour"),
            (
                "The jumper from the free throw line.",
                "tir à mi-distance à hauteur des lancers francs",
            ),
        ] {
            assert!(
                basketball_terms(en)
                    .iter()
                    .any(|(_, reading)| reading == french),
                "{en}"
            );
        }
        for en in [
            "He is fouled out.",
            "In the second half of the season.",
            "They go underneath the screen.",
        ] {
            assert!(!basketball_terms(en).iter().any(|(_, reading)| matches!(
                reading.as_str(),
                "subit une faute" | "deuxième mi-temps" | "ils jouent sous le panier"
            )));
        }
        assert_eq!(
            french_commentary("", "Foul sifflé sur l’action."),
            "Faute sifflée sur l’action."
        );
        assert_eq!(
            french_commentary("", "Une frappe à trois points."),
            "Un tir à trois points."
        );
    }

    #[test]
    fn les_numeros_de_maillot_ne_sont_pas_des_distances() {
        for (en, expected) in [
            ("24 drives baseline.", "Player number 24 drives baseline."),
            ("And 5 tries it.", "And player number 5 tries it."),
            ("Now 00 pulls up.", "Now player number 00 pulls up."),
        ] {
            assert_eq!(english_commentary(en, &[]), expected);
        }
        for en in [
            "21 passes in one possession.",
            "12 drives per game.",
            "23 points in the second half.",
            "18 seconds left.",
            "Two steps from 24 feet.",
            "21-20 after the basket.",
        ] {
            assert_eq!(english_commentary(en, &[]), en);
        }
    }

    #[test]
    fn les_actions_distinguent_lancer_duel_et_penalite() {
        for (en, fr) in [
            ("He puts up a three.", "tente un tir à trois points"),
            ("They gave him a travel.", "lui sifflent un marcher"),
            ("She dishes it off.", "fait la passe"),
            ("It's stripped!", "le ballon lui est arraché"),
            (
                "They're in the penalty.",
                "ils ont atteint la limite de fautes collectives",
            ),
            (
                "Shooting a one-and-one.",
                "tire un lancer franc, puis un deuxième en cas de réussite",
            ),
        ] {
            assert!(basketball_terms(en).iter().any(|(_, t)| t == fr), "{en}");
        }
        for en in [
            "He puts up three points a game.",
            "They gave her a travel voucher.",
            "One on one in practice.",
            "It's stripped of its paint.",
            "They're in the penalty box.",
            "That's no good reason.",
        ] {
            assert!(basketball_terms(en).is_empty(), "{en}");
        }
    }

    #[test]
    fn les_verbes_de_la_contestation_et_du_retour_au_score() {
        for (en, fr, expected) in [
            (
                "I don't think she goaltended it.",
                "Je ne crois pas qu’elle ait un contre ce tir illégalement.",
                "Je ne crois pas qu’elle ait contré ce tir illégalement.",
            ),
            (
                "He has a block tonight.",
                "Il a un contre ce soir.",
                "Il a un contre ce soir.",
            ),
            (
                "To bring them back within two.",
                "Pour les ramène à deux points.",
                "Pour les ramener à deux points.",
            ),
        ] {
            assert_eq!(french_commentary(en, fr), expected, "{en}");
        }
    }

    #[test]
    fn les_bilans_et_les_tirs_en_cours_de_phrase() {
        assert_eq!(
            english_commentary("Tonight, the six and one Denver Nuggets host Boston.", &[]),
            "Tonight, the Denver Nuggets (6 wins, 1 loss) host Boston."
        );
        for en in [
            "The two and three play together.",
            "The five and six Golden State players.",
            "Watch the two and three New York defenders.",
            "The 99 and 100 Indiana Pacers face Boston.",
        ] {
            assert_eq!(english_commentary(en, &[]), en);
        }
        for (en, expected) in [
            ("Hart knocks down a jumper.", "réussit un tir en suspension"),
            (
                "She hits the jumper from the free throw line.",
                "tir à mi-distance à hauteur des lancers francs",
            ),
            ("He lays it in and draws contact.", "marque en double pas"),
        ] {
            assert_eq!(basketball_terms(en)[0].1, expected, "{en}");
        }
        assert!(basketball_terms("He lays it in his hands.").is_empty());
    }

    #[test]
    fn les_interventions_sur_le_tir_et_la_table_de_marque() {
        for (en, expected) in [
            ("He is taking it out.", "effectue la remise en jeu"),
            ("White to inbound.", "à la remise en jeu"),
            (
                "They’re checking in the book.",
                "ils consultent la feuille de match",
            ),
            ("Check the scorebook.", "feuille de match"),
            ("From the foul line.", "ligne des lancers francs"),
            ("They called a goaltend.", "un contre illégal"),
            (
                "The call is offensive goaltending.",
                "une intervention illégale en attaque",
            ),
            ("A defensive goaltending violation.", "un contre illégal"),
            (
                "I don't think he goaltended that.",
                "a contré ce tir illégalement",
            ),
            (
                "Pass out of bounce, last touched by the Heat.",
                "passe en touche",
            ),
        ] {
            assert!(
                basketball_terms(en).iter().any(|(_, fr)| fr == expected),
                "{en}"
            );
        }
        for en in [
            "He's taking it out on the referee.",
            "He was taking it out of his bag.",
            "The best goaltend in hockey.",
            "Pass out of bounce.",
        ] {
            assert!(basketball_terms(en).is_empty(), "{en}");
        }
    }

    #[test]
    fn noms_feminins_du_basket_et_participes() {
        for (en, fr, expected) in [
            (
                "His first personal and the third team foul.",
                "Il commet sa première faute personnelle et sa troisième faute collective.",
                "Il commet sa première faute personnelle, la troisième faute collective.",
            ),
            (
                "The team commits its third team foul.",
                "L’équipe commet sa troisième faute collective.",
                "L’équipe commet sa troisième faute collective.",
            ),
            (
                "Avoid that fourth foul.",
                "Éviter ce quatrième faute.",
                "Éviter cette quatrième faute.",
            ),
            (
                "A pass over to Hart.",
                "Un passe pour Hart.",
                "Une passe pour Hart.",
            ),
            (
                "Great pass by Hart.",
                "Un excellent passe de Hart.",
                "Une excellente passe de Hart.",
            ),
            (
                "A master key.",
                "Un excellent passe-partout.",
                "Un excellent passe-partout.",
            ),
            (
                "Another pass to White.",
                "Encore un passe à White.",
                "Encore une passe à White.",
            ),
            (
                "A pass to White.",
                "Il le passe à White.",
                "Il le passe à White.",
            ),
            (
                "A pass to the arena.",
                "Un passe pour la salle.",
                "Un passe pour la salle.",
            ),
            ("Called a foul.", "Foul sifflé.", "Faute sifflée."),
            (
                "Foul by Green.",
                "Foul commis par Green.",
                "Faute commise par Green.",
            ),
        ] {
            assert_eq!(french_commentary(en, fr), expected, "{en}");
        }
    }

    #[test]
    fn annonce_a_la_table_nom_numero_faute_personnelle_et_collective() {
        for (en, expected) in [
            ("That one is on Tatum, his second, and the third on Boston.",
             "Tatum commits his second personal foul, and the third on Boston."),
            ("That's on Jane Doe number twelve and that's her first.",
             "Jane Doe number twelve commits her first personal foul."),
            ("That is on Josh Hart, number 3, and that is his first and the first for the Knicks.",
             "Josh Hart, number 3 commits his first personal foul and the first for the Knicks."),
            ("That is on Jones number twenty one and that is her first and the first of the night for the Sharks.",
             "Jones number twenty one commits her first personal foul and the first of the night for the Sharks."),
            ("Called a foul underneath.", "The referee called a foul underneath."),
        ] {
            assert_eq!(english_commentary(en, &[]), expected);
        }
        for en in [
            "That is on Curry and that is his first turnover of the night.",
            "That’s on me, that was my first time watching the Warriors.",
            "That is on Jones, his second.",
            "That is on Tatum number zero and that is his first shot.",
            "Called a foul? No, a timeout.",
        ] {
            assert_eq!(english_commentary(en, &[]), en);
        }
        assert_eq!(basketball_terms("Out to")[0].1, "le ballon ressort pour");
        assert!(basketball_terms("Out to lunch").is_empty());
    }

    #[test]
    fn les_decisions_et_passes_breves_exigent_un_nom_connu() {
        let names = ["Hart".into(), "Curry".into(), "Green".into()];
        for (en, explicit) in [
            (
                "The officials called a foul on Hart.",
                "The officials penalized Hart for a foul.",
            ),
            (
                "The ref called an offensive foul on Curry!",
                "The ref penalized Curry for an offensive foul.",
            ),
            (
                "That’s on Green, and that’s his fourth.",
                "Green commits his fourth personal foul.",
            ),
            (
                "Out to the corner for Curry.",
                "The ball is passed to Curry in the corner.",
            ),
        ] {
            assert_eq!(english_commentary(en, &names), explicit);
            assert_eq!(english_commentary(en, &[]), en);
        }
        for en in [
            "The officials called a foul on the floor.",
            "The officials called a foul on Hart?",
            "That is on Curry and that is his first turnover of the night.",
            "That's on Green, his first.",
            "Out to the corner for a screen.",
        ] {
            assert_eq!(english_commentary(en, &names), en);
        }
        for (en, fr) in [
            ("Butler gets the roll.", "marque avec un peu de réussite"),
            ("His third team foul.", "faute collective"),
            ("The foul was on the floor.", "faute hors action de tir"),
            ("Not a single field goal.", "tir dans le jeu"),
            (
                "Look at the field goal percentage.",
                "pourcentage de réussite aux tirs",
            ),
        ] {
            let terms = basketball_terms(en);
            assert_eq!(terms.len(), 1, "{en} → {terms:?}");
            assert_eq!(terms[0].1, fr);
        }
        assert!(basketball_terms("He gets the roll man open.").is_empty());
        assert_eq!(
            french_commentary("First personal.", "Premier faute personnelle."),
            "Première faute personnelle."
        );
        assert_eq!(
            french_commentary("Bad pass.", "Un mauvais passe en touche."),
            "Une mauvaise passe en touche."
        );
        assert_eq!(
            french_commentary("Bad pass.", "Une mauvaise passe en touche."),
            "Une mauvaise passe en touche."
        );
        assert_eq!(
            french_commentary("They called a foul.", "Ils ont a sifflé une faute."),
            "Ils ont sifflé une faute."
        );
    }

    #[test]
    fn annonces_courtes_au_micro() {
        let names = vec!["Brunson".to_owned(), "Green".to_owned()];
        for (en, expected) in [
            (
                "That's number five on Green.",
                "That's Green's fifth personal foul.",
            ),
            ("Two shots for Brunson.", "Two free throws for Brunson."),
            ("Five all now.", "The score is tied at 5."),
            ("It's 38-all!", "The score is tied at 38."),
        ] {
            assert_eq!(english_commentary(en, &names), expected);
        }
        for en in [
            "Number five on the court.",
            "Two shots for the whole game.",
            "Just five all season.",
            "He's number five on Green.",
            "Two shots for Brunson last night.",
            "Three shots for free.",
        ] {
            assert_eq!(english_commentary(en, &names), en);
        }
        assert_eq!(
            english_commentary("Two shots for Green.", &[]),
            "Two shots for Green."
        );
        assert_eq!(
            shot_reaction("He gets the second.", "The first one is in and out."),
            Some("Le deuxième est bon.")
        );
        assert_eq!(
            shot_reaction("He gets the second.", "The first rebound."),
            None
        );
        assert_eq!(
            shot_reaction("The first is in and out!", "Two shots for Green."),
            Some("Le premier ressort du cercle.")
        );
        assert_eq!(
            french_commentary("", "Le passe supplémentaire."),
            "La passe supplémentaire."
        );
        assert_eq!(
            french_commentary("", "Il le passe à Green."),
            "Il le passe à Green."
        );
        assert_eq!(
            french_commentary("", "Le New York n'a plus de temps mort."),
            "New York n'a plus de temps mort."
        );
        assert_eq!(
            french_commentary("", "Le Miami de 2012."),
            "Le Miami de 2012."
        );
    }

    #[test]
    fn explicite_la_faute_le_lancer_et_la_distance_seulement_dans_le_jeu() {
        for (en, expected) in [
            (
                "shot clock turnover ",
                "They lose possession because the shot clock has expired.",
            ),
            ("No shot clock violation.", "No shot clock violation."),
            ("Shot clock turnover?", "Shot clock turnover?"),
            (
                "Green defensive rebound",
                "Green grabs the defensive rebound.",
            ),
            ("Team defensive rebound", "Team defensive rebound"),
            (
                "Smart out of bounds lost ball turnover",
                "Smart loses the ball out of bounds.",
            ),
            (
                "Green out of bounds bad pass turnover",
                "Green throws a bad pass out of bounds.",
            ),
            (
                "Jalen Williams misses free throw 2 of 2.",
                "Jalen Williams misses the second of two free throws.",
            ),
            (
                "He misses free throw 1 of 1",
                "He misses the only free throw",
            ),
            ("Green loose ball foul", "Green commits a loose ball foul"),
            ("Smart offensive foul.", "Smart commits an offensive foul."),
            (
                "He misses an 11-foot step back jumpshot.",
                "He misses a step back jumpshot from 3.4 meters.",
            ),
            (
                "James makes 1-foot dunk",
                "James makes a dunk from 30 centimeters",
            ),
            ("No shooting foul.", "No shooting foul."),
            ("He is 1 of 2 from the line.", "He is 1 of 2 from the line."),
            (
                "A 6-foot guard takes a shot.",
                "A 6-foot guard takes a shot.",
            ),
            ("A shooting foul on Fox.", "A shooting foul on Fox."),
        ] {
            assert_eq!(
                english_commentary(en, &["Green".into(), "Smart".into()]),
                expected
            );
        }
    }

    #[test]
    fn accords_du_commentaire_et_sens_du_contexte() {
        for (en, raw, expected) in [
            ("A foul.", "Un faute.", "Une faute."),
            (
                "And that's a flagrant one on Green.",
                "Et voilà une faute flagrante de type 1 sur Green.",
                "Et voilà une faute flagrante de type 1 contre Green.",
            ),
            (
                "He committed a flagrant one on Green.",
                "Il a commis une faute flagrante de type 1 sur Green.",
                "Il a commis une faute flagrante de type 1 sur Green.",
            ),
            (
                "Flagrant two on Green for his contact on Brown.",
                "Green, faute flagrante de type 2 sur Brown.",
                "Green, faute flagrante de type 2 sur Brown.",
            ),
            (
                "In the last 30 seconds.",
                "Une faute en l'espace de 30 dernières secondes.",
                "Une faute dans les 30 dernières secondes.",
            ),
            (
                "Four of their last six games.",
                "Quatre de leurs derniers 6 matchs.",
                "Quatre de leurs 6 derniers matchs.",
            ),
            (
                "Two misses in the last ten seconds.",
                "Deux ratés dans les dernières 10 secondes.",
                "Deux ratés dans les 10 dernières secondes.",
            ),
            (
                "He is just 3 for 10.",
                "Il n’est que 3 sur 10.",
                "Il n’est qu’à 3 sur 10.",
            ),
            (
                "The shot was still in his hand.",
                "Le tir était encore dans sa main.",
                "Le ballon était encore dans sa main.",
            ),
            (
                "He’s been unstoppable.",
                "Il est été irrésistible.",
                "Il a été irrésistible.",
            ),
            (
                "They’ve been great.",
                "Ils sont été forts.",
                "Ils ont été forts.",
            ),
            (
                "A tough call.",
                "C'est un un coup de sifflet sévère.",
                "C'est un coup de sifflet sévère.",
            ),
            (
                "One on one.",
                "Il joue un un contre un.",
                "Il joue un un contre un.",
            ),
            (
                "No good. Gordon grabs it.",
                "c’est raté. Gordon la prend.",
                "C’est raté. Gordon la prend.",
            ),
            (
                "And the foul!",
                "Et c’est un faute !",
                "Et c’est une faute !",
            ),
            ("The no-look pass", "Le passe aveugle", "La passe aveugle"),
            ("He passes it", "Il le passe à White", "Il le passe à White"),
            (
                "He passes it without looking",
                "Il le passe sans regarder",
                "Il le passe sans regarder",
            ),
            (
                "A travel on Brown",
                "Un marcher de sur Brown",
                "Un marcher de Brown",
            ),
            (
                "That's a travel on Green.",
                "C'est un un marcher de sur Green.",
                "C'est un marcher de Green.",
            ),
            (
                "8:08 remaining",
                "Il est 8h08",
                "Il reste 8 minutes et 8 secondes",
            ),
        ] {
            assert_eq!(french_commentary(en, raw), expected);
        }
        assert!(basketball_terms("The whistle and the foul were reviewed.").is_empty());
        assert!(basketball_terms("They are trailing by two.").is_empty());
        assert_eq!(
            basketball_terms("Fox with a no-look pass!")[0].1,
            "fait une passe aveugle"
        );
    }

    #[test]
    fn reactions_apres_un_tir() {
        let tir = "White pulls up from downtown.";
        assert_eq!(shot_reaction("Got it!", tir), Some("Et ça rentre !"));
        assert_eq!(shot_reaction("No good.", tir), Some("C'est raté !"));
        assert_eq!(
            shot_reaction("No good!", "Fox from way downtown at the horn!"),
            Some("C'est raté !")
        );
        assert_eq!(
            shot_reaction("No good!", "The ball was dead at the horn!"),
            None
        );
        assert!(basketball_terms("He was straight up honest.").is_empty());
        assert!(basketball_terms("A tough call for the front office.").is_empty());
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
            (
                "Way up to get that one.",
                "très haut pour récupérer le ballon",
            ),
            (
                "She jumps way up to grab the rebound.",
                "très haut pour prendre le rebond",
            ),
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
                "They called a flagrant two on Green.",
                "faute flagrante de type 2 contre",
            ),
            (
                "He committed a flagrant one on Green.",
                "faute flagrante de type 1",
            ),
            (
                "White pulls up from downtown.",
                "s’arrête et dégaine à trois points",
            ),
            ("He is two for seven from the floor.", "aux tirs"),
            ("They shoot 39.5 percent from the field.", "aux tirs"),
            ("In the middle of a 9-0 run.", "série de 9-0"),
            ("A 17 to 5 run.", "série de 17-5"),
            ("A twelve to two run.", "série de 12-2"),
            ("A 12-to-2 run.", "série de 12-2"),
            ("A twenty-one to four run.", "série de 21-4"),
            ("He throws it down with two hands!", "dunke à deux mains"),
            ("Brown dunks with one hand!", "dunke à une main"),
            ("He already has 14 in this quarter.", "dans ce quart-temps"),
            (
                "He finishes with his right hand over the top.",
                "conclut main droite par-dessus la défense",
            ),
            (
                "He pops to the top of the key.",
                "s’écarte en tête de raquette",
            ),
            ("He finds White trailing.", "en deuxième vague"),
            ("A no-look pass.", "passe aveugle"),
            ("Nothing but net!", "ficelle"),
            ("A travel on Green.", "un marcher de"),
            ("Brown brings the ball up the court.", "remonte le ballon"),
            ("Gordon with the rebound.", "prend le rebond"),
            (
                "The Nuggets need a stop here!",
                "doivent réussir un stop défensif",
            ),
            (
                "The Spurs have a foul to give.",
                "peuvent encore faire faute sans donner de lancers francs",
            ),
            (
                "San Antonio has a foul to give.",
                "peut encore faire faute sans donner de lancers francs",
            ),
            (
                "Castle hits him in stride.",
                "lui donne le ballon dans la course",
            ),
            ("He splits the pair.", "réussit un lancer franc sur deux"),
            ("Brown cuts backdoor.", "coupe dans le dos de la défense"),
            ("Holiday jumps the passing lane.", "coupe la ligne de passe"),
        ] {
            let terms = basketball_terms(en);
            assert_eq!(terms.len(), 1, "{en}: {terms:?}");
            assert_eq!(terms[0].1, expected, "{en}");
        }
        for en in [
            "He's in the fast lane.",
            "Back on the road.",
            "He gets up from the floor.",
            "A 21-4 record.",
            "He traveled with his family.",
            "No good reason to miss that shot.",
            "We need a stop at the store.",
            "We return at the four-minute mark.",
            "They have two challenges left in the quarter.",
            "It was off target.",
            "I got it right this time.",
            "A grand slam in tennis.",
            "They worked their way up to get it.",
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
