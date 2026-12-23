//! Qui parle ? Reconnaissance des commentateurs, pour donner une couleur à
//! chacun dans les sous-titres.
//!
//! Le worker Whisper (`scripts/whisper_worker.py`) joint à chaque tronçon
//! l'EMPREINTE de voix de chaque prise de parole ([`VoiceTurn`] : vecteur
//! normé de 256 nombres, modèle WeSpeaker). Deux prises de parole d'une même
//! personne ont des empreintes proches (cosinus ~0,6), celles de deux
//! personnes différentes non (~0,1 à 0,2).
//!
//! [`VoiceRegistry`] regroupe ces empreintes sur TOUT le match, tronçon après
//! tronçon (les tronçons ne sont pas faits dans l'ordre : on suit le
//! spectateur) :
//!  1. dans le tronçon, les prises de parole d'au moins 1 s sont regroupées
//!     (regroupement hiérarchique, centroïdes pondérés par la durée) tant
//!     que deux groupes se ressemblent assez ([`LOCAL_SIM`]) ;
//!  2. chaque groupe, du plus long au plus court, est rattaché à la voix
//!     connue la plus proche si elle ressemble assez ([`KNOWN_SIM`]), sinon
//!     devient une nouvelle voix s'il dure au moins [`NEW_VOICE_SEC`] ;
//!  3. les prises de parole courtes (ou d'un groupe trop court) prennent la
//!     voix connue la plus proche, si elle ressemble assez.
//!
//! Les voix sont numérotées dans l'ordre où elles apparaissent (0, 1, 2…) ;
//! le registre et les étiquettes de chaque tronçon sont gardés dans le
//! dossier de travail du match (`voices.json`) : une reprise donne les mêmes
//! numéros. Réglages mesurés sur VoxConverse (débats télévisés, 2 à 17
//! intervenants) : 98 % du temps de parole attribué au bon intervenant.

use super::commentary_cues::{AsrWord, Transcript};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Ressemblance minimale de deux groupes d'un même tronçon pour les fondre.
pub const LOCAL_SIM: f32 = 0.55;
/// Ressemblance minimale avec une voix déjà connue pour y être rattaché.
pub const KNOWN_SIM: f32 = 0.5;
/// Durée de parole minimale (s) d'un groupe pour créer une nouvelle voix.
pub const NEW_VOICE_SEC: f64 = 4.0;
/// Prise de parole assez longue pour une empreinte fiable (s).
const RELIABLE_SEC: f64 = 1.0;
/// Poids maximal d'un groupe dans le centre d'une voix : un long monologue
/// n'écrase pas tout ce qui a été entendu avant.
const MAX_WEIGHT: f64 = 30.0;

/// Prise de parole et empreinte de la voix (horodatage dans le tronçon).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoiceTurn {
    pub start: f64,
    pub end: f64,
    pub emb: Vec<f32>,
}

impl VoiceTurn {
    pub fn to_json(&self) -> Value {
        if self.emb.is_empty() {
            return json!({ "start": self.start, "end": self.end, "overlap": true });
        }
        json!({ "start": self.start, "end": self.end, "emb": self.emb })
    }

    /// Lecture tolérante : `None` si un champ manque ou n'est pas un nombre.
    pub fn from_json(v: &Value) -> Option<VoiceTurn> {
        let start = v.get("start")?.as_f64()?;
        let end = v.get("end")?.as_f64()?;
        // Intervalle à plusieurs voix, sans empreinte exploitable pour le clonage.
        if v.get("overlap").and_then(Value::as_bool) == Some(true) && end > start {
            return Some(VoiceTurn {
                start,
                end,
                emb: Vec::new(),
            });
        }
        let emb = v
            .get("emb")?
            .as_array()?
            .iter()
            .map(|x| x.as_f64().map(|f| f as f32))
            .collect::<Option<Vec<f32>>>()?;
        (start.is_finite() && end.is_finite() && !emb.is_empty()).then_some(VoiceTurn {
            start,
            end: end.max(start),
            emb,
        })
    }

    fn duration(&self) -> f64 {
        self.end - self.start
    }
}

/// `voices` d'une réponse de Whisper (absent : aucune).
pub fn parse_voices(raw: Option<&Value>) -> Vec<VoiceTurn> {
    raw.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(VoiceTurn::from_json).collect())
        .unwrap_or_default()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normed(v: &[f32]) -> Vec<f32> {
    let n = dot(v, v).sqrt();
    if n > 0.0 {
        v.iter().map(|x| x / n).collect()
    } else {
        v.to_vec()
    }
}

/// Somme pondérée `acc += v × w`.
fn add_scaled(acc: &mut Vec<f32>, v: &[f32], w: f64) {
    if acc.len() != v.len() {
        *acc = vec![0.0; v.len()];
    }
    for (a, x) in acc.iter_mut().zip(v) {
        *a += x * w as f32;
    }
}

/// Voix connue : somme pondérée des empreintes (sa direction est le centre).
#[derive(Debug, Clone, PartialEq)]
struct Voice {
    sum: Vec<f32>,
    /// Durée de parole totale (s).
    seconds: f64,
}

/// Groupe de prises de parole d'un tronçon.
struct Group {
    members: Vec<usize>,
    sum: Vec<f32>,
    seconds: f64,
}

/// Voix entendues dans un match.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoiceRegistry {
    voices: Vec<Voice>,
    /// Étiquettes déjà données, par tronçon (une reprise les retrouve telles quelles).
    chunks: HashMap<usize, Vec<Option<u32>>>,
}

impl VoiceRegistry {
    /// Nombre de voix connues.
    pub fn len(&self) -> usize {
        self.voices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    /// Voix connue la plus proche et sa ressemblance.
    fn nearest(&self, v: &[f32]) -> Option<(u32, f32)> {
        self.voices
            .iter()
            .enumerate()
            .map(|(k, s)| (k as u32, dot(&normed(&s.sum), v)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn centers(&self) -> Vec<Vec<f32>> {
        self.voices.iter().map(|v| normed(&v.sum)).collect()
    }

    /// Écarter les prises ambiguës, même si les deux scores sont élevés.
    fn confident_voice(centers: &[Vec<f32>], e: &[f32], minimum: f32) -> Option<u32> {
        let (mut best, mut score, mut other) = (0, 0.0_f32, 0.0_f32);
        for (i, center) in centers.iter().enumerate() {
            let sim = dot(center, e);
            if sim > score {
                (best, score, other) = (i as u32, sim, score);
            } else {
                other = other.max(sim);
            }
        }
        (score >= minimum && score - other >= 0.12).then_some(best)
    }

    fn feed(&mut self, k: u32, center: &[f32], seconds: f64) {
        let voice = &mut self.voices[k as usize];
        add_scaled(&mut voice.sum, center, seconds.min(MAX_WEIGHT));
        voice.seconds += seconds;
    }

    /// Voix (n°) de chaque prise de parole du tronçon `chunk` ; `None` : voix
    /// non reconnue. Un tronçon déjà étiqueté garde ses étiquettes.
    pub fn label_chunk(&mut self, chunk: usize, turns: &[VoiceTurn]) -> Vec<Option<u32>> {
        if let Some(l) = self.chunks.get(&chunk).filter(|l| l.len() == turns.len()) {
            return l.clone();
        }
        let embs: Vec<Vec<f32>> = turns.iter().map(|t| normed(&t.emb)).collect();
        let mut labels: Vec<Option<u32>> = vec![None; turns.len()];

        // 1. Regroupement des prises de parole fiables du tronçon.
        let mut groups: Vec<Group> = turns
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.emb.is_empty() && t.duration() >= RELIABLE_SEC)
            .map(|(i, t)| {
                let mut sum = Vec::new();
                add_scaled(&mut sum, &embs[i], t.duration());
                Group {
                    members: vec![i],
                    sum,
                    seconds: t.duration(),
                }
            })
            .collect();
        loop {
            let centers: Vec<Vec<f32>> = groups.iter().map(|g| normed(&g.sum)).collect();
            let mut best: Option<(usize, usize, f32)> = None;
            for i in 0..groups.len() {
                for j in i + 1..groups.len() {
                    let s = dot(&centers[i], &centers[j]);
                    if best.is_none_or(|b| s > b.2) {
                        best = Some((i, j, s));
                    }
                }
            }
            let Some((i, j, _)) = best.filter(|b| b.2 >= LOCAL_SIM) else {
                break;
            };
            let g = groups.remove(j);
            let into = &mut groups[i];
            into.members.extend(g.members);
            add_scaled(&mut into.sum, &g.sum, 1.0);
            into.seconds += g.seconds;
        }

        // 2. Rattachement aux voix connues, les groupes les plus longs d'abord.
        groups.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
        for g in &groups {
            let center = normed(&g.sum);
            let voice = match self.nearest(&center) {
                Some((k, s)) if s >= KNOWN_SIM => Some(k),
                _ if g.seconds >= NEW_VOICE_SEC => {
                    self.voices.push(Voice {
                        sum: Vec::new(),
                        seconds: 0.0,
                    });
                    Some(self.voices.len() as u32 - 1)
                }
                _ => None,
            };
            if let Some(k) = voice {
                self.feed(k, &center, g.seconds);
                for &m in &g.members {
                    labels[m] = Some(k);
                }
            }
        }

        // 3. Prises de parole courtes (ou restées sans voix) : la plus proche.
        let centers = self.centers();
        for (i, e) in embs.iter().enumerate() {
            if labels[i].is_none() && !e.is_empty() {
                labels[i] = Self::confident_voice(&centers, e, 0.40);
            }
        }
        self.chunks.insert(chunk, labels.clone());
        labels
    }

    /// Forme gardée sur disque (`voices.json`).
    pub fn to_json(&self) -> Value {
        let round = |v: &[f32]| -> Vec<f64> {
            v.iter()
                .map(|x| (f64::from(*x) * 10_000.0).round() / 10_000.0)
                .collect()
        };
        let mut chunks: Vec<(&usize, &Vec<Option<u32>>)> = self.chunks.iter().collect();
        chunks.sort_by_key(|(k, _)| **k);
        json!({
            "voices": self.voices.iter().map(|v| json!({ "sum": round(&v.sum), "seconds": v.seconds })).collect::<Vec<_>>(),
            "chunks": chunks.into_iter().map(|(k, l)| json!({ "index": k, "labels": l })).collect::<Vec<_>>(),
        })
    }

    /// Lecture tolérante : un fichier illisible donne un registre vide.
    pub fn from_json(v: &Value) -> VoiceRegistry {
        let voices = v
            .get("voices")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        let sum = x
                            .get("sum")?
                            .as_array()?
                            .iter()
                            .map(|f| f.as_f64().map(|f| f as f32))
                            .collect::<Option<Vec<f32>>>()?;
                        Some(Voice {
                            sum,
                            seconds: x.get("seconds")?.as_f64()?,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let n = voices.len() as u64;
        let chunks = v
            .get("chunks")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        let index = usize::try_from(x.get("index")?.as_u64()?).ok()?;
                        let labels = x
                            .get("labels")?
                            .as_array()?
                            .iter()
                            .map(|l| match l {
                                Value::Null => Some(None),
                                l => l.as_u64().filter(|k| *k < n).map(|k| Some(k as u32)),
                            })
                            .collect::<Option<Vec<Option<u32>>>>()?;
                        Some((index, labels))
                    })
                    .collect()
            })
            .unwrap_or_default();
        VoiceRegistry { voices, chunks }
    }
}

// ---------------------------------------------------------------- voix du doublage

/// Nombre maximal de voix d'un doublage (une par commentateur).
pub const DUB_MAX_VOICES: usize = 4;
/// Durée de parole cumulée (s) sous laquelle une voix du registre est un
/// petit groupe : rattaché à la voix connue la plus proche.
pub const DUB_SMALL_SEC: f64 = 8.0;
/// Ressemblance minimale pour fondre deux voix du registre en un seul
/// commentateur du doublage : plus basse que [`KNOWN_SIM`] (le registre
/// sépare à 0,5 à l'échelle d'un tronçon ; une même personne parlant d'un
/// ton différent, ou sous la foule, tombe autour de 0,35 à 0,5).
pub const DUB_MERGE_SIM: f32 = 0.40;

/// Correspondance voix du registre → commentateur du doublage (0 = celui
/// qui parle le plus, 1, 2, 3). Une voix déjà rattachée ne change plus : une
/// même personne garde sa voix tout le match.
pub type DubSpeakerMap = std::collections::BTreeMap<u32, u32>;

impl VoiceRegistry {
    /// Étiquettes (voix du registre) des prises de parole du tronçon `chunk`.
    pub fn chunk_labels(&self, chunk: usize) -> Option<&[Option<u32>]> {
        self.chunks.get(&chunk).map(Vec::as_slice)
    }

    /// Durée de parole cumulée d'une voix du registre (s).
    pub fn voice_seconds(&self, k: u32) -> f64 {
        self.voices.get(k as usize).map_or(0.0, |v| v.seconds)
    }

    /// Seconde écoute au doublage, lorsque le registre est plus riche.
    /// Conserver les réactions brèves déjà attribuées. Une prise assez longue
    /// peut changer de numéro si le registre enrichi identifie nettement un
    /// autre locuteur. Le doublage et le choix des extraits doivent s'accorder.
    pub(crate) fn dub_labels(&self, chunk: usize, turns: &[VoiceTurn]) -> Option<Vec<Option<u32>>> {
        let labels = self
            .chunk_labels(chunk)
            .filter(|l| l.len() == turns.len())?;
        let centers = self.centers();
        Some(
            labels
                .iter()
                .zip(turns)
                .map(|(label, turn)| {
                    if turn.emb.is_empty() {
                        None
                    } else if turn.duration() < RELIABLE_SEC && label.is_some() {
                        *label
                    } else {
                        let minimum = if label.is_some() { KNOWN_SIM } else { 0.40 };
                        Self::confident_voice(&centers, &normed(&turn.emb), minimum).or(*label)
                    }
                })
                .collect(),
        )
    }

    /// Empreinte du commentateur, pondérée par la durée de ses prises de parole.
    fn dub_center(&self, map: &DubSpeakerMap, speaker: u32) -> Vec<f32> {
        let mut acc = Vec::new();
        for (k, _) in map.iter().filter(|(_, s)| **s == speaker) {
            if let Some(v) = self.voices.get(*k as usize) {
                add_scaled(&mut acc, &normed(&v.sum), v.seconds.max(0.1));
            }
        }
        normed(&acc)
    }

    /// Une même voix peut obtenir plusieurs numéros, par exemple sous les cris
    /// de la salle. À ressemblance égale, préférer le commentateur principal.
    pub(crate) fn dub_alternatives(
        &self,
        map: &DubSpeakerMap,
        speaker: u32,
        mut slots: Vec<u32>,
    ) -> Vec<u32> {
        let target = self.dub_center(map, speaker);
        slots.retain(|s| *s != speaker);
        slots.sort_unstable();
        slots.dedup();
        let mut scores: Vec<_> = slots
            .into_iter()
            .map(|s| (s, dot(&self.dub_center(map, s), &target)))
            .collect();
        scores.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        scores.into_iter().map(|(s, _)| s).collect()
    }

    /// Regroupe les voix du registre en au plus `max` commentateurs, sur tout
    /// le match : les voix assez parlantes (≥ [`DUB_SMALL_SEC`]) d'abord, la
    /// plus bavarde en premier ; chacune rejoint le commentateur qui lui
    /// ressemble (≥ [`DUB_MERGE_SIM`]), sinon en devient un nouveau tant qu'il
    /// reste de la place. Les petits groupes, et tout ce qui ne trouve pas de
    /// place, rejoignent le commentateur le plus proche. `prev` : rattachements
    /// déjà faits, jamais défaits ; seules les voix nouvelles sont placées.
    pub fn dub_speakers(&self, prev: &DubSpeakerMap, max: usize) -> DubSpeakerMap {
        if self.is_empty() {
            return prev.clone();
        }
        let mut map = prev.clone();
        map.retain(|k, _| (*k as usize) < self.voices.len());
        let mut order: Vec<u32> = (0..self.voices.len() as u32)
            .filter(|k| !map.contains_key(k))
            .collect();
        order.sort_by(|a, b| {
            self.voice_seconds(*b)
                .total_cmp(&self.voice_seconds(*a))
                .then(a.cmp(b))
        });
        for k in order {
            let v = &self.voices[k as usize];
            let c = normed(&v.sum);
            let count = map.values().copied().max().map_or(0, |m| m as usize + 1);
            let nearest = (0..count as u32)
                .map(|s| (s, dot(&self.dub_center(&map, s), &c)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let target = match nearest {
                Some((s, sim)) if sim >= DUB_MERGE_SIM => s,
                // La deuxième voix distincte peut ne faire qu'une intervention
                // de 4 à 8 s au début. La rattacher à la première serait définitif.
                Some((_, sim))
                    if (count == 1 || sim < 0.25) && v.seconds >= NEW_VOICE_SEC && count < max =>
                {
                    count as u32
                }
                _ if v.seconds >= DUB_SMALL_SEC && count < max => count as u32,
                Some((s, _)) => s,
                None => 0,
            };
            map.insert(k, target);
        }
        map
    }
}

/// Voix de chaque mot : celle de la prise de parole qui contient son milieu
/// (les prises de parole sont faites des mots eux-mêmes, à 0,1 s près).
fn word_voice(w: &AsrWord, turns: &[VoiceTurn], labels: &[Option<u32>]) -> Option<u32> {
    let mid = (w.start + w.end) / 2.0;
    if turns
        .iter()
        .any(|t| t.emb.is_empty() && mid >= t.start && mid < t.end)
    {
        return None;
    }
    turns
        .iter()
        .zip(labels)
        .filter(|(t, _)| !t.emb.is_empty())
        .filter(|(t, _)| mid >= t.start - 0.1 && mid <= t.end + 0.1)
        .min_by(|(a, _), (b, _)| {
            let d = |t: &VoiceTurn| (t.start - mid).max(mid - t.end).max(0.0);
            d(a).total_cmp(&d(b))
        })
        .and_then(|(_, l)| *l)
}

/// Le transcript d'un tronçon, chaque mot (au niveau supérieur et imbriqué)
/// annoté de sa voix (`speaker`).
pub fn with_voices(t: &Transcript, labels: &[Option<u32>]) -> Transcript {
    if t.voices.is_empty() || labels.len() != t.voices.len() {
        return t.clone();
    }
    let tag = |w: &AsrWord| AsrWord {
        speaker: word_voice(w, &t.voices, labels),
        ..w.clone()
    };
    let mut out = t.clone();
    out.words = t.words.iter().map(tag).collect();
    for s in &mut out.segments {
        if let Some(ws) = &s.words {
            s.words = Some(ws.iter().map(tag).collect());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Empreinte « pure » de la voix `k` (axe k), un peu bruitée par `noise` sur l'axe 7.
    fn emb(k: usize, noise: f32) -> Vec<f32> {
        let mut v = vec![0.0; 8];
        v[k] = 1.0;
        v[7] = noise;
        v
    }

    fn turn(start: f64, end: f64, k: usize) -> VoiceTurn {
        VoiceTurn {
            start,
            end,
            emb: emb(k, 0.2),
        }
    }

    #[test]
    fn deux_commentateurs_gardent_leur_numero_d_un_troncon_a_l_autre() {
        let mut r = VoiceRegistry::default();
        let a = r.label_chunk(
            0,
            &[turn(0.0, 3.0, 0), turn(3.2, 6.0, 1), turn(6.5, 9.0, 0)],
        );
        assert_eq!(a, vec![Some(0), None, Some(0)]); // voix 1 : 2,8 s, trop peu pour une nouvelle voix
        let b = r.label_chunk(5, &[turn(0.0, 4.5, 1), turn(5.0, 7.0, 0)]);
        assert_eq!(b, vec![Some(1), Some(0)]);
        // Le tronçon 0 repris tel quel ; un tronçon fait plus tard reconnaît les deux voix.
        assert_eq!(
            r.label_chunk(
                0,
                &[turn(0.0, 3.0, 0), turn(3.2, 6.0, 1), turn(6.5, 9.0, 0)]
            ),
            a
        );
        assert_eq!(
            r.label_chunk(2, &[turn(0.0, 2.0, 1), turn(2.1, 2.6, 0)]),
            vec![Some(1), Some(0)]
        );
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn le_chevauchement_ne_cree_pas_de_voix_et_une_interjection_peut_etre_reconnue_apres() {
        let mut r = VoiceRegistry::default();
        let mix = VoiceTurn::from_json(&json!({"start":1,"end":6,"overlap":true})).unwrap();
        assert_eq!(VoiceTurn::from_json(&mix.to_json()).unwrap(), mix);
        let turns = [turn(0.0, 0.9, 1), mix];
        assert_eq!(r.label_chunk(0, &turns), [None, None]);
        assert!(r.is_empty());
        r.label_chunk(1, &[turn(0.0, 5.0, 0), turn(5.0, 9.5, 1)]);
        assert_eq!(r.dub_labels(0, &turns).unwrap(), [Some(1), None]);
        assert_eq!(r.chunk_labels(0).unwrap(), [None, None]);
        let map = r.dub_speakers(&DubSpeakerMap::new(), 4);
        assert_ne!(map[&0], map[&1]);
        let mut both = emb(0, 0.0);
        both[1] = 1.0;
        assert_eq!(
            VoiceRegistry::confident_voice(&r.centers(), &normed(&both), 0.40),
            None
        );
    }

    #[test]
    fn voix_inconnue_et_breve_reste_sans_numero() {
        let mut r = VoiceRegistry::default();
        r.label_chunk(0, &[turn(0.0, 5.0, 0)]);
        assert_eq!(
            r.label_chunk(1, &[turn(0.0, 1.5, 3), turn(2.0, 2.5, 3)]),
            vec![None, None]
        );
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn registre_relu_a_l_identique() {
        let mut r = VoiceRegistry::default();
        r.label_chunk(0, &[turn(0.0, 5.0, 0), turn(5.5, 10.0, 1)]);
        r.label_chunk(3, &[turn(0.0, 0.5, 2)]);
        let back =
            VoiceRegistry::from_json(&serde_json::from_str(&r.to_json().to_string()).unwrap());
        assert_eq!(back.len(), 2);
        assert_eq!(back.chunks, r.chunks);
        assert_eq!(
            VoiceRegistry::from_json(&json!("abîmé")),
            VoiceRegistry::default()
        );
    }

    #[test]
    fn chaque_mot_prend_la_voix_de_sa_prise_de_parole() {
        let t = Transcript {
            words: vec![
                AsrWord::new(" Curry", 0.0, 0.4),
                AsrWord::new(" for", 0.5, 0.7),
                AsrWord::new(" three!", 0.8, 1.2),
                AsrWord::new(" What", 3.0, 3.3),
                AsrWord::new(" a", 9.0, 9.1),
            ],
            voices: vec![turn(0.0, 1.2, 0), turn(3.0, 3.3, 1), turn(9.0, 9.1, 2)],
            ..Default::default()
        };
        let out = with_voices(&t, &[Some(0), Some(1), None]);
        let v: Vec<Option<u32>> = out.words.iter().map(|w| w.speaker).collect();
        assert_eq!(v, vec![Some(0), Some(0), Some(0), Some(1), None]);
        // Étiquettes absentes ou incomplètes : transcript inchangé.
        assert_eq!(with_voices(&t, &[Some(0)]), t);
    }

    #[test]
    fn lecture_tolerante_des_empreintes() {
        let v = parse_voices(Some(&json!([
            { "start": 0.5, "end": 2, "emb": [0.1, 0.2] },
            { "start": 1, "emb": [0.1] },
            { "start": 1, "end": 2, "emb": [] },
            "x"
        ])));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].emb, vec![0.1, 0.2]);
        assert!(parse_voices(None).is_empty());
    }

    #[test]
    fn deux_presentateurs_restent_distincts_apres_une_premiere_reponse_courte() {
        let mut r = VoiceRegistry::default();
        let mut reply = turn(15., 20., 1);
        reply.emb[0] = 0.30;
        assert_eq!(
            r.label_chunk(0, &[turn(0., 14., 0), reply.clone()]),
            [Some(0), Some(1)]
        );
        let first = r.dub_speakers(&DubSpeakerMap::new(), DUB_MAX_VOICES);
        assert_eq!(first[&1], 1);
        r.label_chunk(1, &[turn(0., 32., 1)]);
        assert_eq!(r.dub_speakers(&first, DUB_MAX_VOICES), first);
        // Une ancienne attribution erronée ne doit pas contaminer le clone.
        r.chunks.insert(2, vec![Some(0), Some(0), None]);
        let turns = [reply, turn(21., 21.4, 1), turn(22., 26., 0)];
        assert_eq!(
            r.dub_labels(2, &turns).unwrap(),
            [Some(1), Some(0), Some(0)]
        );
        assert_eq!(r.chunk_labels(2).unwrap(), [Some(0), Some(0), None]);
    }

    #[test]
    fn sans_extrait_le_clone_le_plus_proche_passe_avant_le_principal() {
        let mut r = VoiceRegistry::default();
        for (sum, seconds) in [(emb(0, 0.1), 60.0), (emb(1, 0.1), 40.0), (emb(1, 0.8), 9.0)] {
            r.voices.push(Voice { sum, seconds });
        }
        let map = DubSpeakerMap::from([(0, 0), (1, 1), (2, 2)]);
        assert_eq!(r.dub_alternatives(&map, 2, vec![0, 1, 2, 1]), [1, 0]);
        // Sans empreinte, l'ordre reste stable même si le registre a été élagué.
        assert_eq!(
            VoiceRegistry::default().dub_alternatives(&map, 2, vec![1, 0, 2]),
            [0, 1]
        );
    }

    #[test]
    fn regroupement_du_doublage_borne_a_quatre_voix_et_rattache_les_petits_groupes() {
        // 3 personnes (axes 0, 1, 2) éclatées en 7 voix du registre.
        let mut r = VoiceRegistry::default();
        let mut push = |k: usize, noise: f32, sec: f64| {
            let v = emb(k, noise);
            r.voices.push(Voice {
                sum: normed(&v).iter().map(|x| x * sec as f32).collect(),
                seconds: sec,
            });
        };
        push(0, 0.1, 60.0);
        push(1, 0.1, 40.0);
        push(0, 0.5, 12.0); // même personne que la 0, autre ton
        push(2, 0.1, 20.0);
        push(1, 0.6, 3.0); // petit groupe de la 1
        push(2, 0.2, 2.0); // petit groupe de la 2
        push(5, 0.1, 1.5); // petit groupe inconnu : rattaché au plus proche
        let m = r.dub_speakers(&DubSpeakerMap::new(), DUB_MAX_VOICES);
        assert_eq!(m[&0], 0);
        assert_eq!(m[&1], 1);
        assert_eq!(m[&2], 0, "même personne que la voix 0");
        assert_eq!(m[&3], 2);
        assert_eq!(m[&4], 1);
        assert_eq!(m[&5], 2);
        assert!(m.values().all(|s| *s < 4));
        // Pas plus de `max` commentateurs : les suivants rejoignent le plus proche.
        let m2 = r.dub_speakers(&DubSpeakerMap::new(), 2);
        assert!(m2.values().all(|s| *s < 2));
        // Rattachements déjà faits : jamais défaits, même si le registre change.
        let mut prev = DubSpeakerMap::new();
        prev.insert(0, 3);
        let m3 = r.dub_speakers(&prev, DUB_MAX_VOICES);
        assert_eq!(m3[&0], 3);
    }
}
