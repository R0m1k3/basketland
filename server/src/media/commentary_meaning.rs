//! Contradictions repérables sans imposer une traduction mot à mot.
//! Ne pas deviner un résultat non exprimé ou arbitrer entre deux actions.

use super::roster_names::fold_name;
use crate::js::jsre;

/// Une seule des deux possibilités doit être explicite de chaque côté.
fn opposite((a, b): (bool, bool), (x, y): (bool, bool)) -> bool {
    a != b && x != y && a != x
}

// Ne pas prendre les initiales d'un joueur (« T.J. McConnell ») pour
// la fin de la phrase. Un autre point, même après le nom, reste une limite.
pub(super) fn sentence_break(text: &str) -> bool {
    let stop = jsre!(r"[.!?]\s+\p{L}");
    stop.is_match(text)
        && stop.is_match(&jsre!(r"\b([a-z])\. ?([a-z])\. ").replace_all(text, "$1$2 "))
}

// Exiger les deux identités complètes de part et d'autre. Une reformulation
// qui commence par le passeur ou par l'équipe menée reste libre.
fn exchanged(a: &str, b: &str, x: &str, y: &str) -> bool {
    let (a, b) = (fold_name(a), fold_name(b));
    a.len() >= 2 && b.len() >= 2 && a != b && a == fold_name(y) && b == fold_name(x)
}

fn leader_exchanged(en: &str, fr: &str) -> bool {
    let Some(src) = jsre!(
        r"^(?:the )?(.+?) (?:leads?|is leading|are leading) (?:the )?(.+?),? [0-9]{1,3}\s*(?:to|[-–—])\s*[0-9]{1,3}[.! ]*$"
    ).captures(en) else {
        return false;
    };
    // « Denver mène 89 à 86 face à Boston » ou « Denver mène Boston 89-86 ».
    let Some(dst) = jsre!(
        r"^(.+?) mène(?:nt)? (?:(.+?),? )?[0-9]{1,3}\s*(?:à|[-–—])\s*[0-9]{1,3}(?: (?:face (?:à|aux?)|contre|devant) (.+?))?[.! ]*$"
    ).captures(fr) else {
        return false;
    };
    let other = match (dst.get(2), dst.get(3)) {
        (Some(t), None) | (None, Some(t)) => t.as_str(),
        _ => return false,
    };
    fn team(s: &str) -> &str {
        ["les ", "le ", "la ", "l’", "l'"]
            .into_iter()
            .find_map(|article| s.strip_prefix(article))
            .unwrap_or(s)
    }
    exchanged(&src[1], &src[2], team(&dst[1]), team(other))
}

fn assist_exchanged(en: &str, fr: &str) -> bool {
    let Some(src) = jsre!(
        r"^(.+?) (?:scores|scored|makes (?:the|a) (?:basket|shot|three|layup|dunk)) (?:off|on) (?:a|an|the) (?:pass|assist) (?:from|by) (.+?)[.! ]*$"
    ).captures(en) else {
        return false;
    };
    let Some(dst) = jsre!(
        r"^(.+?) (?:marque|a marqué|inscrit un panier|inscrit le panier) sur (?:une|la) passe (?:décisive )?(?:de |d['’])(.+?)[.! ]*$"
    ).captures(fr) else {
        return false;
    };
    exchanged(&src[1], &src[2], &dst[1], &dst[2])
}

fn lead_reversed(en: &str, fr: &str) -> bool {
    // Changer le sujet inverse légitimement le sens. « Boston trails by
    // four » peut se dire « Denver mène de quatre points ».
    fn subject(s: &str) -> &str {
        s.split_whitespace()
            .find(|p| !matches!(*p, "the" | "le" | "la" | "les"))
            .unwrap_or_default()
    }
    let (a, b) = (subject(en), subject(fr));
    if a != b && !matches!((a, b), ("they", "ils" | "elles") | ("we", "on" | "nous")) {
        return false;
    }
    opposite(
        (
            jsre!(r"\b(?:leads?|up) by\b").is_match(en),
            jsre!(r"\b(?:trails?|down) by\b").is_match(en),
        ),
        (
            jsre!(r"\b(?:mène(?:nt)?|points? d['’]avance|devant)\b").is_match(fr),
            jsre!(r"\b(?:mené(?:e)?s?|points? de retard|derrière)(?:[^\p{L}]|$)").is_match(fr),
        ),
    )
}

/// Même joueur cité comme auteur ou victime. Le simple « on » est
/// ambigu, sauf dans une décision explicite de l'arbitre.
fn foul_reversed(en: &str, fr: &str) -> bool {
    let direct = jsre!(
        r"([\p{L}’'.-]+) (draws|commits|picks up|is called for) (?:a|an|the) (?:\w+ )?foul\b"
    )
    .captures(en);
    let decision = jsre!(r"^(?:that['’]s|that is|it['’]s|it is|(?:the )?(?:referee|ref|official)s? called) (?:a|an) (?:technical |personal |offensive |shooting |defensive )?foul on ([\p{L}’'-]+)")
        .captures(en);
    let (player, victim) = if let Some(ref c) = direct {
        (&c[1], &c[2] == "draws")
    } else if let Some(ref c) = decision {
        (&c[1], false)
    } else {
        return false;
    };
    let mut against = false;
    let mut drawn = false;
    if let Some(c) =
        jsre!(r"([\p{L}’'.-]+) (commet|provoque|obtient|subit|fait) (?:une|la) faute\b")
            .captures(fr)
    {
        if &c[1] == player {
            drawn = matches!(&c[2], "provoque" | "obtient" | "subit");
            against = !drawn;
        }
    }
    if let Some(c) = jsre!(r"\bfaute (?:technique |personnelle |offensive )?(de |d['’]|commise par |sur |subie par |contre )([\p{L}’'-]+)(?: sur ([\p{L}’'-]+))?").captures(fr) {
        if &c[2] == player {
            let on = matches!(&c[1], "sur " | "subie par ");
            drawn |= on;
            against |= !on;
        }
        drawn |= c.get(3).is_some_and(|p| p.as_str() == player);
    }
    opposite((victim, !victim), (drawn, against))
}

// Un commentaire peut annoncer le bilan à rebours. Comparer les résultats
// par rang de lancer, seulement si les deux rangs et les deux actions sont
// donnés explicitement dans chaque langue.
fn pair_reversed(en: &str, fr: &str) -> bool {
    if !en.contains("first") || !en.contains("second") {
        return false;
    }
    let mut source = [None; 2];
    for c in jsre!(r"\b(missed|misses|makes|made|hits|sinks) (?:the|his|her) (first|second)\b")
        .captures_iter(en)
    {
        let rank = usize::from(&c[2] == "second");
        if source[rank].replace(!c[1].starts_with("miss")).is_some() {
            return false;
        }
    }
    if source.contains(&None) || source[0] == source[1] {
        return false;
    }
    let mut target = [None; 2];
    for c in jsre!(r"\b(raté|rate|manqué|manque|marqué|marque|réussi|réussit|converti|convertit) (?:le|son) (premier|second|deuxième)\b")
        .captures_iter(fr)
    {
        let rank = usize::from(&c[2] != "premier");
        let hit = !matches!(&c[1], "raté" | "rate" | "manqué" | "manque");
        if target[rank].replace(hit).is_some() {
            return false;
        }
    }
    source[0] == target[1] && source[1] == target[0]
}

fn time_reversed(en: &str, fr: &str) -> bool {
    if !en.contains("minute") && !en.contains("second") {
        return false;
    }
    // Deux bornes peuvent être simultanément vraies, par exemple entre
    // une et deux minutes. Ne comparer qu'une seule borne par langue.
    let mut limits = jsre!(r"\b(under|less than|over|more than) (?:[a-z0-9-]+ )?([a-z0-9.]+) (minutes?|seconds?) (?:left|remaining|to go|to play)\b").captures_iter(en);
    let mut bornes = jsre!(r"\b(moins|plus) (?:de |d['’])[a-zà-ÿ0-9,-]+ (minutes?|secondes?)\b")
        .captures_iter(fr);
    if let (Some(a), Some(b)) = (limits.next(), bornes.next()) {
        return limits.next().is_none()
            && bornes.next().is_none()
            && a[3].starts_with('m') == b[2].starts_with('m')
            && matches!(&a[1], "under" | "less than") != (&b[1] == "moins");
    }
    false
}

// Une deuxième faute personnelle n'est ni une technique ni une expulsion.
// Demander une nouvelle traduction quand le modèle ajoute une sanction.
// Écarter les idiomes d'exclusion (« he got tossed », « he's gone »)
// et les annonces où l'arbitre emploie la lettre T.
fn added_penalty(en: &str, fr: &str) -> bool {
    let technical = fr.contains("faute technique") || fr.contains("fautes techniques");
    let ejection = fr.contains("expuls") || fr.contains("disqualifi")
        || jsre!(r"\bexclu(?:e|s|es|t|re|sion)? (?:du match|de la rencontre|pour (?:sa |ses |une )?faute)").is_match(fr);
    if !(technical || ejection)
        || !jsre!(r"\b(?:fouls?|fouled|called for|whistled for|picks? up (?:his|her))\b")
            .is_match(en)
        || jsre!(r"\b(?:tech(?:nical)?s?|t|tee|teed|ts|class [ab])\b").is_match(en)
    {
        return false;
    }
    if technical {
        return true;
    }
    !jsre!(r"\b(?:eject\w*|disqualif\w*|flagrant|dq|toss\w*|out|gone|done|thrown|off|showers?|limit|sixth|6th|last|final)\b")
        .is_match(en)
}

/// Les deux textes sont en minuscules. N'intervenir sur les oppositions
/// que quand les unités sont claires, sans hypothèse ni double négation.
pub(super) fn contradicted(en: &str, fr: &str) -> bool {
    if jsre!(r"\b(?:if|unless|never|would|could|but|instead|before|after that)\b").is_match(en)
        || sentence_break(en)
        || jsre!(r"\b(?:jamais|pas|sans|ni|mais|aucune?)\b").is_match(fr)
    {
        return false;
    }
    if jsre!(r"\b(?:basket|shot) (?:won.t|doesn.t|will not|does not) count\b").is_match(en) {
        return jsre!(r"\b(?:panier|tir) (?:est )?(?:accordé|validé)(?:[^\p{L}]|$)").is_match(fr)
            && !jsre!(r"\b(?:refusé|annulé|invalidé)(?:[^\p{L}]|$)").is_match(fr);
    }
    if jsre!(r"^(?:and )?not a single (?:field goal|basket|made shot)\b").is_match(en)
        && jsre!(r"\bun seul (?:panier|tir réussi)\b").is_match(fr)
        && !jsre!(r"\b(?:ni|ne|non|zéro|0)\b|\bn['’]").is_match(fr)
    {
        return true;
    }
    if jsre!(r"\b(?:not|doesn.t|didn.t|isn.t|don.t|won.t)\b").is_match(en) {
        return false;
    }
    if added_penalty(en, fr) {
        return true;
    }
    if (en.contains(" by ") && lead_reversed(en, fr))
        || (en.contains(" lead") && leader_exchanged(en, fr))
        || (fr.contains(" passe ") && assist_exchanged(en, fr))
    {
        return true;
    }
    if pair_reversed(en, fr) || time_reversed(en, fr) {
        return true;
    }
    if jsre!(r"(?:^|,\s*)no free[ -]throws?(?: here| on (?:that|this) play)?[.!,… ]*$").is_match(en)
        && jsre!(r"\b(?:un|deux|trois|[1-3]) lancers? francs?\b").is_match(fr)
        && !jsre!(r"\b(?:ni|ne|non|zéro|sur|0)\b|\bn['’]").is_match(fr)
    {
        return true;
    }
    // Une interception et une perte décrivent la même possession depuis
    // deux points de vue. Ne trancher que si le joueur est identique.
    if en.contains("steal") {
        if let (Some(src), Some(dst)) = (
            jsre!(r"^([\p{L}’'. -]+?),? with (?:a|the) steal[.!]*$").captures(en),
            jsre!(r"^([\p{L}’'. -]+?) (?:perd|a perdu) (?:le ballon|la balle)[.!]*$").captures(fr),
        ) {
            if src[1] == dst[1] {
                return true;
            }
        }
    }
    if en.matches("foul").count() == 1 {
        if foul_reversed(en, fr) {
            return true;
        }
        // Avec un auteur explicite (« fouled by Brown »), le français
        // peut légitimement reprendre cet auteur comme sujet.
        if jsre!(r"\b(?:is|gets|was|got) fouled\b").is_match(en)
            && !jsre!(r"\bfouled (?:by|out)\b").is_match(en)
            && jsre!(
                r"\b(?:est fauti(?:f|ve)|(?:il|elle) (?:a commis|commet|fait) (?:une|la) faute)\b"
            )
            .is_match(fr)
        {
            return true;
        }
    }
    if jsre!(r"\b(?:rebound down by|(?:takes|grabs|gets) the rebound)\b").is_match(en)
        && jsre!(r"\b(?:rate|manque|perd) le rebond\b").is_match(fr)
        && en.matches("rebound").count() == 1
    {
        return true;
    }
    if en.contains("rebound")
        && opposite(
            (
                en.contains("offensive rebound"),
                en.contains("defensive rebound"),
            ),
            (
                jsre!(r"\brebonds? offensifs?\b").is_match(fr),
                jsre!(r"\brebonds? défensifs?\b").is_match(fr),
            ),
        )
    {
        return true;
    }
    if (en.contains("call") || en.contains("ruling") || en.contains("decision")) && opposite(
        (jsre!(r"\b(?:call|ruling|decision) (?:on the (?:floor|court) )?(?:(?:is|was) )?(?:stands|upheld|confirmed)\b").is_match(en),
         jsre!(r"\b(?:call|ruling|decision) (?:on the (?:floor|court) )?(?:is|was) (?:overturned|reversed)\b").is_match(en)),
        (jsre!(r"\b(?:maintenue|confirmée)\b").is_match(fr),
         jsre!(r"\b(?:annulée|inversée|renversée)\b").is_match(fr)),
    ) {
        return true;
    }
    (jsre!(r"\b(?:minutes?|seconds?) (?:gone|elapsed|played)\b").is_match(en)
        && !jsre!(r"\b(?:remaining|left|to go)\b").is_match(en)
        && fr.contains("il reste "))
        || (jsre!(r"\b(?:no time[ -]?outs? left|out of time[ -]?outs?)\b").is_match(en)
            && jsre!(r"\bil reste (?:un|deux|trois|[1-9]) temps morts?\b").is_match(fr))
        || (jsre!(r"\b(?:beat|beats) the (?:buzzer|horn)\b").is_match(en)
            && jsre!(r"\baprès (?:le buzzer|la sirène)\b").is_match(fr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ne_pas_inventer_une_sanction_disciplinaire() {
        for (en, fr) in [
            (
                "she gets called for her second",
                "elle écope de sa deuxième faute technique",
            ),
            (
                "brown picks up his first",
                "brown est expulsé pour sa première faute",
            ),
            ("the foul is on green", "green est disqualifié"),
            (
                "whistled for a reach",
                "exclue du match pour une faute de main",
            ),
            ("foul number three", "trois fautes techniques"),
        ] {
            assert!(contradicted(en, fr), "{en} → {fr}");
        }
        for (en, fr) in [
            (
                "she gets called for her second",
                "elle commet sa deuxième faute",
            ),
            ("he is ejected for the foul", "il est expulsé pour sa faute"),
            ("a double technical foul", "une double faute technique"),
            (
                "a foul then he gets a t",
                "une faute puis une faute technique",
            ),
            (
                "green is teed up for that foul",
                "green écope d’une faute technique",
            ),
            ("he is gone after that foul", "il est exclu du match"),
            ("her last foul", "elle est exclue pour sa faute"),
            (
                "this foul gets him tossed",
                "il est expulsé pour cette faute",
            ),
            ("he fouled out", "il est exclu pour fautes"),
            ("he's out after the foul", "il est expulsé"),
            ("he picks up his dribble", "il arrête son dribble"),
            (
                "if he fouls him again",
                "s’il refait faute il risque une expulsion",
            ),
            (
                "that's a foul",
                "une faute qui n’exclut pas les autres possibilités",
            ),
        ] {
            assert!(!contradicted(en, fr), "{en} → {fr}");
        }
    }

    #[test]
    fn les_deux_equipes_ne_peuvent_pas_mener_au_meme_instant() {
        let en = "golden state leads new york 105-101.";
        for fr in [
            "new york mène 105 à 101 face à golden state.",
            "new york mène golden state 105–101.",
        ] {
            assert!(contradicted(en, fr), "{fr}");
        }
        for fr in [
            "golden state mène new york 105-101.",
            "face à new york, golden state mène 105 à 101.",
            "new york est mené 105 à 101 par golden state.",
            "les warriors mènent les knicks 105 à 101.",
        ] {
            assert!(!contradicted(en, fr), "{fr}");
        }
        assert!(contradicted(
            "the celtics lead the nuggets 20 to 14.",
            "les nuggets mènent 20 à 14 face aux celtics."
        ));
    }

    #[test]
    fn distinguer_auteur_du_panier_et_passeur() {
        let en = "jayson tatum scores off a pass from jrue holiday.";
        assert!(contradicted(
            en,
            "jrue holiday marque sur une passe de jayson tatum."
        ));
        for fr in [
            "jayson tatum marque sur une passe de jrue holiday.",
            "jrue holiday fait la passe pour le panier de jayson tatum.",
            "sur une passe de jrue holiday, jayson tatum marque.",
            "tatum marque sur une passe de holiday.",
        ] {
            assert!(!contradicted(en, fr), "{fr}");
        }
        assert!(contradicted(
            "t.j. mcconnell scores on an assist by obi toppin.",
            "obi toppin a marqué sur la passe décisive de t.j. mcconnell."
        ));
        assert!(contradicted(
            "isaiah joe scores off a pass from shai gilgeous-alexander.",
            "shai gilgeous-alexander marque sur une passe d’isaiah joe."
        ));
    }

    #[test]
    fn les_initiales_ne_separent_pas_les_actions() {
        assert!(!sentence_break("t.j. mcconnell makes the shot."));
        assert!(!sentence_break("c. j. mccollum misses the shot."));
        assert!(sentence_break("pass to t.j. mcconnell. he shoots."));
        assert!(sentence_break("good! but it is late."));
        assert!(sentence_break("a miss. t.j. mcconnell scores."));
    }

    #[test]
    fn ne_pas_inverser_une_decision() {
        for (en, fr) in [
            ("she is fouled.", "elle est fautive."),
            ("he gets fouled.", "il commet une faute."),
            ("rebound down by hart.", "hart rate le rebond."),
            ("they trail by three.", "ils ont trois points d’avance."),
            ("orlando is down by 14.", "orlando mène de 14 points."),
            (
                "the lakers lead by four.",
                "les lakers sont menés de quatre points.",
            ),
            ("tatum draws a foul.", "tatum commet une faute."),
            (
                "the officials called a foul on hart.",
                "les arbitres ont sifflé une faute sur hart.",
            ),
            ("white commits a foul on hart.", "faute de hart sur white."),
            (
                "it’s a technical foul on brown.",
                "faute technique subie par brown.",
            ),
            ("the call is overturned.", "la décision est confirmée."),
            (
                "after review the ruling stands.",
                "la décision est annulée.",
            ),
            ("the shot won't count.", "le panier est accordé."),
            ("the basket does not count.", "le panier est validé."),
            (
                "two minutes gone in the second.",
                "il reste deux minutes dans le deuxième.",
            ),
            (
                "they have no timeouts left.",
                "il reste un temps mort à boston.",
            ),
            ("he beats the buzzer.", "le tir part après la sirène."),
            ("six defensive rebounds.", "six rebonds offensifs."),
            (
                "she makes the first, misses the second.",
                "elle réussit le second et rate le premier.",
            ),
            (
                "just under two minutes left.",
                "il reste un peu plus de deux minutes.",
            ),
            (
                "more than a second remaining.",
                "il reste moins d’une seconde.",
            ),
            (
                "no free throws on this play.",
                "deux lancers francs à tirer.",
            ),
            (
                "not a single basket in four minutes.",
                "un seul panier en quatre minutes.",
            ),
            ("josh hart with a steal!", "josh hart perd la balle."),
        ] {
            assert!(contradicted(en, fr), "{en} → {fr}");
        }
    }

    #[test]
    fn accepter_un_changement_de_sujet_et_les_phrases_ambigues() {
        for (en, fr) in [
            ("she is fouled by brown.", "brown est fautive."),
            ("he is fouled.", "il subit une faute."),
            ("he gets fouled out.", "il commet la faute de trop."),
            (
                "he misses a rebound but gets the rebound.",
                "il rate le rebond puis se reprend.",
            ),
            ("orlando is down by 14.", "denver mène de 14 points."),
            ("they trail by three.", "boston mène de trois points."),
            ("he came down by the bench.", "il passe devant le banc."),
            (
                "the lakers are up by four.",
                "les lakers ont quatre points d’avance.",
            ),
            (
                "the lakers are not down by four.",
                "les lakers mènent de quatre points.",
            ),
            ("white commits a foul on hart.", "faute de white sur hart."),
            (
                "the officials called a foul on hart.",
                "les arbitres ont sifflé une faute contre hart.",
            ),
            ("hart draws a foul on white.", "faute de white sur hart."),
            ("white gets fouled by hart.", "faute de hart sur white."),
            (
                "brown draws a foul and commits a foul.",
                "brown commet aussi une faute.",
            ),
            (
                "the call is overturned.",
                "la décision n’est pas confirmée.",
            ),
            ("the call is overturned.", "l'arbitre change d'avis."),
            ("the call stands.", "la décision est maintenue."),
            (
                "four defensive rebounds, two offensive rebounds.",
                "deux rebonds offensifs, quatre défensifs.",
            ),
            (
                "two minutes gone, ten minutes left.",
                "il reste dix minutes après deux minutes de jeu.",
            ),
            (
                "she misses the first, makes the second.",
                "elle a réussi le deuxième après avoir raté le premier.",
            ),
            (
                "he makes the first, misses the second.",
                "il rate le second et réussit le premier.",
            ),
            (
                "he misses the first and misses the second.",
                "il manque les deux.",
            ),
            ("less than a minute to go.", "il reste moins d'une minute."),
            ("over a minute to go.", "il reste plus d’une minute."),
            (
                "over a minute to go.",
                "ils ont moins de deux secondes pour tirer.",
            ),
            ("no free throws.", "pas un seul lancer franc."),
            (
                "he made no free throws.",
                "il est à zéro sur deux lancers francs.",
            ),
            (
                "not a single field goal.",
                "pas un seul panier dans le jeu.",
            ),
            ("bridges with a steal.", "hart perd le ballon."),
            ("butler with the steal.", "interception de butler."),
        ] {
            assert!(!contradicted(en, fr), "{en} → {fr}");
        }
    }
}
