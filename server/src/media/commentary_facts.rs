//! Contrôler les faits chiffrés avant d'accepter une traduction. Le chrono
//! est déjà désambiguïsé par le même traitement que celui du prompt.
//! On compare des valeurs entières ou décimales, jamais des sous-chaînes
//! (« 12 » dans « 112 », ou « 2 » dans « 2,4 »).

use super::commentary_clock;
use super::roster_names::fold_name;
use crate::js::jsre;
use regex::Regex;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, PartialEq, Clone, Copy)]
enum Unit {
    Points,
    Rebounds,
    Assists,
    Turnovers,
    Blocks,
    Steals,
    Fouls,
    FreeThrows,
    Percent,
    Minutes,
    Seconds,
    Hands,
    Timeouts,
    Wins,
    Losses,
}

fn unit(after: &str) -> Option<Unit> {
    use Unit::*;
    // « Two more assists » porte toujours sur deux passes.
    let after = after.strip_prefix(" more ").unwrap_or(after);
    if jsre!(r"^[- ]point (?:lead|advantage|deficit|game|margin|run|swing)\b").is_match(after) {
        return Some(Points);
    }
    static UNITS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?ix)^\s*(%|(?:points?|pts?|rebounds?|rebonds?|boards?|assists?|dimes?|
            passes?\s+décisives?|turnovers?|pertes?\s+de\s+balle|ballons?\s+perdus?|
            blocks?|contres?|steals?|interceptions?|fouls?|fautes?|per\s*cent|pour\s+cent|
            free[\s-]+throws?|lancers?(?:\s+francs?)?|
            time[ \s-]?outs?|temps\s+morts?|
            wins?|loss(?:es)?|victoires?|défaites?|
            minutes?|min|seconds?|secondes?|sec|s|hands?|mains?)\b)",
        )
        .unwrap()
    });
    let capture = UNITS.captures(after)?;
    let first = capture[1].split_whitespace().next()?;
    Some(match first {
        "point" | "points" | "pt" | "pts" => Points,
        "rebound" | "rebounds" | "rebond" | "rebonds" | "board" | "boards" => Rebounds,
        "assist" | "assists" | "dime" | "dimes" | "passe" | "passes" => Assists,
        "turnover" | "turnovers" | "perte" | "pertes" | "ballon" | "ballons" => Turnovers,
        "block" | "blocks" | "contre" | "contres" => Blocks,
        "steal" | "steals" | "interception" | "interceptions" => Steals,
        "foul" | "fouls" | "faute" | "fautes" => Fouls,
        "free" | "free-throw" | "free-throws" | "lancer" | "lancers" => FreeThrows,
        "%" | "percent" | "per" | "pour" => Percent,
        "minute" | "minutes" | "min" => Minutes,
        "second" | "seconds" | "seconde" | "secondes" | "sec" | "s" => Seconds,
        "hand" | "hands" | "main" | "mains" => Hands,
        "timeout" | "timeouts" | "time-out" | "time-outs" | "time" | "temps" => Timeouts,
        "win" | "wins" | "victoire" | "victoires" => Wins,
        "loss" | "losses" | "défaite" | "défaites" => Losses,
        _ => return None,
    })
}

// Les modèles écrivent souvent les petits nombres en lettres. Transformer
// seulement pour le contrôle, sans toucher au texte dit ni aux sous-titres.
fn french_digits(fr: &str) -> String {
    static NUM: LazyLock<Regex> = LazyLock::new(|| {
        let small = "dix[ -](?:sept|huit|neuf)|seize|quinze|quatorze|treize|douze|onze|dix|neuf|huit|sept|six|cinq|quatre|trois|deux|une?";
        let tens = "quatre[ -]vingts?|soixante|cinquante|quarante|trente|vingt";
        let part = format!("(?:(?:{tens})(?:[ -](?:et[ -])?(?:{small}))?|{small})");
        Regex::new(&format!(r"\b(?:cent(?:[ -]{part})?|{part}|zéro)\b")).unwrap()
    });
    let fr = fr.replace("pour cent", "%").replace("pour-cent", "%");
    let fr = NUM.replace_all(&fr, |c: &regex::Captures| {
        let mut sum = 0;
        let mut words = c[0].split([' ', '-']).peekable();
        while let Some(word) = words.next() {
            sum += match word {
                "cent" => 100,
                "soixante" => 60,
                "cinquante" => 50,
                "quarante" => 40,
                "trente" => 30,
                "quatre" if matches!(words.peek(), Some(&"vingt" | &"vingts")) => {
                    words.next();
                    80
                }
                "vingt" | "vingts" => 20,
                "une" => 1,
                _ => "zéro un deux trois quatre cinq six sept huit neuf dix onze douze treize quatorze quinze seize"
                    .split_whitespace().position(|v| v == word).unwrap_or(0),
            };
        }
        sum.to_string()
    }).replace(" virgule ", ".");
    // « Il reste une seconde huit ». N'absorber le chiffre suivant que
    // dans un décompte, jamais dans « deux secondes, trois lancers ».
    let fr = jsre!(r"\b([0-9]{1,2}) secondes? ([0-9])(?: dixièmes?(?: de seconde)?)?($|[.!?,…]| (?:de |au |sur |pour |avant |restante|à ))")
        .replace_all(&fr, "$1.$2 seconde$3");
    // Au buzzer, « 0.6 seconds » se dit aussi « six dixièmes de seconde ».
    let fr = jsre!(r"\b([1-9]) dixièmes? de seconde\b").replace_all(&fr, "0.$1 seconde");
    // Un numéro de match de play-offs peut être rendu par un ordinal.
    jsre!(r"\b(premier|deuxième|second|troisième|quatrième|cinquième|sixième|septième|[1-7](?:er|e|ème)) match\b")
        .replace_all(&fr, |c: &regex::Captures| format!("{} match", ordinal(&c[1])))
        .into_owned()
}

/// Quand la réplique ne contient que des nombres, « un » et « une »
/// ne sont pas des articles. Ne rien réécrire dans la phrase à lire.
pub(super) fn counting(fr: &str) -> bool {
    let digits = french_digits(&fr.to_lowercase());
    digits.chars().any(|c| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_whitespace() || ",.?!…".contains(c))
}

#[derive(Debug)]
struct Number {
    value: String,
    unit: Option<Unit>,
    start: usize,
    end: usize,
}

// Une phrase peut donner à la fois l'adresse globale et celle à trois
// points. Rattacher chaque pourcentage à sa zone seulement si explicite.
#[derive(PartialEq)]
enum Shot {
    Field,
    Three,
    FreeThrow,
}

fn percentage_kind(text: &str, n: &Number) -> Option<Shot> {
    let tail = text[n.end..].trim_start();
    let tail = ["%", "percent", "per cent"]
        .iter()
        .find_map(|prefix| tail.strip_prefix(prefix))?
        .trim_start();
    if jsre!(
        r"^(?:from (?:deep|downtown|three|3)|(?:(?:au tir|aux tirs) )?(?:à 3 points|de loin))\b"
    )
    .is_match(tail)
    {
        Some(Shot::Three)
    } else if jsre!(r"^(?:from the (?:floor|field)|aux tirs|au tir|dans le jeu)\b").is_match(tail) {
        Some(Shot::Field)
    } else if jsre!(r"^(?:from the (?:free throw line|stripe|line)|aux lancers(?: francs)?)\b")
        .is_match(tail)
    {
        Some(Shot::FreeThrow)
    } else {
        None
    }
}

fn ordered_pair(source: &str, a: &Number, b: &Number) -> bool {
    let separator = source[a.end..b.start].trim();
    matches!(
        separator,
        "-" | "–" | "—" | "to" | "-to-" | "of" | "for" | "/"
    )
}

fn spoken_number(text: &str) -> Option<String> {
    if let Some(after) = text.strip_prefix("one hundred") {
        let rest = after.trim().strip_prefix("and ").unwrap_or(after.trim());
        return Some((100 + commentary_clock::number(rest)?).to_string());
    }
    Some(commentary_clock::number(text)?.to_string())
}

// Conserver la paire à la fois dans la consigne et dans le contrôle du
// résultat, que le transcripteur ait choisi « twelve to two » ou « 12-2 ».
pub(super) fn scoring_runs(en: &str) -> impl Iterator<Item = (regex::Match<'_>, u8, u8)> {
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        let n = r"(?:[0-9]{1,2}|(?:(?:twenty|thirty|forty|fifty)[ -])?[a-z]+)";
        Regex::new(&format!(
            r"(?i)\b(?:({n})(?:\s+to\s+|-to-)({n})|([0-9]{{1,2}})\s*[-–]\s*([0-9]{{1,2}}))\s+run\b"
        ))
        .unwrap()
    });
    let value = |s: &str| s.parse().ok().or_else(|| commentary_clock::number(s));
    RUN.captures_iter(en).filter_map(move |c| {
        let a = if c.get(1).is_some() { 1 } else { 3 };
        Some((c.get(0)?, value(&c[a])?, value(&c[a + 1])?))
    })
}

/// « Two point four seconds » est une durée, pas deux points suivis
/// de quatre secondes. Les scores et « three point shot » restent intacts.
fn decimals(text: &str) -> Cow<'_, str> {
    let normalized = jsre!(r"(^|[\s(])\.([0-9]+)\b").replace_all(text, "${1}0.$2");
    if !normalized.contains(" point ") {
        return normalized;
    }
    let re = jsre!(
        r"\b([0-9]+|(?:(?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)[ -])?[a-z]+) point (zero|oh|one|two|three|four|five|six|seven|eight|nine|[0-9])\b"
    );
    let result = re.replace_all(&normalized, |c: &regex::Captures| {
        let parse = |s: &str| s.parse::<u8>().ok().or_else(|| commentary_clock::number(s));
        match (parse(&c[1]), parse(&c[2])) {
            (Some(whole), Some(part)) => format!("{whole}.{part}"),
            _ => c[0].to_owned(),
        }
    });
    match result {
        Cow::Owned(s) => Cow::Owned(s),
        Cow::Borrowed(_) => normalized,
    }
}

fn numbers(text: &str, english: bool) -> Vec<Number> {
    static NUM: LazyLock<Regex> = LazyLock::new(|| {
        let words = r"(?:
            (?:twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety)
                (?:[\s-](?:one|two|three|four|five|six|seven|eight|nine))?|
            zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|
            fourteen|fifteen|sixteen|seventeen|eighteen|nineteen)";
        Regex::new(&format!(
            r"(?x)\b(?:[0-9]+(?:[.,][0-9]+)?|one\shundred(?:\s(?:and\s)?{words})?|{words})\b"
        ))
        .unwrap()
    });
    static SKIP: LazyLock<Regex> = LazyLock::new(|| {
        // Une taille se convertit en mètres. Un « 3-pointer » peut devenir
        // « tir derrière l'arc ». Une heure d'antenne peut s'écrire 20 h 30.
        Regex::new(r"^(?:[ -](?:feet|foot|footer|ft|inches|inch|pointers?|ball|point[- ](?:line|range|play|shot|attempt))\b|:\s*[0-9]|\s*(?:am|pm|[ap]\.m\.))").unwrap()
    });
    let all: Vec<_> = NUM
        .find_iter(text)
        .filter_map(|m| {
            let after = &text[m.end()..];
            let before = &text[..m.start()];
            if english
                && (SKIP.is_match(after)
                    || before
                        .trim_end()
                        .strip_suffix(':')
                        .is_some_and(|s| s.trim_end().ends_with(|c: char| c.is_ascii_digit()))
                    || m.as_str()
                        .split_once(',')
                        .is_some_and(|(_, digits)| digits.len() == 3))
            {
                return None;
            }
            let unit = unit(after);
            let value = if m.as_str().as_bytes()[0].is_ascii_digit() {
                let raw = m.as_str().replace(',', ".");
                let raw = raw.trim_start_matches('0');
                let raw = if raw.contains('.') {
                    raw.trim_end_matches('0').trim_end_matches('.')
                } else {
                    raw
                };
                if raw.is_empty() || raw.starts_with('.') {
                    format!("0{raw}")
                } else {
                    raw.to_owned()
                }
            } else {
                if !english {
                    return None;
                }
                spoken_number(m.as_str())?
            };
            Some(Number {
                value,
                unit,
                start: m.start(),
                end: m.end(),
            })
        })
        .collect();
    if !english {
        return all;
    }
    // « for three », « and one », « one of the best » sont des expressions.
    // Les nombres en lettres se contrôlent avec une unité ou par paire
    // (« five for eight », « one hundred and four to ninety-nine »).
    let mut keep: Vec<_> = all
        .iter()
        .map(|n| {
            n.unit.is_some()
                || text.as_bytes()[n.start].is_ascii_digit()
                || jsre!(r"\b(?:shot clock (?:is )?(?:at|down to|shows)|(?:leads?|trails?|up|down) by|lead is down to|game)\s+$")
                    .is_match(&text[..n.start])
                || (jsre!(r"^ times\b").is_match(&text[n.end..])
                    && jsre!(r"\b(?:lost the ball|turned (?:it|the ball) over)\b").is_match(&text[..n.start]))
                || jsre!(r"^\s+(?:left |remaining )?on the (?:shot|game) clock\b")
                    .is_match(&text[n.end..])
        })
        .collect();
    for (i, pair) in all.windows(2).enumerate() {
        // « Three of the last five games » devient aussi « sur les
        // cinq derniers matchs, trois… ». Conserver les deux valeurs,
        // avec l'ordre libre contrairement au bilan « three for five ».
        if ordered_pair(text, &pair[0], &pair[1])
            || matches!(
                text[pair[0].end..pair[1].start].trim(),
                "of the last" | "of their last" | "of his last" | "of her last"
            )
        {
            keep[i] = true;
            keep[i + 1] = true;
        }
    }
    all.into_iter()
        .zip(keep)
        .filter_map(|(n, keep)| keep.then_some(n))
        .collect()
}

/// Une valeur par joueur, directement attribuée dans les deux langues.
/// « James a 11 rebonds, Reaves en a 6 » peut se dire dans l'autre ordre.
/// En cas de pronom ou de plusieurs statistiques par personne, s'abstenir.
fn player_totals<'a>(
    text: &str,
    values: &'a [Number],
    names: &[String],
    english: bool,
) -> Option<BTreeMap<String, &'a str>> {
    let mut totals = BTreeMap::new();
    let before = if english {
        jsre!(r"([\p{L}’'-]+)\s+(?:has|had|with|scored|grabbed|recorded)\s+$")
    } else {
        jsre!(
            r"([\p{L}’'-]+)\s+(?:a|compte|en a|en compte|avec|totalise|affiche|a inscrit|a pris|a capté|a marqué)\s+$"
        )
    };
    for n in values {
        let player = if let Some(c) = before.captures(&text[..n.start]) {
            fold_name(&c[1])
        } else if !english {
            let after = jsre!(
                r"^(?:\s+(?:passes? décisives?|pertes? de balle|lancers? francs?|rebonds?|points?|contres?|interceptions?|fautes?))?\s+pour\s+([\p{L}’'-]+)"
            );
            fold_name(&after.captures(&text[n.end..])?[1])
        } else {
            return None;
        };
        if !names.iter().any(|name| {
            let last = name.split_whitespace().next_back().unwrap_or(name);
            fold_name(last) == player
        }) || totals.insert(player, n.value.as_str()).is_some()
        {
            return None;
        }
    }
    Some(totals)
}

fn shared_unit(values: &[Number]) -> Option<Unit> {
    let mut units = values.iter().filter_map(|n| n.unit);
    let first = units.next()?;
    units.all(|u| u == first).then_some(first)
}

fn ordinal(word: &str) -> u8 {
    match word {
        "first" | "premier" | "première" => 1,
        "second" | "seconde" | "deuxième" => 2,
        "third" | "troisième" => 3,
        "fourth" | "quatrième" => 4,
        "fifth" | "cinquième" => 5,
        "sixth" | "sixième" => 6,
        "seventh" | "septième" => 7,
        _ => word.as_bytes()[0] - b'0',
    }
}

/// On peut dire « dans le troisième » sans répéter « quart-temps ».
/// Ne comparer le rang que si les deux côtés précisent de quoi il s'agit.
fn ordinals_kept(en: &str, fr: &str) -> bool {
    let kind = |word: &str| match word {
        "quarter" | "quart" => 0,
        "half" | "mi-temps" => 1,
        "foul" | "faute" | "faute personnelle" => 2,
        "team foul"
        | "faute collective"
        | "faute d'équipe"
        | "faute d’équipe"
        | "faute de l'équipe"
        | "faute de l’équipe" => 5,
        "overtime" | "prolongation" => 4,
        _ => 3, // lancer franc
    };
    let mut ranks = [0u8; 6];
    let source = jsre!(
        r"\b(first|second|third|fourth|fifth|sixth|[1-6](?:st|nd|rd|th))\s+(?:personal |of (?:two|three) )?(quarter|half|team foul|foul|free[ -]throws?|overtime)\b"
    );
    for c in source.captures_iter(en) {
        ranks[kind(&c[2])] |= 1 << ordinal(&c[1]);
    }
    if ranks == [0; 6] {
        return true;
    }
    // L'annonce à la table est développée en « X commits ... ». En
    // français, « faute sur X » donnerait la faute à l'autre équipe.
    if ranks[2] != 0 && en.matches("foul").count() == 1 {
        if let Some((subject, _)) = en.split_once(" commits ") {
            let name = subject
                .split_once(" number ")
                .or_else(|| subject.split_once(" no. "))
                .map_or(subject, |(name, _)| name)
                .trim_end_matches(',');
            if !name.is_empty()
                && jsre!(r"\bfaute (?:personnelle )?(?:sur |subie par )")
                    .find_iter(fr)
                    .any(|m| {
                        fr[m.end()..].strip_prefix(name).is_some_and(|tail| {
                            tail.is_empty() || tail.starts_with([' ', ',', '.', '!', '…'])
                        })
                    })
            {
                return false;
            }
        }
    }
    // Dans le décompte des fautes, le rang n'est pas celui d'un tir.
    // Une action mentionnant à la fois le tir et la faute reste libre.
    if ranks[2] != 0
        && !jsre!(r"\b(?:throw|throws|shots?|shoot\w*|basket|made|makes?|miss\w*|attempts?|jumper|layup|dunk|triple|points?)\b").is_match(en)
        && !fr.contains("faute")
        && jsre!(r"\b(?:premier|second|deuxième|troisième|quatrième|cinquième|sixième) (?:tir|lancer|panier)\b").is_match(fr)
    {
        return false;
    }
    let target = jsre!(
        r"\b(premier|première|seconde?|deuxième|troisième|quatrième|cinquième|sixième|[1-6](?:er|ère|re|e|ème))\s+(?:de ses (?:deux|trois|[23]) )?(quart|mi-temps|faute(?: (?:personnelle|collective|d['’]équipe|de l['’]équipe))?|lancers?|prolongation)\b"
    );
    for c in target.captures_iter(fr) {
        let unit = kind(&c[2]);
        // « Deuxième mi-temps » et « deuxième quart » ont le même
        // numéro, à des moments différents de la rencontre.
        if (unit == 0 && ranks[1] != 0 && !en.contains("quarter"))
            || (unit == 1 && ranks[0] != 0 && !en.contains("half"))
        {
            return false;
        }
        // Une seule action peut donner la première faute de la joueuse et
        // la deuxième de l'équipe. Ne pas intervertir ces deux compteurs.
        // En l'absence de qualificatif, les deux interprétations subsistent.
        let allowed = if &c[2] == "faute" {
            ranks[2] | ranks[5]
        } else {
            ranks[unit]
        };
        if allowed != 0 && allowed & (1 << ordinal(&c[1])) == 0 {
            return false;
        }
    }
    true
}

/// « A three-pointer » peut devenir « un tir derrière l'arc » mais jamais
/// « un tir à deux points ». Contrôler la valeur uniquement si les deux
/// langues la donnent et que la phrase n'évoque pas plusieurs tirs.
fn shot_value_kept(en: &str, fr: &str) -> bool {
    // « No field goal in three minutes » ne précise aucune distance.
    // Le nombre indique ici une durée, pas la valeur d'un panier.
    if jsre!(r"\bfield goals? (?:in|for) (?:over |more than |the last )?[\w-]+ (?:minutes?|seconds?)\b").is_match(en)
        && !jsre!(r"\b(?:(?:two|three|[23])[ -]point\w*|from (?:deep|three|downtown)|behind the arc|and|but)\b|[,;]").is_match(en)
        && jsre!(r"\b(?:tir|panier|shoot)s? à (?:deux|trois|[23]) points\b").is_match(fr)
    {
        return false;
    }
    // Quand le ralenti rectifie la valeur, les deux chiffres sont présents.
    // Comparer celui accordé et celui écarté dans la même tournure.
    if en.contains("not a ") {
        if let (Some(a), Some(b)) = (
            jsre!(r"\ba (two|three|[23])(?:-pointer)?,? not a (two|three|[23])(?:-pointer)?[.!]*$").captures(en),
            jsre!(r"(?:^| )(?:un|à) (deux|trois|[23])[ -]points,? pas (?:un |à )?(deux|trois|[23])(?:[ -]points)?[.!]*$").captures(fr),
        ) {
            let two = |s: &str| matches!(s, "two" | "deux" | "2");
            if two(&a[1]) != two(&a[2]) && two(&b[1]) != two(&b[2]) {
                return two(&a[1]) == two(&b[1]);
            }
        }
    }
    // Un panier marqué avec faute peut rapporter trois points au total.
    // Le tir lui-même, à hauteur des lancers, reste à deux points.
    if jsre!(r"\b(?:jumper from the free[ -]throw line|free[ -]throw line jumper|mid[ -]?range (?:jumper|shot))\b").is_match(en)
        && !jsre!(r"\b(?:three|3|deep|downtown)\b").is_match(en)
        && jsre!(r"\b(?:panier|tir|shoot) à (?:trois|3) points\b").is_match(fr)
    {
        return false;
    }
    // Un tir à moins de 6,4 m est nettement à l'intérieur de l'arc NBA,
    // y compris dans le coin. Ne rien inférer si la VO mentionne un autre
    // trois points ou enchaîne plusieurs actions.
    if jsre!(r"\b(?:jumper|jump ?shot|shot|dunk|lay[ -]?up) from (?:[1-5](?:\.[0-9])?|6(?:\.[0-3])?) meters\b").is_match(en)
        && !jsre!(r"\b(?:three|3[ -]points?|and|but|then|foul)\b|[,;]").is_match(en)
        && jsre!(r"(?:^|\s)à (?:trois|3) points\b").is_match(fr)
    {
        return false;
    }
    let mut shots = jsre!(
        r"\b(two|three|[23])[ -](?:pointers?|point[ -](?:(?:pull[ -]?up|step[ -]?back) )?(?:shot|jumper|jump ?shot|attempt))\b"
    )
    .captures_iter(en);
    let Some(shot) = shots.next() else {
        return true;
    };
    if shots.next().is_some() {
        return true;
    }
    let mut values =
        jsre!(r"(?:^|\s)(?:à|un|son|ce|le) (deux|trois|[23])[ -]points\b").captures_iter(fr);
    let Some(value) = values.next() else {
        return true;
    };
    values.next().is_some() || matches!(&shot[1], "two" | "2") == matches!(&value[1], "deux" | "2")
}

/// Scores, séries et bilans aux tirs sont des paires ordonnées. Les autres
/// statistiques peuvent changer d'ordre. Contrôler leur unité quand elle
/// est explicite (« 11 passes décisives », « 14 rebonds »).
pub(super) fn kept(en: &str, fr: &str, names: &[String]) -> bool {
    let source = super::basket_jargon::english_commentary(en, names).to_lowercase();
    let source = decimals(&source);
    let fr = fr.to_lowercase();
    if !ordinals_kept(&source, &fr) || !shot_value_kept(&source, &fr) {
        return false;
    }
    let expected = numbers(&source, true);
    if expected.is_empty() {
        // Éviter qu'un score du contexte réapparaisse sur une autre
        // réplique. Un chrono avec deux-points peut être traduit librement.
        return !jsre!(r"\b[0-9]{2,3}\s*[-–—]\s*[0-9]{2,3}\b").is_match(&fr)
            && !jsre!(
                r"\b(?:mène(?:nt)?|menés?|gagne(?:nt)?|gagné|score|impose(?:nt)?|battent) (?:est |de |par )?[0-9]{2,3}\s+à\s+[0-9]{2,3}\b"
            )
            .is_match(&fr);
    }
    let mut target = french_digits(&fr);
    // Dans une série de points, « dix points sans réponse » vaut 10-0.
    // Le même raccourci serait faux pour un bilan aux tirs ou un 10-2.
    if source.contains("run") && scoring_runs(&source).any(|(_, _, conceded)| conceded == 0) {
        target = jsre!(r"\b([0-9]+) points? (?:sans réponse|d['’]affilée|de suite|consécutifs?)\b")
            .replace_all(&target, "${1}-0")
            .into_owned();
    }
    let mut actual = numbers(&target, false);
    // « 3:00 to go » devient « 3 minutes » avant traduction. Zéro peut
    // disparaître en français mais une seconde supplémentaire change l'action.
    // Ne pas confondre avec le temps de possession annoncé séparément.
    if expected.len() == 1
        && expected[0].unit == Some(Unit::Minutes)
        && jsre!(r"\b[0-9]{1,2}:00\b").is_match(en)
        && actual.windows(2).any(|p| {
            p[0].unit == Some(Unit::Minutes)
                && p[1].unit == Some(Unit::Seconds)
                && p[1].value != "0"
                && jsre!(r"^ (?:minutes?|min) (?:et )?$").is_match(&target[p[0].end..p[1].start])
        })
    {
        return false;
    }
    if names.len() > 1 && names.len() == expected.len() && actual.len() == expected.len() {
        if let (Some(a), Some(b)) = (
            player_totals(&source, &expected, names, true),
            player_totals(&target, &actual, names, false),
        ) {
            if a != b {
                return false;
            }
            // Dans « James 11 rebonds, Reaves 6 », l'unité vaut pour les
            // deux. Lorsque la VF inverse les sujets, elle peut aussi
            // déplacer la seule mention de l'unité.
            if let (Some(u), Some(v)) = (shared_unit(&expected), shared_unit(&actual)) {
                return u == v;
            }
        }
    }
    for pair in expected.windows(2) {
        if ordered_pair(&source, &pair[0], &pair[1])
            && !actual
                .windows(2)
                .any(|p| p[0].value == pair[0].value && p[1].value == pair[1].value)
        {
            return false;
        }
    }
    // Consommer chaque occurrence une seule fois (1:01, score à égalité).
    // Lorsqu'une unité est explicite de part et d'autre, vérifier la paire.
    let mut expected = expected;
    // Attribuer d'abord les valeurs qualifiées, même s'il y a aussi un
    // score ou un numéro de maillot de même valeur.
    expected.sort_by_key(|n| n.unit.is_none());
    for n in expected {
        let same_unit = n.unit == Some(Unit::Percent)
            || (n.unit.is_some() && actual.iter().any(|a| a.unit == n.unit));
        let shot = if n.unit == Some(Unit::Percent) {
            percentage_kind(&source, &n)
        } else {
            None
        };
        let found = actual.iter().position(|a| {
            a.value == n.value
                && (!same_unit || a.unit == n.unit)
                && !(n.unit.is_some() && a.unit.is_some() && a.unit != n.unit)
                && shot.as_ref().is_none_or(|kind| {
                    percentage_kind(&target, a).is_none_or(|other| other == *kind)
                })
        });
        let Some(k) = found else { return false };
        actual.remove(k);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_chrono_rond_ne_prend_pas_de_secondes_en_plus() {
        let en = "There is 3:00 to go.";
        for fr in [
            "Il reste trois minutes.",
            "Il reste 3 minutes et zéro seconde.",
            "Il reste trois minutes, et 14 secondes de possession.",
        ] {
            assert!(kept(en, fr, &[]), "{fr}");
        }
        assert!(!kept(en, "Il reste trois minutes et une seconde.", &[]));
        assert!(!kept(en, "Il reste 3 minutes 30 secondes.", &[]));
        assert!(kept(
            "3:00 to go, 10 seconds on the shot clock.",
            "Il reste 3 minutes et 10 secondes pour tirer.",
            &[],
        ));
    }

    #[test]
    fn le_bilan_de_saison_ne_devient_pas_un_score_en_points() {
        let en = "The two and ten Phoenix Suns upset the Lakers.";
        for fr in [
            "Les Phoenix Suns (2 victoires et 10 défaites) surprennent les Lakers.",
            "Malgré dix défaites pour deux victoires, les Suns surprennent les Lakers.",
        ] {
            assert!(kept(en, fr, &[]), "{fr}");
        }
        for fr in [
            "Les Suns (10 victoires et 2 défaites) surprennent les Lakers.",
            "Les Suns, avec deux points puis dix points, surprennent les Lakers.",
            "Les Suns surprennent les Lakers.",
        ] {
            assert!(!kept(en, fr, &[]), "{fr}");
        }
    }

    #[test]
    fn match_prolongation_dixiemes_et_marges() {
        for (en, good, bad) in [
            (
                "That is on Sarah Jones number 21, her first and the second team foul of the half.",
                "Sarah Jones, numéro 21, commet sa première faute personnelle et la deuxième faute d'équipe de la mi-temps.",
                "Sarah Jones, numéro 21, commet sa deuxième faute personnelle et la première faute collective de la mi-temps.",
            ),
            (
                "His second personal foul and their fourth team foul.",
                "Sa deuxième faute, quatrième faute de l’équipe.",
                "Sa deuxième faute personnelle et leur troisième faute collective.",
            ),
            (
                "Golden State hasn't made a field goal in over three minutes.",
                "Golden State n'a plus marqué de panier dans le jeu depuis plus de trois minutes.",
                "Golden State n’a pas réussi un tir à trois points depuis plus de trois minutes.",
            ),
            (
                "That is on Josh Hart, number 3, and that is his first and the first for the Knicks.",
                "Josh Hart, numéro 3, commet sa première faute, la première des Knicks.",
                "Faute sur Josh Hart, numéro 3, sa première faute et la première des Knicks.",
            ),
            (
                "That's on White number nine, his first and the first on Boston.",
                "Première faute de White, le numéro neuf. Première de Boston.",
                "Premier tir de White, numéro neuf, premier tir pour Boston.",
            ),
            (
                "Later in the second half.",
                "Plus tard en deuxième mi-temps.",
                "Plus tard dans le deuxième quart-temps.",
            ),
            (
                "The first quarter is over.",
                "Fin du premier quart.",
                "Fin de la première mi-temps.",
            ),
            (
                "He hits the jumper from the free throw line and draws the foul.",
                "Panier avec la faute, une action à trois points possible.",
                "Tir à trois points depuis la ligne des lancers et faute.",
            ),
            (
                "18 points in Game 4.",
                "18 points au quatrième match.",
                "18 points au cinquième match.",
            ),
            (
                "With 0.6 seconds left.",
                "À six dixièmes de seconde de la fin.",
                "À six secondes de la fin.",
            ),
            (
                "With 1.8 seconds left.",
                "À une seconde huit de la fin.",
                "À huit secondes de la fin.",
            ),
            (
                "4.6 seconds.",
                "Quatre secondes six dixièmes.",
                "Quatre secondes, six lancers.",
            ),
            (
                "Two more assists.",
                "Encore deux passes décisives.",
                "Encore trois passes décisives.",
            ),
            (
                "They won three of their last five games.",
                "Sur les cinq derniers matchs, ils en ont gagné trois.",
                "Sur les huit derniers matchs, ils en ont gagné trois.",
            ),
            (
                "48 percent from the field, 37 percent from deep.",
                "37 % à trois points, 48 % aux tirs.",
                "37 % aux tirs, 48 % à trois points.",
            ),
            (
                "Ninety percent from the free throw line.",
                "90 % aux lancers francs.",
                "90 % à trois points.",
            ),
            (
                "39.5 percent from three.",
                "39,5 % aux tirs à trois points.",
                "39,5 % aux tirs.",
            ),
            (
                "First overtime.",
                "Première prolongation.",
                "Deuxième prolongation.",
            ),
            (
                "They're up by seven.",
                "Ils mènent de sept points.",
                "Ils mènent de trois points.",
            ),
            (
                "They have two timeouts.",
                "Ils ont deux temps morts.",
                "Ils n’ont plus de temps mort.",
            ),
            (
                "They lost the ball eleven times.",
                "Ils ont perdu onze ballons.",
                "Ils ont perdu sept ballons.",
            ),
        ] {
            assert!(kept(en, good, &[]), "{en} → {good}");
            assert!(!kept(en, bad, &[]), "{en} → {bad}");
        }
    }

    #[test]
    fn valeurs_et_unites() {
        for (en, fr) in [
            (
                "Boston wins 112 to 104.",
                "Boston gagne cent douze à cent quatre.",
            ),
            ("He's 2 of 3.", "Il est à deux sur trois."),
            ("He's six for eight.", "Il est à 6/8."),
            ("One hundred and four to ninety-nine.", "104 à 99."),
            ("One hundred to ninety.", "Cent à quatre-vingt-dix."),
            ("A twelve to two run.", "Une série de 12-2."),
            ("A 12-to-2 run.", "Une série de 12 à 2."),
            ("A ten to zero run.", "Dix points consécutifs."),
            ("A three-point lead.", "Trois points d'avance."),
            ("Boston leads by seven.", "Boston mène de sept points."),
            ("Five on the shot clock.", "Cinq secondes pour tirer."),
            (
                "Shot clock down to five.",
                "Il reste cinq secondes pour tirer.",
            ),
            ("Two point four seconds left.", "Il reste 2,4 secondes."),
            ("Just .8 seconds.", "À peine 0,8 seconde."),
            ("Forty-eight point five percent.", "48,5 %."),
            ("A three point shot.", "Un tir derrière l'arc."),
            (
                "That is a two, not a three.",
                "C’est un panier à deux points, pas à trois.",
            ),
            (
                "They say it's a two, not a three.",
                "Il n'y a pas trois points, il y en a deux.",
            ),
            ("Dunks with two hands.", "Il dunke à deux mains."),
            ("His third foul.", "Sa 3e faute."),
            ("His 6th personal foul.", "Sa sixième faute personnelle."),
            ("Early in the fourth quarter.", "Au début du quatrième."),
            ("First half.", "Première mi-temps."),
            (
                "He hits the second free throw.",
                "Il met le deuxième lancer.",
            ),
            ("A 10-0 run.", "Dix points sans réponse."),
            ("A 12 to 0 run.", "12 points d’affilée."),
            ("Two free throws.", "Deux lancers francs."),
            ("A 15-footer.", "Un tir à mi-distance."),
            ("1,000 games.", "Mille matchs."),
            ("And one!", "Et la faute !"),
            (
                "He's got 21 points and 12 assists.",
                "Il a douze passes décisives et vingt et un points.",
            ),
            ("Twenty-one points.", "21 points."),
            ("Twenty one points.", "Vingt-et-un points."),
            ("Seventy-five percent.", "Soixante-quinze pour cent."),
            (
                "They shoot 39.5 percent.",
                "Ils tirent à trente-neuf virgule cinq pour cent.",
            ),
            ("A 12-2 run.", "Une série de 12 à 2."),
            ("A 12-2 record.", "Un bilan de 12 victoires et 2 défaites."),
            ("8:08 remaining.", "Il reste huit minutes et huit secondes."),
            ("1:01 in the first.", "Encore une minute et une seconde."),
            ("They shoot 39.5 percent.", "Ils tournent à 39,5 %."),
            ("92-78", "Quatre-vingt-douze à soixante-dix-huit."),
            ("He is 7 feet tall.", "Il mesure 2,13 m."),
            ("Tip-off at 8:20 Eastern.", "Coup d'envoi à 20 h 20."),
            ("A 3-pointer.", "Un tir derrière l'arc."),
            (
                "He misses an 11-foot jumper.",
                "Il rate son tir à 3,4 mètres.",
            ),
            (
                "He misses free throw 1 of 1.",
                "Il rate son unique lancer franc.",
            ),
            (
                "He misses free throw 2 of 2.",
                "Il rate le deuxième de ses deux lancers francs.",
            ),
            ("Two point shot.", "Un tir à 2 points."),
            ("They make a three-pointer.", "Ils mettent un trois points."),
            (
                "A three-point play.",
                "Un panier à deux points et la faute.",
            ),
            (
                "A two-pointer, then a three-pointer.",
                "Un panier, puis un tir à trois points.",
            ),
        ] {
            assert!(kept(en, fr, &[]), "{en} → {fr}");
        }
        for (en, fr) in [
            ("Boston wins 112 to 104.", "Boston s'impose 104-112."),
            ("Final score: 112 to 104.", "Score final : 104 à 112."),
            ("He's 2 for 3.", "Il est à trois sur deux."),
            ("He's six for eight.", "Il est à 8 sur 6."),
            ("One hundred and four to ninety-nine.", "99 à 104."),
            ("A twelve to two run.", "Une série de 12-3."),
            ("A 12-to-2 run.", "Une série de 2 à 12."),
            ("A three-point lead.", "Quatre points d'avance."),
            ("Boston leads by seven.", "Boston mène de deux points."),
            ("Five on the shot clock.", "Huit secondes pour tirer."),
            (
                "Shot clock down to five.",
                "Il reste six secondes pour tirer.",
            ),
            ("Two point four seconds left.", "Il reste 24 secondes."),
            ("Just .8 seconds.", "À peine huit secondes."),
            ("They still lead.", "Ils mènent toujours 111-102."),
            ("They still lead.", "Ils mènent 111 à 102."),
            ("Denver leads.", "Denver mène 111 à 102."),
            ("They win.", "Ils s'imposent 111 à 102."),
            ("He misses a three-pointer.", "Il rate son tir à 2 points."),
            ("Two point shot.", "Un tir à trois points."),
            (
                "That is a three, not a two.",
                "C'est un panier à 2 points, pas à 3.",
            ),
            ("He makes a 3-point shot.", "Il marque à deux points."),
            (
                "He misses an 11-foot jumper.",
                "Il rate un tir à trois points à 3,4 m.",
            ),
            (
                "He misses free throw 2 of 2.",
                "Il rate le premier de ses deux lancers francs.",
            ),
            ("Dunks with two hands.", "Il dunke d’une main dans l’autre."),
            ("His third foul.", "Sa quatrième faute."),
            ("His 6th personal foul.", "Sa 5e faute personnelle."),
            (
                "Early in the fourth quarter.",
                "Au début du 3e quart-temps.",
            ),
            ("First half.", "Seconde mi-temps."),
            (
                "He hits the second free throw.",
                "Il met le premier lancer.",
            ),
            ("A 10-2 run.", "Dix points sans réponse."),
            ("A 10-0 run.", "12 points d’affilée."),
            ("Two free throws.", "Un lancer franc."),
            ("39 percent.", "39."),
            ("They shoot 39.5 percent.", "Ils tournent à 39 %."),
            ("They shoot 39 percent.", "Ils tournent à 39,5 %."),
            (
                "Ten boards and 4 assists.",
                "4 rebonds et 10 passes décisives.",
            ),
            ("Twenty-one points.", "Un point."),
            ("12 points", "12 rebonds"),
            ("40 percent", "Quarante secondes."),
            ("1:01 remaining.", "Il reste une minute."),
            ("0:08 remaining.", "Il reste huit minutes."),
            ("8:20 left.", "Il reste 20 minutes et 8 secondes."),
            ("12 points", "112 points"),
        ] {
            assert!(!kept(en, fr, &[]), "{en} → {fr}");
        }
    }

    #[test]
    fn les_statistiques_restent_au_bon_joueur() {
        let players = ["James".into(), "Reaves".into()];
        let en = "James has 11 rebounds, Reaves has 6.";
        assert!(kept(en, "Reaves a six rebonds, James en a onze.", &players));
        assert!(!kept(
            en,
            "James a six rebonds, Reaves en a onze.",
            &players
        ));
        assert!(kept(
            en,
            "Onze rebonds pour James, six pour Reaves.",
            &players
        ));
        assert!(kept(
            en,
            "Six rebonds pour Reaves, onze pour James.",
            &players
        ));
        assert!(!kept(
            en,
            "Onze rebonds pour Reaves, six pour James.",
            &players
        ));
        assert!(!kept(
            en,
            "Reaves a six passes décisives, James en a onze.",
            &players
        ));
        assert!(kept(
            "James has 11 rebounds and 6 assists, pass to Reaves.",
            "James a 6 passes décisives et 11 rebonds, passe à Reaves.",
            &players
        ));
    }
}
