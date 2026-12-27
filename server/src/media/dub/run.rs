//! Exécution d'un travail de doublage : les tronçons traduits pas encore
//! doublés (ou retraduits depuis), à partir de la position du spectateur,
//! chacun publié dès qu'il est monté. Le moteur de voix est ouvert au premier
//! besoin et fermé à la fin, sur erreur ou quand le travail cède la place
//! (la carte graphique est alors rendue).

use super::refs::{pick_reference, RefWord};
use super::stats::{dub_stats_key, DubStats};
use super::text::{
    cues_signature, fit_at, group_cues, next_dub_chunk, speech_ranges, CLIP_GAP_SEC, SLOT_TAIL_SEC,
};
use super::{
    clock, dub_dir, erase_files, short, AssembleClip, Dub, DubControl, DubDeps, DubFailureKind,
    DubJob, DubOutcome, DubProgress, DubProgressFn, DubYield,
};
use crate::commentary_db::{self as cdb, commentary_key, CommentaryChunkRow, CommentaryCueRow};
use crate::dub_db::{self as ddb, DubChunkInput};
use crate::media::abort::AbortSignal;
use crate::media::audio::{ExtractOptions, SourceHeaders};
use crate::media::commentary::{
    audio_sources, chunk_words, work_dir, ChunkPlan, ExtractRequest, StreamInfo, CHUNK_OVERLAP_SEC,
};
use crate::media::commentary_cues::parse_verbose_json;
use crate::media::voice_ai::{VoiceError, VoiceSession};
use crate::media::voice_minimax::MiniMaxVoice;
use crate::media::voices::{with_voices, DubSpeakerMap, VoiceRegistry, DUB_MAX_VOICES};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

// ---------------------------------------------------------------- état des voix

/// Voix d'un commentateur du doublage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceDef {
    /// `clone` : clonée sur un extrait du commentateur ; `preset` : voix de la
    /// bibliothèque ; `minimax` : voix du catalogue MiniMax.
    pub kind: String,
    /// `clone` : fichier de l'extrait (relatif au dossier du doublage) et ses bornes dedans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub text: String,
    /// `clone` : bornes de l'extrait dans la vidéo (pour le refaire si le fichier disparaît).
    #[serde(default)]
    pub at: [f64; 2],
    /// `preset`, `minimax` : genre et nom de la voix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Commentateurs d'un doublage (colonne `speakers` de `dub_tracks`) : voix du
/// registre → commentateur, et la voix de chaque commentateur. Gardé en base :
/// une même personne garde sa voix tout le match, d'une reprise à l'autre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DubSpeakers {
    #[serde(default)]
    pub map: BTreeMap<u32, u32>,
    #[serde(default)]
    pub voices: BTreeMap<u32, VoiceDef>,
    /// Numéro sans extrait fiable → clone du match utilisé pour ses répliques.
    /// Séparé de la carte des empreintes pour ne pas mélanger les références.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reuse: BTreeMap<u32, u32>,
    /// Conserver le mode au fil des reprises, y compris pour un commentateur
    /// identifié plus tard. Les pistes antérieures utilisent le mode original.
    #[serde(default)]
    pub duo: bool,
    /// Voix MiniMax, gardées de la même façon.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub minimax: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pronunciations: String,
}

impl DubSpeakers {
    /// Si le dossier de transcription a été élagué, les numéros de locuteurs
    /// restent dans les sous-titres. Réserver les voix libres aux personnes
    /// qui parlent le plus, sur tout le match, en gardant la carte déjà publiée.
    fn use_cue_labels(&mut self, cues: &[CommentaryCueRow]) {
        let mut seconds = BTreeMap::<u32, f64>::new();
        for cue in cues.iter().filter(|c| c.untranslated == 0) {
            let Some(label) = cue.speaker.and_then(|s| u32::try_from(s).ok()) else {
                continue;
            };
            if !self.map.contains_key(&label) {
                let end = cue.speech_end_ts.unwrap_or(cue.end_ts);
                *seconds.entry(label).or_default() += (end - cue.start_ts).max(0.0);
            }
        }
        let mut order: Vec<_> = seconds.into_iter().collect();
        order.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
        let free: Vec<_> = (0..DUB_MAX_VOICES as u32)
            .filter(|slot| !self.map.values().any(|sp| sp == slot))
            .collect();
        for ((label, _), slot) in order.into_iter().zip(free) {
            self.map.insert(label, slot);
        }
    }

    fn voice_slot(&self, speaker: u32) -> u32 {
        self.reuse.get(&speaker).copied().unwrap_or(speaker)
    }

    /// Lecture tolérante : un état illisible repart de zéro.
    pub fn parse(raw: &str) -> DubSpeakers {
        serde_json::from_str(raw).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }

    /// Voix pour le manifeste : numéro du commentateur → description.
    pub fn labels(&self) -> Vec<(String, String)> {
        self.voices
            .iter()
            .map(|(s, v)| {
                let what = if v.kind == "clone" {
                    "voix clonée".to_string()
                } else {
                    format!(
                        "voix {}{}",
                        if v.kind == "minimax" {
                            "MiniMax"
                        } else {
                            "standard"
                        },
                        v.gender
                            .as_deref()
                            .map(|g| if g == "female" {
                                " (femme)"
                            } else {
                                " (homme)"
                            })
                            .unwrap_or("")
                    )
                };
                (s.to_string(), format!("Commentateur {} : {what}", s + 1))
            })
            .collect()
    }
}

/// Clé de la voix d'un commentateur chez le moteur.
fn voice_key(match_id: i64, speaker: u32) -> String {
    format!("m{match_id}-s{speaker}")
}

// ---------------------------------------------------------------- travail

/// Tronçon traduit publié, ses sous-titres, et s'il est déjà doublé (à jour).
struct PlannedChunk {
    idx: i64,
    keep_from: f64,
    /// Fin de la zone du tronçon ; +∞ pour le dernier.
    keep_to: f64,
    /// Derniers mots du tronçon précédent, sans le silence en fin de fichier.
    previous_speech_end: Option<f64>,
    cues: Vec<CommentaryCueRow>,
    sig: String,
    done: bool,
}

/// Fin anormale d'un travail.
enum Stop {
    Yield(DubYield),
    NoFrench,
    NoClone,
    Stream(String),
    Voice(String),
    Other(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Self {
        Stop::Other(e)
    }
}

fn check_aborted(signal: &AbortSignal) -> Result<(), Stop> {
    if signal.is_aborted() {
        Err(Stop::Other("travail interrompu".into()))
    } else {
        Ok(())
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Panne du moteur (processus mort, mémoire de la carte) plutôt que de la réplique.
fn is_voice_outage(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("moteur de voix")
        || l.contains("session des voix")
        || l.contains("out of memory")
        || l.contains("cuda")
}

/// Échec qui arrête le travail ; `None` : il ne concerne que la réplique.
fn voice_stop(e: &VoiceError) -> Option<Stop> {
    match e {
        VoiceError::Quota(wait) => Some(Stop::Yield(DubYield::Quota(*wait))),
        VoiceError::Refused(m) => Some(Stop::Other(m.clone())),
        VoiceError::Outage(m) => Some(Stop::Voice(short(m))),
        e if is_voice_outage(&e.message()) => Some(Stop::Voice(short(&e.message()))),
        _ => None,
    }
}

/// Mots et tours de parole (début, fin, voix) d'un match.
type RefData = (Vec<RefWord>, Vec<(f64, f64, Option<u32>)>);

struct Work<'a> {
    dub: &'a Dub,
    job: &'a DubJob,
    deps: &'a DubDeps,
    ctl: &'a DubControl,
    signal: AbortSignal,
    progress: DubProgressFn,
    ok_id: String,
    dir: PathBuf,
    tmp: PathBuf,
    state: DubSpeakers,
    pronunciations: super::Pronunciations,
    session: Option<VoiceSession>,
    /// Commentateurs dont la voix est chargée dans le moteur de cette session.
    ready: HashSet<u32>,
    stream: Option<StreamInfo>,
    /// Même instantané pour attribuer les répliques et prélever les références.
    registry: VoiceRegistry,
    analyzed: Vec<CommentaryChunkRow>,
    refs: RefData,
    /// Les mêmes applaudissements ne doivent pas faire réessayer un extrait
    /// à chaque nouveau tronçon publié par la traduction.
    rejected: Vec<(f64, f64)>,
    dubbed: usize,
    overruns: usize,
    failed_cues: usize,
    total: f64,
    current: DubProgress,
    stats: DubStats,
}

impl Work<'_> {
    fn report(&mut self, p: DubProgress) {
        self.current = p.clone();
        (self.progress)(p);
    }

    fn step(&mut self, text: &str) {
        let p = DubProgress {
            step: Some(text.to_string()),
            ..self.current.clone()
        };
        self.report(p);
    }

    fn yield_check(&self) -> Result<(), Stop> {
        match (self.ctl.yield_reason)() {
            Some(why) => Err(Stop::Yield(why)),
            None => Ok(()),
        }
    }

    async fn open_session(&mut self) -> Result<VoiceSession, Stop> {
        if let Some(s) = &self.session {
            return Ok(s.clone());
        }
        if self.state.minimax {
            let settings = self.dub.db().with(crate::settings::Settings::load)?;
            let key = crate::settings::minimax_api_key(&settings).ok_or_else(|| {
                Stop::Other("clé MiniMax absente : ajoutez-la dans les Paramètres".into())
            })?;
            let s = VoiceSession::minimax(MiniMaxVoice::new(
                key,
                crate::settings::minimax_api_url(),
                self.takes_dir(),
            ));
            self.session = Some(s.clone());
            self.ready.clear();
            return Ok(s);
        }
        self.step("démarrage du moteur de voix");
        let s = match (self.deps.open_voice)(self.signal.clone()).await {
            Ok(s) => s,
            Err(e) => {
                check_aborted(&self.signal)?;
                return Err(Stop::Voice(short(&e)));
            }
        };
        self.dub.log(&format!(
            "[doublage] match {} : moteur de voix prêt",
            self.job.match_id
        ));
        self.session = Some(s.clone());
        self.ready.clear();
        Ok(s)
    }

    /// Prises MiniMax payées dont le tronçon n'est pas encore publié.
    fn takes_dir(&self) -> PathBuf {
        self.dir.join("prises")
    }

    async fn close_session(&mut self) {
        if let Some(s) = self.session.take() {
            s.close().await;
        }
    }

    /// Audio d'une plage de la vidéo (son seul DASH, toutes les sources HLS/MP4,
    /// puis une re-résolution du flux).
    async fn extract(&mut self, start: f64, length: f64, out: &str) -> Result<(), Stop> {
        let mut last_err = String::new();
        let headers = SourceHeaders {
            user_agent: Some(crate::http::BROWSER_UA.into()),
            referer: Some(crate::okru::OK_REFERER.into()),
        };
        for round in 0..2 {
            if self.stream.is_none() || round == 1 {
                match (self.deps.resolve_stream)(self.ok_id.clone(), round == 1).await {
                    Ok(st) => self.stream = Some(st),
                    Err(e) => {
                        last_err = format!("résolution du flux : {}", short(&e));
                        continue;
                    }
                }
            }
            let req = |url: String, signal: &AbortSignal| ExtractRequest {
                source_url: url,
                start,
                length,
                out_file: out.to_string(),
                options: ExtractOptions {
                    headers: headers.clone(),
                    signal: Some(signal.clone()),
                    timeout: None,
                },
            };
            let dash = self.stream.as_ref().and_then(|st| st.dash_url.clone());
            if let (Some(ed), Some(mpd)) = (&self.deps.extract_dash, dash) {
                check_aborted(&self.signal)?;
                match ed(req(mpd, &self.signal)).await {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = short(&e),
                }
            }
            let sources = self.stream.as_ref().map(audio_sources).unwrap_or_default();
            if sources.is_empty() {
                last_err = "aucune source audio (ni HLS ni MP4)".into();
            }
            for src in sources.iter().take(3) {
                check_aborted(&self.signal)?;
                match (self.deps.extract)(req(src.url.clone(), &self.signal)).await {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = short(&e),
                }
            }
        }
        Err(Stop::Stream(last_err))
    }

    // ------------------------------------------------------------ voix des commentateurs

    /// Les empreintes deviennent plus fiables à mesure que la traduction progresse.
    /// Une voix empruntée faute d'extrait doit pouvoir retrouver son propre timbre,
    /// y compris quand une ancienne piste est reprise.
    fn assign_speakers(&mut self, chunks: &[CommentaryChunkRow], cues: &mut [CommentaryCueRow]) {
        if self.analyzed != chunks {
            self.registry = load_registry(&self.ok_id);
            self.state.reuse.clear();
            if self.registry.is_empty() {
                self.state.use_cue_labels(cues);
            } else {
                self.state.map = self.registry.dub_speakers(&self.state.map, DUB_MAX_VOICES);
            }
            self.refs = collect_words(chunks, &self.ok_id, &self.registry, &self.state.map);
            self.analyzed = chunks.to_vec();
        }
        let mut turns = self.refs.1.as_slice();
        for cue in cues {
            let known = cue
                .speaker
                .and_then(|s| u32::try_from(s).ok())
                .and_then(|k| self.state.map.get(&k).copied());
            while turns.first().is_some_and(|t| t.1 <= cue.start_ts) {
                turns = &turns[1..];
            }
            cue.speaker = speaker_during(cue, known, turns).map(i64::from);
        }
    }

    /// Le choix ne dépend pas de la première réplique lue. Un saut peut faire
    /// rencontrer le locuteur sans extrait avant le commentateur principal.
    async fn ensure_voice(&mut self, speaker: u32) -> Result<u32, Stop> {
        let sp = self.state.voice_slot(speaker);
        if self.ready.contains(&sp) {
            return Ok(sp);
        }
        // Préférer un clone déjà utilisé. Sinon chercher une référence parmi
        // les autres locuteurs du match, même dans les tronçons à venir.
        let slots = self
            .state
            .voices
            .keys()
            .chain(self.state.map.values())
            .copied()
            .filter(|s| !self.state.reuse.contains_key(s))
            .collect();
        let mut candidates = self.registry.dub_alternatives(&self.state.map, sp, slots);
        candidates.sort_by_key(|s| !self.state.voices.contains_key(s));
        let mut failure = Stop::NoClone;
        for slot in std::iter::once(sp).chain(candidates) {
            match self.prepare_voice(slot).await {
                Ok(()) => {
                    if slot != sp {
                        self.state.reuse.insert(speaker, slot);
                        self.dub.log(&format!(
                            "[doublage] match {} : commentateur {} sans extrait fiable, reprise du clone {}",
                            self.job.match_id, speaker + 1, slot + 1
                        ));
                    }
                    return Ok(slot);
                }
                Err(Stop::NoClone)
                    if slot == sp
                        && sp <= 1
                        && self.state.map.values().any(|&v| v == sp)
                        && self.dub.commentary().running_match_id() == Some(self.job.match_id) =>
                {
                    // L'autre commentateur ne doit pas lire tout le début de match
                    // simplement parce que la première intervention est trop courte.
                    return Err(Stop::NoClone);
                }
                Err(Stop::NoClone) => {}
                // Un extrait du bon commentateur existe. Une panne réseau
                // temporaire ne doit pas lui donner la voix de son collègue.
                Err(e @ Stop::Stream(_)) if slot == sp => return Err(e),
                // Un autre clone peut déjà être sur disque. Sinon conserver
                // la relance réseau, même si les autres voix sont sans extrait.
                Err(e @ Stop::Stream(_)) => failure = e,
                Err(other) => return Err(other),
            }
        }
        Err(failure)
    }

    /// Les voix de bibliothèque sont réservées au choix explicite « Duo français ».
    async fn prepare_voice(&mut self, sp: u32) -> Result<(), Stop> {
        if self.ready.contains(&sp) {
            return Ok(());
        }
        let session = self.open_session().await?;
        let key = voice_key(self.job.match_id, sp);
        self.step(&format!(
            "préparation de la voix du commentateur {}",
            sp + 1
        ));
        if let Some(voice) = session.cast(&key, sp) {
            self.state.voices.insert(
                sp,
                VoiceDef {
                    kind: "minimax".into(),
                    file: None,
                    start: 0.0,
                    end: 0.0,
                    text: String::new(),
                    at: [0.0, 0.0],
                    gender: Some(voice.gender.into()),
                    name: Some(voice.id.into()),
                },
            );
            self.ready.insert(sp);
            return Ok(());
        }
        if self.state.duo {
            let gender = if sp.is_multiple_of(2) {
                "male"
            } else {
                "female"
            };
            let name = session
                .preset(&key, gender, Some(&self.signal))
                .await
                .map_err(|e| {
                    if is_voice_outage(&e.message()) {
                        Stop::Voice(short(&e.message()))
                    } else {
                        Stop::Other(format!(
                            "voix standard impossible : {}",
                            short(&e.message())
                        ))
                    }
                })?;
            self.dub.log(&format!(
                "[doublage] match {} : commentateur {} : voix standard {name} (duo français)",
                self.job.match_id,
                sp + 1
            ));
            self.state.voices.insert(
                sp,
                VoiceDef {
                    kind: "preset".into(),
                    file: None,
                    start: 0.0,
                    end: 0.0,
                    text: String::new(),
                    at: [0.0, 0.0],
                    gender: Some(gender.into()),
                    name: Some(name),
                },
            );
            self.ready.insert(sp);
            return Ok(());
        }
        if let Some(def) = self.state.voices.get(&sp).cloned() {
            let path = self.dir.join(def.file.as_deref().unwrap_or_default());
            if !path.exists() {
                // Extrait effacé : le refaire aux mêmes bornes dans la vidéo.
                self.make_reference(&def.at[0], &def.at[1], &path).await?;
            }
            match session
                .voice(
                    &key,
                    &s(&path),
                    def.start,
                    def.end,
                    &def.text,
                    Some(&self.signal),
                )
                .await
            {
                Ok(_) => {
                    self.ready.insert(sp);
                    return Ok(());
                }
                Err(e) => {
                    check_aborted(&self.signal)?;
                    if is_voice_outage(&e.message()) {
                        return Err(Stop::Voice(short(&e.message())));
                    }
                    self.dub.log_error(&format!(
                        "[doublage] match {} : voix du commentateur {} à refaire : {}",
                        self.job.match_id,
                        sp + 1,
                        short(&e.message())
                    ));
                    self.state.voices.remove(&sp);
                }
            }
        }
        // Un nom propre mal transcrit ou des applaudissements peuvent faire
        // refuser plusieurs prises. Ne jamais retenter deux fenêtres qui se recouvrent.
        for _ in 0..4 {
            let (words, turns) = &self.refs;
            let mut excluded;
            let candidates = if self.rejected.is_empty() {
                turns
            } else {
                excluded = turns.clone();
                excluded.extend(self.rejected.iter().map(|&(a, b)| (a, b, None)));
                &excluded
            };
            let Some(mut clip) = pick_reference(words, sp, candidates) else {
                break;
            };
            clip.end = super::refs::reference_end(&clip, words, sp, candidates);
            let file = format!("refs/s{sp}.ogg");
            let path = self.dir.join(&file);
            let (a, b) = self.make_reference(&clip.start, &clip.end, &path).await?;
            match session
                .voice(&key, &s(&path), a, b, &clip.text, Some(&self.signal))
                .await
            {
                Ok(_) => {
                    self.dub.log(&format!(
                        "[doublage] match {} : commentateur {} : voix clonée sur {} s ({})",
                        self.job.match_id,
                        sp + 1,
                        round1(clip.end - clip.start),
                        clock(clip.start)
                    ));
                    self.state.voices.insert(
                        sp,
                        VoiceDef {
                            kind: "clone".into(),
                            file: Some(file),
                            start: a,
                            end: b,
                            text: clip.text.clone(),
                            at: [clip.start, clip.end],
                            gender: None,
                            name: None,
                        },
                    );
                    self.ready.insert(sp);
                    return Ok(());
                }
                Err(e) => {
                    check_aborted(&self.signal)?;
                    if is_voice_outage(&e.message()) {
                        return Err(Stop::Voice(short(&e.message())));
                    }
                    self.dub.log_error(&format!(
                        "[doublage] match {} : commentateur {} : extrait refusé à {} ({})",
                        self.job.match_id,
                        sp + 1,
                        clock(clip.start),
                        short(&e.message())
                    ));
                    self.rejected.push((clip.start, clip.end));
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        Err(Stop::NoClone)
    }

    /// Extrait l'audio [`a`, `b`] de la vidéo (une seconde de marge de chaque
    /// côté) ; rend les bornes DANS le fichier (celles des mots, exactement).
    async fn make_reference(&mut self, a: &f64, b: &f64, out: &Path) -> Result<(f64, f64), Stop> {
        if let Some(d) = out.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let from = (a - 1.0).max(0.0);
        let length = ((b + 1.0 - from) * 10.0).ceil() / 10.0;
        let part = PathBuf::from(format!("{}.part.ogg", out.display()));
        self.extract(from, length, &s(&part)).await?;
        std::fs::rename(&part, out).map_err(|e| Stop::Other(e.to_string()))?;
        Ok((a - from, b - from))
    }

    // ------------------------------------------------------------ tronçons

    /// Double un tronçon et le publie (fichiers temporaires toujours effacés).
    async fn dub_chunk(
        &mut self,
        ch: &PlannedChunk,
        all_cues: &[CommentaryCueRow],
        rank: usize,
    ) -> Result<(), Stop> {
        let mut files: Vec<PathBuf> = Vec::new();
        let r = self.dub_chunk_files(ch, all_cues, rank, &mut files).await;
        for f in files {
            let _ = std::fs::remove_file(f);
        }
        r
    }

    async fn dub_chunk_files(
        &mut self,
        ch: &PlannedChunk,
        all_cues: &[CommentaryCueRow],
        rank: usize,
        files: &mut Vec<PathBuf>,
    ) -> Result<(), Stop> {
        let id = self.job.match_id;
        let cues = &ch.cues;
        struct Clip {
            file: String,
            at: f64,
            fitted: f64,
            tempo: f64,
            overrun: bool,
        }
        let mut clips: Vec<Clip> = Vec::new();
        let mut prev_end = ch.previous_speech_end.unwrap_or(f64::NEG_INFINITY);
        let mut failed = 0usize;
        let mut last_err = String::new();
        let mut used: Vec<u32> = Vec::new();
        let mut to_say = 0usize;
        if !cues.is_empty() {
            let speakers: Vec<_> = cues.iter().map(|c| c.speaker).collect();
            let groups = group_cues(cues, &speakers);
            to_say = groups.len();
            // Résoudre tout le tronçon avant le premier lot. Une voix qui arrive
            // tard doit aussi être disponible quand le moteur regroupe les lignes.
            let mut keys = Vec::with_capacity(groups.len());
            for group in &groups {
                let speaker = u32::try_from(group.speaker.unwrap_or(0)).unwrap_or(0);
                self.yield_check()?;
                check_aborted(&self.signal)?;
                keys.push(self.ensure_voice(speaker).await?);
            }
            let following: HashMap<_, _> = all_cues
                .windows(2)
                .map(|pair| (pair[0].seq, pair[1].start_ts))
                .collect();
            let mut pending = std::collections::VecDeque::new();
            let mut batching = true;
            for (said, g) in groups.iter().enumerate() {
                let first = &cues[g.idx[0]];
                let last_cue = &cues[g.idx[g.idx.len() - 1]];
                self.step(&format!("synthèse des répliques : {} / {to_say}", said + 1));
                self.yield_check()?;
                check_aborted(&self.signal)?;
                let sp = keys[said];
                if !used.contains(&sp) {
                    used.push(sp);
                }
                let session = self.open_session().await?;
                let out = self.tmp.join(format!("cue-{}.wav", first.seq));
                let next_start = following.get(&last_cue.seq).copied();
                let t0 = Instant::now();
                if pending.is_empty() && batching && session.batch_size > 0 {
                    let mut lines = Vec::new();
                    for (part, &who) in groups.iter().zip(&keys).skip(said).take(session.batch_size)
                    {
                        let seq = cues[part.idx[0]].seq;
                        let last = &cues[part.idx[part.idx.len() - 1]];
                        let next = following.get(&last.seq).copied();
                        let room = fit_at(0.0, part.start, part.end, next, prev_end).1.slot;
                        let path = self.tmp.join(format!("cue-{seq}.wav"));
                        lines.push(json!({
                            "key": voice_key(id, who), "out": s(&path),
                            "text": self.pronunciations.apply(super::text::spoken(part, room)), "slot": room,
                            "emphasis": part.emphasis,
                        }));
                        files.push(path);
                    }
                    match session.synth_batch(&lines, Some(&self.signal)).await {
                        Ok((durations, retakes)) => {
                            self.stats.batches += 1;
                            self.stats.retakes += retakes;
                            pending.extend(durations);
                        }
                        Err(e) => {
                            check_aborted(&self.signal)?;
                            if self.state.minimax {
                                if let Some(stop) = voice_stop(&e) {
                                    return Err(stop);
                                }
                            }
                            self.stats.batch_fallbacks += 1;
                            batching = false;
                            self.dub.log_error(&format!(
                                "[doublage] match {id} : retour au mode individuel ({})",
                                short(&e.message())
                            ));
                        }
                    }
                }
                let r = if let Some(duration) = pending.pop_front() {
                    Ok((duration, false)) // Les nouvelles prises du lot sont déjà comptées.
                } else {
                    let slot = fit_at(0.0, g.start, g.end, next_start, prev_end).1.slot;
                    let text = self.pronunciations.apply(super::text::spoken(g, slot));
                    let key = voice_key(id, sp);
                    files.push(out.clone());
                    let result = session
                        .synth(&key, &text, &s(&out), slot, g.emphasis, Some(&self.signal))
                        .await;
                    if matches!(result, Err(VoiceError::UnknownVoice)) {
                        // Moteur redémarré ou cache vidé : recharger la voix une fois.
                        self.ready.remove(&sp);
                        self.prepare_voice(sp).await?;
                        session
                            .synth(&key, &text, &s(&out), slot, g.emphasis, Some(&self.signal))
                            .await
                    } else {
                        result
                    }
                };
                self.stats.compute_sec += t0.elapsed().as_secs_f64();
                let duration = match r {
                    Ok((d, retaken)) => {
                        self.stats.retakes += u64::from(retaken);
                        d
                    }
                    Err(e) => {
                        check_aborted(&self.signal)?;
                        if let Some(stop) = voice_stop(&e) {
                            return Err(stop);
                        }
                        failed += g.idx.len();
                        last_err = short(&e.message());
                        self.dub.log_error(&format!(
                            "[doublage] match {id} : réplique {} ignorée ({}) : {last_err}",
                            first.seq,
                            clock(first.start_ts)
                        ));
                        continue;
                    }
                };
                self.stats.voice_sec += duration;
                let (at, fit) = fit_at(duration, g.start, g.end, next_start, prev_end);
                prev_end = at + fit.fitted;
                if fit.tempo > 1.0 {
                    self.stats.accelerated += 1;
                }
                if at > g.start + 0.01 {
                    self.stats.shifted += 1;
                }
                self.stats.lines += 1;
                *self.stats.lines_by_voice.entry(sp).or_default() += 1;
                clips.push(Clip {
                    file: s(&out),
                    at,
                    fitted: fit.fitted,
                    tempo: fit.tempo,
                    overrun: fit.overrun,
                });
            }
            if to_say > 0 && clips.is_empty() {
                return Err(Stop::Other(format!(
                    "synthèse impossible pour tout le tronçon {} ({failed} réplique(s)) : {last_err}",
                    ch.idx
                )));
            }
        }
        // Montage : silence + répliques à leur place, sur toute la zone du
        // tronçon (un peu plus si la première réplique commence juste avant, ou
        // si la dernière déborde).
        let start = if clips.is_empty() {
            ch.keep_from
        } else {
            (ch.keep_from.min(clips[0].at) * 1000.0).floor() / 1000.0
        };
        let last_cue_end = cues
            .last()
            .map_or(ch.keep_from + 1.0, |c| c.end_ts + SLOT_TAIL_SEC);
        let last_clip_end = clips
            .iter()
            .map(|c| c.at + c.fitted)
            .fold(0.0_f64, f64::max);
        let end = ((if ch.keep_to.is_finite() {
            ch.keep_to
        } else {
            last_cue_end
        })
        .max(last_clip_end)
            * 1000.0)
            .round()
            / 1000.0;
        let file = format!("chunk-{}.m4a", ch.idx);
        let out = self.dir.join(&file);
        let part = PathBuf::from(format!("{}.part", out.display()));
        files.push(part.clone());
        check_aborted(&self.signal)?;
        self.step("montage de la piste");
        let mixing = Instant::now();
        (self.deps.assemble)(
            clips
                .iter()
                .map(|c| AssembleClip {
                    file: c.file.clone(),
                    at: c.at - start,
                    tempo: c.tempo,
                })
                .collect(),
            end - start,
            s(&part),
            self.signal.clone(),
        )
        .await?;
        self.stats.mix_sec += mixing.elapsed().as_secs_f64();
        if std::fs::metadata(&part).map_or(0, |m| m.len()) == 0 {
            return Err(Stop::Other(format!("montage vide (tronçon {})", ch.idx)));
        }
        std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
        // Publication.
        let n = clips.iter().filter(|c| c.overrun).count();
        self.overruns += n;
        self.failed_cues += failed;
        self.stats.failed += failed as u64;
        self.stats.chunks += 1;
        let speech = speech_ranges(
            &clips
                .iter()
                .map(|c| [c.at, c.at + c.fitted])
                .collect::<Vec<_>>(),
        );
        let voices: Vec<String> = self
            .state
            .voices
            .keys()
            .map(|sp| voice_key(id, *sp))
            .collect();
        let input = DubChunkInput {
            idx: ch.idx,
            start,
            end,
            file,
            speech_json: json!(speech).to_string(),
            cues_sig: ch.sig.clone(),
        };
        let (voices_json, speakers_json) = (json!(voices).to_string(), self.state.to_json());
        self.dub
            .db()
            .with(|c| ddb::publish_dub_chunk(c, id, &input, &voices_json, &speakers_json))?;
        self.dubbed += 1;
        let _ = std::fs::remove_dir_all(self.takes_dir());
        self.dub.log(&format!(
            "[doublage] match {id} : tronçon {rank}/{} ({}) : {} réplique(s) sur {to_say}, voix {}{}{}",
            self.total,
            clock(ch.keep_from),
            clips.len(),
            if used.is_empty() {
                "—".to_string()
            } else {
                used.iter().map(|u| (u + 1).to_string()).collect::<Vec<_>>().join(", ")
            },
            if n > 0 {
                format!(" ; {n} dépassement(s)")
            } else {
                String::new()
            },
            if failed > 0 {
                format!(" ; {failed} réplique(s) en échec")
            } else {
                String::new()
            },
        ));
        Ok(())
    }

    /// La traduction peut fournir le premier extrait exploitable plus tard.
    /// Dans ce cas il reste du texte à doubler, donc has_work serait toujours vrai.
    async fn wait_for_translation(
        &mut self,
        done: usize,
        missing_clone_at: Option<usize>,
    ) -> Result<(), Stop> {
        let id = self.job.match_id;
        let step = if missing_clone_at.is_some() {
            self.close_session().await;
            self.ready.clear();
            "attente d’un extrait de voix exploitable"
        } else {
            "attente des prochains sous-titres français"
        };
        self.report(DubProgress {
            done: done as f64,
            total: self.total,
            chunk: None,
            step: Some(step.into()),
        });
        if missing_clone_at.is_some() {
            // Le dernier extrait peut arriver juste avant la fin de la traduction.
            self.analyzed.clear();
        }
        let idle = Instant::now();
        loop {
            self.yield_check()?;
            if self.session.is_some() && idle.elapsed().as_secs() >= 120 {
                self.close_session().await;
                self.ready.clear();
            }
            tokio::select! {
                _ = self.signal.aborted() => check_aborted(&self.signal)?,
                _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
            }
            if self.dub.commentary().running_match_id() != Some(id) {
                return Ok(());
            }
            let published = match missing_clone_at {
                Some(count) => {
                    self.dub
                        .db()
                        .with(|c| cdb::get_commentary_chunks(c, id))?
                        .len()
                        != count
                }
                None => self.dub.has_work(id),
            };
            if published {
                return Ok(());
            }
        }
    }

    async fn run(&mut self, track_total: f64) -> Result<(), Stop> {
        let mut first = true;
        loop {
            check_aborted(&self.signal)?;
            // Tester avant la lecture : même si la traduction finit entre les
            // deux, une dernière vérification inclura le dernier tronçon.
            let id = self.job.match_id;
            let translating = self.dub.commentary().running_match_id() == Some(id);
            let (chunks, cues) = self.plan();
            // Un tronçon sans voix est normal. Une piste terminée sans
            // aucune traduction ne doit pas être proposée comme VF prête.
            if !translating
                && cues.iter().all(|c| c.untranslated != 0)
                && self
                    .dub
                    .current_track(id)
                    .as_ref()
                    .is_some_and(super::entirely_untranslated)
            {
                return Err(Stop::NoFrench);
            }
            let todo: Vec<&PlannedChunk> = chunks.iter().filter(|c| !c.done).collect();
            self.total = track_total.max(chunks.len() as f64);
            if todo.is_empty() {
                if !translating {
                    return Ok(());
                }
                self.wait_for_translation(chunks.len(), None).await?;
                continue;
            }
            self.yield_check()?;
            let target = (self.ctl.target)();
            let ranges: Vec<(f64, f64)> = todo.iter().map(|c| (c.keep_from, c.keep_to)).collect();
            let Some(k) = next_dub_chunk(&ranges, target) else {
                return Ok(());
            };
            let ch = todo[k];
            if first {
                first = false;
                self.dub.log(&format!(
                    "[doublage] match {} : démarrage ({} tronçon(s) à doubler sur {} traduit(s))",
                    self.job.match_id,
                    todo.len(),
                    chunks.len()
                ));
            }
            let done = chunks.len() - todo.len();
            self.report(DubProgress {
                done: done as f64,
                total: self.total,
                chunk: Some(ch.idx),
                step: None,
            });
            match self.dub_chunk(ch, &cues, done + 1).await {
                Err(Stop::NoClone) if translating => {
                    self.wait_for_translation(done, Some(chunks.len())).await?;
                }
                result => result?,
            }
        }
    }
}

pub(crate) fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Registre des voix de la traduction (`voices.json` du dossier de travail) ;
/// vide s'il manque.
fn load_registry(ok_id: &str) -> VoiceRegistry {
    std::fs::read_to_string(work_dir(ok_id).join("voices.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| VoiceRegistry::from_json(&v))
        .unwrap_or_default()
}

fn phrase_voices(
    cues: &[CommentaryCueRow],
    speakers: impl IntoIterator<Item = Option<i64>>,
) -> Vec<Option<i64>> {
    crate::media::commentary_cues::sentence_speakers(cues.iter().zip(speakers).map(|(c, id)| {
        // Sans horodatage de la parole (ancienne piste), conserver la voix
        // publiée. La durée d'affichage ne permet pas de déduire une pause.
        match (c.untranslated, c.speech_end_ts) {
            (0, Some(end)) => (c.text_en.as_str(), c.start_ts, end, id),
            _ => ("", c.start_ts, c.start_ts, id),
        }
    }))
}

/// Écouter la période parlée de la réplique, même si les premiers mots
/// sont couverts ou si la première empreinte démarre après le sous-titre.
/// Les plages sans identité (dont les chevauchements) ne votent pas.
fn speaker_during(
    cue: &CommentaryCueRow,
    known: Option<u32>,
    turns: &[(f64, f64, Option<u32>)],
) -> Option<u32> {
    let start = cue.start_ts;
    // Sur une ancienne piste, la fin de l'affichage peut inclure la
    // réponse suivante. Se limiter à l'attaque pour les mots sans numéro.
    if cue.speech_end_ts.is_none() && known.is_some() {
        return known;
    }
    let end = cue
        .speech_end_ts
        .unwrap_or_else(|| cue.end_ts.min(start + 0.6));
    let mut time = [0.0; DUB_MAX_VOICES];
    for &(a, b, sp) in turns.iter().take_while(|(a, _, _)| *a < end) {
        if let Some(slot) = sp.and_then(|k| time.get_mut(k as usize)) {
            *slot += (end.min(b) - start.max(a)).max(0.0);
        }
    }
    let (best, &duration) = time.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let rest = time.iter().sum::<f64>() - duration;
    // Pour corriger une étiquette existante, exiger une majorité nette
    // sur la parole entière. Un bruit bref ne peut pas changer le timbre.
    let reliable = if known.is_some() {
        duration >= 0.8 && duration >= 0.65 * (end - start) && duration > 2. * rest
    } else {
        duration >= 0.15 && duration > 1.5 * rest
    };
    if reliable {
        Some(best as u32)
    } else {
        known
    }
}

/// Mots horodatés (temps absolus de la vidéo) et prises de parole du match,
/// d'après les transcriptions gardées par la traduction (`chunk-*.json` du
/// dossier de travail) et le registre des voix, étiquetés par commentateur du
/// doublage. Les tronçons dont la transcription a disparu sont ignorés.
fn collect_words(
    rows: &[CommentaryChunkRow],
    ok_id: &str,
    reg: &VoiceRegistry,
    map: &DubSpeakerMap,
) -> RefData {
    let dir = work_dir(ok_id);
    let names: Vec<String> = std::fs::read_dir(&dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let who = |k: Option<u32>| k.and_then(|k| map.get(&k).copied());
    let mut words: Vec<RefWord> = Vec::new();
    let mut turns: Vec<(f64, f64, Option<u32>)> = Vec::new();
    for r in rows {
        let start = (r.keep_from - CHUNK_OVERLAP_SEC).max(0.0);
        let prefix = format!(
            "chunk-{:0>5}-",
            crate::jsval::js_number_string(start.round())
        );
        let mut matches = names
            .iter()
            .filter(|n| n.starts_with(&prefix) && n.ends_with(".json"));
        let Some(mut name) = matches.next() else {
            continue;
        };
        // Après un changement de découpage, plusieurs fichiers peuvent
        // commencer au même endroit. Ne jamais choisir au hasard.
        if matches.next().is_some() {
            if r.keep_to >= 1e8 {
                continue;
            }
            let duration = (r.keep_to + CHUNK_OVERLAP_SEC - start).round();
            let expected = format!("{prefix}{}.json", crate::jsval::js_number_string(duration));
            let Some(found) = names.iter().find(|n| **n == expected) else {
                continue;
            };
            name = found;
        }
        let length: f64 = name[prefix.len()..name.len() - 5].parse().unwrap_or(0.0);
        let Some(v) = std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let Some(t) = v.get("transcript") else {
            continue;
        };
        let mut transcript = parse_verbose_json(t);
        let labels = reg.dub_labels(r.idx as usize, &transcript.voices);
        if let Some(labels) = labels.as_deref() {
            transcript = with_voices(&transcript, labels);
        }
        let plan = ChunkPlan {
            index: r.idx as usize,
            start,
            length,
            keep_from: r.keep_from,
            keep_to: if r.keep_to >= 1e8 {
                f64::INFINITY
            } else {
                r.keep_to
            },
        };
        for w in chunk_words(&plan, &transcript, None) {
            words.push(RefWord {
                text: w.word.clone(),
                start: w.start,
                end: w.end,
                speaker: who(w.speaker),
            });
        }
        for (i, tn) in transcript.voices.iter().enumerate() {
            let (a, b) = (tn.start + plan.start, tn.end + plan.start);
            // Une phrase à cheval sur deux tronçons ne doit pas voter deux fois
            // pendant leurs trois secondes de recouvrement.
            let (a, b) = if tn.emb.is_empty() {
                (a, b)
            } else {
                (a.max(plan.keep_from), b.min(plan.keep_to))
            };
            if b > a {
                let lab = labels.as_ref().and_then(|l| l.get(i).copied().flatten());
                turns.push((a, b, who(lab)));
            }
        }
    }
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    (words, turns)
}

impl Work<'_> {
    /// Tronçons traduits publiés, leurs sous-titres, et s'ils sont déjà doublés
    /// (à jour) ; et tous les sous-titres du match.
    fn plan(&mut self) -> (Vec<PlannedChunk>, Vec<CommentaryCueRow>) {
        let match_id = self.job.match_id;
        // Une seule lecture sous le verrou de la base : un nouveau tronçon
        // ne doit pas apparaître entre la lecture des répliques et celle des plages.
        let (mut cues, published, voices) = self
            .dub
            .db()
            .with(|c| {
                Ok((
                    cdb::get_commentary_cues(c, match_id)?,
                    cdb::get_commentary_chunks(c, match_id)?,
                    ddb::get_dub_chunks(c, match_id)?,
                ))
            })
            .unwrap_or_default();
        self.assign_speakers(&published, &mut cues);
        // Traiter les phrases dans l'ordre de la vidéo, avant de répartir les
        // répliques par tronçon. Une phrase à cheval sur deux tronçons garde
        // la même voix, même après un saut du lecteur. Si le début arrive
        // ensuite, seule une attribution modifiée change l'empreinte du son.
        let speakers = phrase_voices(&cues, cues.iter().map(|c| c.speaker));
        for (c, speaker) in cues.iter_mut().zip(speakers) {
            c.speaker = speaker;
        }
        let mut by_chunk: HashMap<i64, Vec<CommentaryCueRow>> = HashMap::new();
        for c in &cues {
            // Voir `chunk_seq_base`.
            let idx = (c.seq as f64 / 100_000.0).floor() as i64 - 1;
            by_chunk.entry(idx).or_default().push(c.clone());
        }
        let dubbed: HashMap<_, _> = voices.into_iter().map(|d| (d.idx, d)).collect();
        let mut previous: Option<(i64, f64)> = None;
        let chunks = published
            .into_iter()
            .map(|r| {
                let mut list = by_chunk.remove(&r.idx).unwrap_or_default();
                list.sort_by(|a, b| a.start_ts.total_cmp(&b.start_ts).then(a.seq.cmp(&b.seq)));
                let sig = cues_signature(&list);
                // L'ordre de fabrication dépend des sauts du lecteur. Si le son
                // précédent arrive après le suivant et le recouvre, recaler
                // uniquement le tronçon concerné. Les plages sont au centième.
                let previous_speech_end = previous
                    .filter(|(idx, _)| idx.checked_add(1) == Some(r.idx))
                    .map(|(_, end)| end);
                let current = dubbed.get(&r.idx).filter(|d| d.cues_sig == sig);
                let speech = current
                    .and_then(|d| serde_json::from_str::<Vec<[f64; 2]>>(&d.speech).ok())
                    .unwrap_or_default();
                let overlaps = previous_speech_end
                    .zip(speech.first())
                    .is_some_and(|(end, first)| first[0] < end + CLIP_GAP_SEC - 0.005);
                let done = current.is_some() && !overlaps;
                previous = speech.last().filter(|_| done).map(|last| (r.idx, last[1]));
                PlannedChunk {
                    idx: r.idx,
                    previous_speech_end,
                    keep_from: r.keep_from,
                    keep_to: if r.keep_to >= 1e8 {
                        f64::INFINITY
                    } else {
                        r.keep_to
                    },
                    done,
                    cues: list,
                    sig,
                }
            })
            .collect();
        (chunks, cues)
    }
}

impl Dub {
    /// Un travail (voir le module). `Err` : échec qui n'est ni une panne du
    /// flux ni du moteur de voix.
    pub async fn run_dub(
        &self,
        job: &DubJob,
        progress: DubProgressFn,
        signal: AbortSignal,
        deps: &DubDeps,
        ctl: &DubControl,
    ) -> Result<DubOutcome, String> {
        let t0 = Instant::now();
        let Some(m) = self
            .get_match(job.match_id)
            .filter(|m| m.video_ok_id.as_deref().is_some_and(|s| !s.is_empty()))
        else {
            return Ok(DubOutcome::failed(
                DubFailureKind::Erreur,
                "Doublage impossible : pas de replay",
            ));
        };
        let ok_id = m.video_ok_id.clone().unwrap_or_default();
        let label = format!("{} @ {}", m.away_name, m.home_name);
        let Some(track) = self.current_track(job.match_id) else {
            return Ok(DubOutcome::ok("aucun sous-titre français à doubler"));
        };
        let key = commentary_key(&track);
        let (reset, opened) = self
            .db()
            .with(|c| ddb::open_dub_track(c, job.match_id, &ok_id, &key))?;
        let dir = dub_dir(job.match_id);
        if reset {
            erase_files(job.match_id);
            let _ = self
                .db()
                .with(|c| crate::db::kv_delete(c, &dub_stats_key(job.match_id)));
            self.log(&format!(
                "[doublage] match {} : la piste traduite a changé, doublage effacé et refait",
                job.match_id
            ));
        }
        let tmp = dir.join("tmp");
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let mut state = DubSpeakers::parse(&opened.speakers);
        if state.voices.is_empty() {
            let settings = self.db().with(crate::settings::Settings::load)?;
            let mode = crate::settings::dub_voice_mode(&settings);
            state.duo = mode == "duo";
            state.minimax = mode == "minimax";
            state.pronunciations = settings
                .get(crate::settings::keys::DUB_PRONUNCIATIONS)
                .unwrap_or_default()
                .to_owned();
        }
        // Des versions antérieures ont pu mémoriser une voix standard à côté
        // d'un clone. Ne jamais la recharger en mode « Commentateurs du match ».
        if !state.duo && !state.minimax {
            state.voices.retain(|_, v| v.kind == "clone");
        }
        let mut w = Work {
            dub: self,
            job,
            deps,
            ctl,
            signal,
            progress,
            ok_id: ok_id.clone(),
            dir,
            tmp: tmp.clone(),
            pronunciations: super::Pronunciations::parse(&state.pronunciations).unwrap_or_default(),
            state,
            session: None,
            ready: HashSet::new(),
            stream: None,
            registry: VoiceRegistry::default(),
            analyzed: Vec::new(),
            refs: Default::default(),
            rejected: Vec::new(),
            dubbed: 0,
            overruns: 0,
            failed_cues: 0,
            total: 0.0,
            current: DubProgress::default(),
            stats: DubStats::default(),
        };
        let r = w.run(track.chunks_total.unwrap_or(0.0)).await;
        w.close_session().await;
        let _ = std::fs::remove_dir_all(&tmp);
        w.stats.seconds = t0.elapsed().as_secs_f64();
        w.stats.voices_cloned = w
            .state
            .voices
            .values()
            .filter(|v| v.kind == "clone")
            .count() as u64;
        w.stats.voices_preset = w.state.voices.len() as u64 - w.stats.voices_cloned;
        for &slot in w.state.voices.keys() {
            w.stats.lines_by_voice.entry(slot).or_default();
        }
        let complete_now = match &r {
            Ok(()) => {
                self.current_track(job.match_id)
                    .is_some_and(|t| t.complete == 1)
                    && w.plan().0.iter().all(|c| c.done)
            }
            Err(_) => false,
        };
        self.record_stats(
            job.match_id,
            &label,
            &w.stats,
            w.state.minimax,
            track.chunks_total.unwrap_or(0.0),
            complete_now,
        );
        match r {
            Ok(()) => {}
            Err(Stop::NoFrench) => {
                return Ok(DubOutcome::failed(DubFailureKind::Erreur, super::NO_FRENCH))
            }
            Err(Stop::NoClone) => {
                return Ok(DubOutcome::failed(
                    DubFailureKind::Erreur,
                    "Aucune voix du match n’a pu être clonée. La VO et les sous-titres restent disponibles. Pour utiliser des voix prédéfinies, choisissez « Duo français » dans les paramètres.",
                ))
            }
            Err(Stop::Yield(why)) => {
                return Ok(DubOutcome::yielded(
                    why,
                    format!(
                        "en pause ({} tronçon(s) doublé(s)) : {}",
                        w.dubbed,
                        why.text()
                    ),
                ))
            }
            Err(Stop::Stream(m)) => {
                return Ok(DubOutcome::failed(
                    DubFailureKind::Reseau,
                    format!(
                        "Flux vidéo inaccessible pour le doublage ({m}) : nouvel essai automatique"
                    ),
                ))
            }
            Err(Stop::Voice(m)) => {
                return Ok(DubOutcome::failed(
                    DubFailureKind::Service,
                    format!("Moteur de voix indisponible : {m} (nouvel essai automatique)"),
                ))
            }
            Err(Stop::Other(m)) => return Err(m),
        }
        // Doublage complet : piste traduite complète et tous ses tronçons doublés.
        self.db()
            .with(|c| ddb::set_dub_complete(c, job.match_id, complete_now))?;
        let minutes = (t0.elapsed().as_millis() as f64 / 60_000.0)
            .round()
            .max(1.0);
        Ok(DubOutcome::ok(format!(
            "{} tronçon(s) doublé(s){} ; {} voix ({} clonée(s)){}{} ; {} min",
            w.dubbed,
            if complete_now {
                ", doublage complet"
            } else {
                ""
            },
            w.state.voices.len(),
            w.state
                .voices
                .values()
                .filter(|v| v.kind == "clone")
                .count(),
            if w.overruns > 0 {
                format!(" ; {} dépassement(s)", w.overruns)
            } else {
                String::new()
            },
            if w.failed_cues > 0 {
                format!(" ; {} réplique(s) en échec", w.failed_cues)
            } else {
                String::new()
            },
            minutes
        )))
    }

    /// Bilan du doublage du match, cumulé avec les travaux précédents.
    fn record_stats(
        &self,
        match_id: i64,
        label: &str,
        run: &DubStats,
        minimax: bool,
        total: f64,
        finished: bool,
    ) {
        let key = dub_stats_key(match_id);
        let mut all = self
            .db()
            .with(|c| crate::db::kv_get(c, &key, None))
            .ok()
            .flatten()
            .map(|v| DubStats::from_json(&v))
            .unwrap_or_default();
        all.add(run);
        // Voix : celles du doublage (pas la somme des reprises, qui les rechargent).
        all.voices_cloned = run.voices_cloned;
        all.voices_preset = run.voices_preset;
        if all.lines == 0 && all.chunks == 0 {
            return;
        }
        let device = if minimax {
            "MiniMax".into()
        } else {
            std::env::var("VOICE_DEVICE").unwrap_or_else(|_| "cuda".into())
        };
        let v = all.to_json(label, total, finished, &device);
        if let Err(e) = self.db().with(|c| crate::db::kv_set(c, &key, &v)) {
            self.log_error(&format!("[doublage] bilan non gardé : {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_interventions_incertaines_ne_changent_pas_la_voix_de_la_phrase() {
        let mut cue = CommentaryCueRow {
            match_id: 1,
            seq: 1,
            start_ts: 10.0,
            end_ts: 15.0,
            speech_end_ts: Some(12.0),
            text_en: "He scores!".into(),
            text_fr: "Il marque !".into(),
            untranslated: 0,
            emphasis: 0,
            speaker: Some(0),
        };
        let mixed = [(10., 10.9, Some(0)), (10.9, 11., None), (11., 12., Some(1))];
        assert_eq!(speaker_during(&cue, None, &mixed), None);
        assert_eq!(speaker_during(&cue, Some(0), &mixed), Some(0));
        let short = [(9., 10.1, Some(1)), (10.1, 12., None), (12., 15., Some(1))];
        assert_eq!(speaker_during(&cue, None, &short), None);
        let clear = [(10.3, 12., Some(1)), (12., 15., Some(0))];
        assert_eq!(speaker_during(&cue, Some(0), &clear), Some(1));
        cue.speech_end_ts = None;
        assert_eq!(speaker_during(&cue, Some(0), &clear), Some(0));
        assert_eq!(speaker_during(&cue, None, &clear), Some(1));
    }

    #[test]
    fn les_numeros_de_locuteurs_survivent_a_la_perte_du_registre() {
        let cue = |speaker, end_ts| CommentaryCueRow {
            match_id: 1,
            seq: 1,
            start_ts: 0.0,
            end_ts,
            speech_end_ts: None,
            text_en: "Murray.".into(),
            text_fr: "Murray.".into(),
            untranslated: 0,
            emphasis: 0,
            speaker,
        };
        let mut state = DubSpeakers::default();
        let mut inaudible = cue(Some(8), 60.0);
        inaudible.untranslated = 1;
        state.use_cue_labels(&[
            cue(None, 60.0),
            cue(Some(-1), 40.0),
            inaudible,
            cue(Some(5), 3.0),
            cue(Some(9), 4.0),
            cue(Some(5), 2.0),
        ]);
        assert_eq!(state.map, BTreeMap::from([(5, 0), (9, 1)]));
        // Même si la voix 9 prend ensuite plus de place, garder ses répliques
        // raccord avec les tronçons déjà diffusés.
        let mut resumed = DubSpeakers::parse(&state.to_json());
        resumed.use_cue_labels(&[
            cue(Some(9), 100.0),
            cue(Some(12), 1.0),
            cue(Some(3), 9.0),
            cue(Some(7), 9.0),
        ]);
        assert_eq!(
            resumed.map,
            BTreeMap::from([(5, 0), (9, 1), (3, 2), (7, 3)])
        );
    }

    #[test]
    fn etat_des_voix_relu_a_l_identique_et_tolerant() {
        let mut st = DubSpeakers::default();
        st.map.insert(0, 0);
        st.map.insert(7, 1);
        st.voices.insert(
            0,
            VoiceDef {
                kind: "clone".into(),
                file: Some("refs/s0.ogg".into()),
                start: 1.0,
                end: 8.2,
                text: "Curry drives".into(),
                at: [100.0, 107.2],
                gender: None,
                name: None,
            },
        );
        st.voices.insert(
            1,
            VoiceDef {
                kind: "preset".into(),
                file: None,
                start: 0.0,
                end: 0.0,
                text: String::new(),
                at: [0.0, 0.0],
                gender: Some("female".into()),
                name: Some("fr_female_standard".into()),
            },
        );
        let back = DubSpeakers::parse(&st.to_json());
        assert_eq!(back, st);
        assert_eq!(DubSpeakers::parse("n'importe quoi"), DubSpeakers::default());
        assert_eq!(DubSpeakers::parse("{}"), DubSpeakers::default());
        let l = st.labels();
        assert_eq!(l[0], ("0".into(), "Commentateur 1 : voix clonée".into()));
        assert_eq!(l[1].1, "Commentateur 2 : voix standard (femme)");
    }

    #[test]
    fn cle_de_voix_par_match_et_commentateur() {
        assert_eq!(voice_key(123, 2), "m123-s2");
    }
}
