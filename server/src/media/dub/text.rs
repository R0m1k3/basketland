//! Texte et calage des répliques : moments forts, place et accélération d'une
//! réplique, positions, plages de parole, empreinte des sous-titres d'un
//! tronçon, phrases dites d'une traite. Fonctions pures.

use crate::commentary_db::CommentaryCueRow;
use crate::js::{self, jsre};
use crate::media::basket_jargon::french_commentary;
use sha2::{Digest, Sha256};

/// Moment fort (emphasis 2) : une réplique qui ne finit pas par « ! », « ? »
/// ou « … » finit par « ! » (un point, une virgule ou deux-points final est
/// remplacé).
pub fn emphasize(text: &str, emphasis: i64) -> String {
    let t = js::trim(text);
    if emphasis != 2 || t.is_empty() {
        return t.to_string();
    }
    // Une coupure technique peut tomber juste avant le nom du joueur.
    // Même sur une action forte, éviter de faire crier « Il ressort pour ! ».
    if jsre!(r#"(?:[!?…]|\.\.\.)[\s"'»”’)\]]*$"#).is_match(t)
        || jsre!(
            r"\b(?:pour|vers|à|de|du|des|dans|avec|sur|le|la|les|un|une|et|qui|que)$",
            "i"
        )
        .is_match(t)
    {
        return t.to_string();
    }
    end_with(t, " !")
}

fn end_with(text: &str, mark: &str) -> String {
    let tail = text.trim_end_matches(['"', '\'', '»', '”', '’', ')', ']']);
    let stem = tail
        .trim_end()
        .trim_end_matches(['.', '!', '?', '…', ',', ';', ':'])
        .trim_end();
    format!("{stem}{mark}{}", &text[tail.len()..])
}

/// Reverb utilise la ponctuation. Une question reste une question même si
/// la foule monte et que la traduction a remplacé le « ? » par un point.
fn intonation(en: &str, fr: &str) -> String {
    let source = en
        .trim_end()
        .trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    if source.ends_with('?') || jsre!(r#"\?["'»”’)\]\s]*$"#).is_match(fr) {
        end_with(fr, " ?")
    } else if source.ends_with('!') {
        end_with(fr, " !")
    } else if source.ends_with('…') || source.ends_with("...") {
        end_with(fr, "…")
    } else if source.ends_with('.') && !jsre!(r#"[.!?…]["'»”’)\]\s]*$"#).is_match(fr) {
        end_with(fr, ".")
    } else {
        fr.to_owned()
    }
}

/// Place d'une réplique.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueFit {
    /// Place disponible (s) à partir du début du sous-titre.
    pub slot: f64,
    /// Accélération appliquée (1 = aucune).
    pub tempo: f64,
    /// Durée après accélération (s).
    pub fitted: f64,
    /// Encore trop long après accélération maximale : la réplique est décalée
    /// (elle déborde sur la place de la suivante, qui part après elle).
    pub overrun: bool,
}

/// Accélération maximale d'une réplique trop longue pour sa place (au-delà,
/// la voix devient pressée : on décale plutôt).
pub const MAX_TEMPO: f64 = 1.3;
/// Une réplique peut déborder de 0,6 s après la fin du sous-titre.
pub const SLOT_TAIL_SEC: f64 = 0.6;
/// Écart minimal entre deux répliques doublées (s).
pub const CLIP_GAP_SEC: f64 = 0.05;
/// Fréquence d'échantillonnage des pistes doublées.
pub const DUB_SAMPLE_RATE: u32 = 24_000;

/// Réserver la respiration avant le sous-titre suivant dès le calcul du
/// tempo. L'ajouter seulement au montage décalerait chaque réplique de 50 ms.
pub fn fit_cue(duration: f64, start: f64, end: f64, next_start: Option<f64>) -> CueFit {
    fit_at(duration, start, end, next_start, f64::NEG_INFINITY).1
}

fn clip_start(start: f64, prev_end: f64) -> f64 {
    (start.max(prev_end + CLIP_GAP_SEC) * 1000.0).round() / 1000.0
}

/// Une prise précédente peut dépasser sa place malgré le plafond de tempo.
/// Rattraper ce retard sur la place réellement disponible, sans superposer
/// deux voix, avancer le début d'une réplique ou en couper la fin.
pub(super) fn fit_at(
    duration: f64,
    start: f64,
    end: f64,
    next_start: Option<f64>,
    prev_end: f64,
) -> (f64, CueFit) {
    let at = clip_start(start, prev_end);
    let next = next_start.filter(|n| *n > start).unwrap_or(f64::INFINITY);
    let limit = (next - CLIP_GAP_SEC).min(end + SLOT_TAIL_SEC);
    let slot = (((limit - at) * 1000.0).round() / 1000.0).max(0.2);
    let tempo = if duration > slot {
        (duration / slot).min(MAX_TEMPO)
    } else {
        1.0
    };
    let t = (tempo * 1000.0).ceil() / 1000.0;
    let fitted = duration / t;
    (
        at,
        CueFit {
            slot,
            tempo: t,
            fitted,
            overrun: at + fitted > limit + 0.01,
        },
    )
}

/// Position de chaque réplique (s) : au début de son sous-titre, ou juste
/// après la précédente si celle-ci déborde. `clips` : (début, durée calée).
pub fn place_clips(clips: &[(f64, f64)]) -> Vec<f64> {
    let mut prev_end = f64::NEG_INFINITY;
    clips
        .iter()
        .map(|&(start, fitted)| {
            let at = clip_start(start, prev_end);
            prev_end = at + fitted;
            at
        })
        .collect()
}

/// Plages de parole fusionnées (écart ≤ 0,25 s), arrondies au centième.
pub fn speech_ranges(ranges: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut sorted = ranges.to_vec();
    sorted.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [a, b] in sorted {
        match out.last_mut() {
            Some(last) if a <= last[1] + 0.25 => last[1] = last[1].max(b),
            _ => out.push([a, b]),
        }
    }
    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    out.into_iter().map(|[a, b]| [r2(a), r2(b)]).collect()
}

/// Empreinte des sous-titres d'un tronçon (un tronçon retraduit est redoublé).
pub fn cues_signature(cues: &[CommentaryCueRow]) -> String {
    let mut h = Sha256::new();
    for c in cues {
        let v = serde_json::json!([
            c.seq,
            c.start_ts,
            c.end_ts,
            c.speech_end_ts,
            c.text_en,
            c.text_fr,
            c.speaker,
            c.untranslated,
            c.emphasis
        ]);
        h.update(v.to_string().as_bytes());
    }
    hex::encode(h.finalize())[..16].to_string()
}

/// Réplique dite d'une seule traite.
#[derive(Debug, Clone, PartialEq)]
pub struct CueGroup {
    /// Indices (dans le tronçon) des sous-titres dits d'une traite.
    pub idx: Vec<usize>,
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Emphase la plus forte du groupe.
    pub emphasis: i64,
    pub speaker: Option<i64>,
}

/// Version orale seulement. Le sous-titre, les noms et le score restent intacts.
pub(crate) fn spoken(group: &CueGroup, slot: f64) -> String {
    let mut text = emphasize(&group.text, group.emphasis);
    if slot < 0.7 || text.chars().count() as f64 > 22.0 * slot {
        for (long, short) in [
            ("Il reste encore ", "Il reste "),
            ("Il va falloir ", "Il faudra "),
            ("un tir à trois points", "un trois points"),
            ("Un tir à trois points", "Un trois points"),
            ("sur la ligne des lancers francs", "aux lancers francs"),
        ] {
            text = text.replace(long, short);
        }
    }
    text
}

/// Morceaux consécutifs d'une même phrase — même locuteur, pas de
/// ponctuation finale, écart ≤ 0,8 s — réunis jusqu'à 12 s. Sous-titres non
/// traduits ou vides : ignorés (et ils coupent le groupe).
pub fn group_cues(cues: &[CommentaryCueRow], speakers: &[Option<i64>]) -> Vec<CueGroup> {
    let (max_sec, max_gap) = (12.0, 0.8);
    let mut groups: Vec<CueGroup> = Vec::new();
    let mut cur: Option<usize> = None;
    let mut previous_speech_end = 0.0;
    for (i, c) in cues.iter().enumerate() {
        let utterance = french_commentary(&c.text_en, &c.text_fr);
        let text = js::trim(&utterance);
        let sp = speakers.get(i).copied().flatten();
        if c.untranslated != 0 || text.is_empty() {
            cur = None;
            continue;
        }
        let text = intonation(&c.text_en, text);
        let gap = c.start_ts - previous_speech_end;
        previous_speech_end = c.speech_end_ts.unwrap_or(c.end_ts);
        let joinable = cur.is_some_and(|g| {
            let g = &groups[g];
            sp.is_some()
                && g.speaker == sp
                && !jsre!(r#"[.!?…:;]["'»”’)\]\s]*$"#).is_match(&g.text)
                && gap <= max_gap
                && c.end_ts - g.start <= max_sec
        });
        match cur {
            Some(g) if joinable => {
                let g = &mut groups[g];
                g.idx.push(i);
                // Une pause audible n'est pas une simple coupure de ligne.
                if gap >= 0.3 && !g.text.ends_with([',', '—', '-']) {
                    g.text.push(',');
                }
                g.text.push(' ');
                g.text.push_str(&text);
                g.end = c.end_ts;
                g.emphasis = g.emphasis.max(c.emphasis);
            }
            _ => {
                groups.push(CueGroup {
                    idx: vec![i],
                    text,
                    start: c.start_ts,
                    end: c.end_ts,
                    emphasis: c.emphasis,
                    speaker: sp,
                });
                cur = Some(groups.len() - 1);
            }
        }
    }
    groups
}

/// Prochain tronçon à doubler : celui de la position visée (`keep_to` >
/// `target`) ou le suivant, sinon le premier. `todo` : (keep_from, keep_to).
pub fn next_dub_chunk(todo: &[(f64, f64)], target: f64) -> Option<usize> {
    todo.iter()
        .position(|(_, keep_to)| *keep_to > target)
        .or(if todo.is_empty() { None } else { Some(0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seuls_les_passages_serres_sont_abreges_a_l_oral() {
        let cue = row(1, 0.0, 1.0, "Il reste encore 12 secondes pour Curry.");
        let g = &group_cues(&[cue], &[Some(0)])[0];
        assert_eq!(spoken(g, 1.0), "Il reste 12 secondes pour Curry.");
        assert_eq!(spoken(g, 4.0), g.text);
    }

    #[test]
    fn les_anciens_sous_titres_ne_font_pas_lire_le_chrono_comme_une_heure() {
        let mut cue = row(1, 0.0, 3.0, "Il est 8h20 dans le premier quart-temps.");
        cue.text_en = "8:20 in the first quarter.".into();
        let lines = group_cues(&[cue], &[Some(0)]);
        assert_eq!(
            spoken(&lines[0], 3.0),
            "Il reste 8 minutes et 20 secondes dans le premier quart-temps."
        );
    }

    fn row(seq: i64, start: f64, end: f64, fr: &str) -> CommentaryCueRow {
        CommentaryCueRow {
            match_id: 1,
            seq,
            start_ts: start,
            end_ts: end,
            speech_end_ts: Some(end),
            text_en: String::new(),
            text_fr: fr.into(),
            untranslated: 0,
            emphasis: 0,
            speaker: None,
        }
    }

    #[test]
    fn moment_fort_finit_par_un_point_d_exclamation() {
        assert_eq!(emphasize("Il marque.", 2), "Il marque !");
        assert_eq!(emphasize("Quel tir ?", 2), "Quel tir ?");
        assert_eq!(emphasize("Il marque.", 0), "Il marque.");
        assert_eq!(emphasize("Tatum ressort pour", 2), "Tatum ressort pour");
    }

    #[test]
    fn calage_accelere_au_plus_de_30_pour_cent_puis_deborde() {
        let ok = fit_cue(2.0, 10.0, 12.0, Some(15.0));
        assert_eq!((ok.tempo, ok.overrun), (1.0, false));
        // 3 s dans 2,6 s (2 s + 0,6 s de marge) : accélérée de 15 %.
        let fast = fit_cue(3.0, 10.0, 12.0, Some(20.0));
        assert!((fast.tempo - 3.0 / 2.6).abs() < 0.001 && !fast.overrun);
        // 5 s dans 2,6 s : plafonnée à ×1,3, déborde.
        let over = fit_cue(5.0, 10.0, 12.0, Some(20.0));
        assert_eq!(over.tempo, MAX_TEMPO);
        assert!(over.overrun && over.fitted > over.slot);
    }

    #[test]
    fn les_respirations_ne_decalent_pas_une_serie_rapide() {
        let mut prev_end = f64::NEG_INFINITY;
        for i in 0..60 {
            let start = f64::from(i);
            let (at, fit) = fit_at(1.0, start, start + 1.0, Some(start + 1.0), prev_end);
            assert_eq!(at, start);
            assert!(!fit.overrun);
            assert!(at - prev_end >= CLIP_GAP_SEC - 0.001);
            assert_eq!(fit.slot, 0.95);
            assert!(fit.tempo <= MAX_TEMPO);
            prev_end = at + fit.fitted;
        }
    }

    #[test]
    fn un_retard_se_rattrape_sans_tronquer_les_voix() {
        let (at, a) = fit_at(1.45, 0.0, 1.0, Some(1.0), f64::NEG_INFINITY);
        assert!(a.overrun);
        assert_eq!(a.tempo, MAX_TEMPO);
        let (next, b) = fit_at(0.95, 1.0, 2.0, Some(2.0), at + a.fitted);
        assert!(next > 1.15 && b.tempo > 1.0 && !b.overrun);
        let (last, _) = fit_at(1.0, 2.0, 3.0, None, next + b.fitted);
        assert_eq!(last, 2.0);
    }

    #[test]
    fn une_replique_qui_deborde_decale_la_suivante() {
        let at = place_clips(&[(10.0, 5.0), (12.0, 1.0), (30.0, 1.0)]);
        assert_eq!(at[0], 10.0);
        assert!((at[1] - 15.05).abs() < 1e-9);
        assert_eq!(at[2], 30.0);
    }

    #[test]
    fn plages_de_parole_fusionnees() {
        let r = speech_ranges(&[[5.0, 6.0], [1.0, 2.0], [2.1, 3.0]]);
        assert_eq!(r, vec![[1.0, 3.0], [5.0, 6.0]]);
    }

    #[test]
    fn une_phrase_garde_sa_voix_et_ses_morceaux() {
        let cues = [
            row(1, 0.0, 0.8, "Et voilà"),
            row(2, 0.9, 1.7, "pour trois points."),
            row(3, 1.8, 2.5, "Suivant."),
        ];
        let g = group_cues(&cues, &[Some(0), Some(0), Some(0)]);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].text, "Et voilà pour trois points.");
        assert_eq!(g[0].idx, vec![0, 1]);
        assert_eq!(group_cues(&cues, &[None, None, None]).len(), 3);
        // Autre locuteur : pas réunis.
        let g = group_cues(&cues, &[Some(0), Some(1), Some(1)]);
        assert_eq!(g.len(), 3);
    }

    #[test]
    fn reprise_du_souffle_et_question_en_fin_d_action() {
        let mut cues = [
            row(1, 0.0, 1.0, "Après le rebond"),
            row(2, 1.35, 2.0, "il va tenter sa chance."),
            row(3, 2.0, 3.2, "Il ressort pour White"),
            row(4, 3.2, 4.0, "Et ça rentre."),
        ];
        cues[0].text_en = "After the rebound".into();
        cues[1].text_en = "will he shoot?".into();
        cues[1].emphasis = 2;
        cues[2].text_en = "He kicks it out to White.".into();
        cues[3].text_en = "Got it!".into();
        let g = group_cues(&cues, &[Some(1); 4]);
        assert_eq!(g.len(), 3);
        assert_eq!(
            spoken(&g[0], 3.0),
            "Après le rebond, il va tenter sa chance ?"
        );
        assert_eq!(g[1].text, "Il ressort pour White.");
        assert_eq!(g[2].text, "Et ça rentre !");
        assert_eq!(
            intonation("For three...", "À trois points."),
            "À trois points…"
        );
        assert_eq!(intonation("Really!", "Vraiment ?"), "Vraiment ?");
    }

    #[test]
    fn signature_change_avec_la_traduction() {
        let a = [row(1, 0.0, 1.0, "Un")];
        let b = [row(1, 0.0, 1.0, "Deux")];
        assert_ne!(cues_signature(&a), cues_signature(&b));
        assert_eq!(cues_signature(&a), cues_signature(&a));
        let mut c = a.clone();
        c[0].speaker = Some(2);
        assert_ne!(cues_signature(&a), cues_signature(&c));
        let mut d = a.clone();
        d[0].text_en = "One?".into();
        assert_ne!(cues_signature(&a), cues_signature(&d));
    }

    #[test]
    fn prochain_troncon_autour_de_la_position() {
        let todo = [(0.0, 120.0), (120.0, 240.0), (240.0, 360.0)];
        assert_eq!(next_dub_chunk(&todo, 130.0), Some(1));
        assert_eq!(next_dub_chunk(&todo, 999.0), Some(0));
        assert_eq!(next_dub_chunk(&[], 0.0), None);
    }
}
