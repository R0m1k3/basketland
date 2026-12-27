//! Doublage français des commentaires (« VF doublée »).
//!
//! Les sous-titres traduits ([`super::commentary`]) sont dits par des voix de
//! synthèse (Reverb-TTS, [`super::voice_ai`]), tronçon par tronçon : chaque
//! commentateur du match (au plus 4, [`super::voices`]) garde une voix clonée
//! sur un extrait propre du match ([`refs`]). Les modes « Duo français » et
//! « Voix MiniMax » (en ligne, [`super::voice_minimax`]) utilisent des voix
//! prédéfinies. Chaque réplique est dite, calée sur son
//! sous-titre (`atempo` plafonné à ×1,3, puis décalage), montée en AAC mono
//! 24 kHz (`<données>/dub/<match>/chunk-<idx>.m4a`, écrit en .part puis
//! renommé) et publiée en base (`dub_chunks`). Le lecteur maintient la VO à
//! 30 % par défaut pendant la parole française et les pauses brèves.
//!
//! Le moteur de voix peut rejoindre la traduction de son propre match après
//! publication et contrôle de la mémoire GPU. Une analyse ou une nouvelle
//! traduction garde la priorité ([`Dub::release_gpu_for_translation]) ;
//! un doublage demandé fait attendre les traductions de fond des autres
//! matchs ([`Dub::gpu_reservations`]). PAS DE DOUBLAGE AUTOMATIQUE : seule la
//! demande explicite ([`Dub::request`]) le lance. Un seul doublage à la fois ;
//! résultat du dernier travail dans `kv_cache` (`dub:<id>`), bilan dans
//! `dub-stats:<id>`.

mod assemble;
mod pronunciations;
mod refs;
mod run;
mod stats;
mod text;

pub use assemble::{assemble_args, assemble_chunk, AssembleClip};
pub(crate) use pronunciations::Pronunciations;
pub use refs::{estimate_f0, gender_from_f0, pick_reference, RefClip, RefWord, FEMALE_F0_HZ};
pub use run::DubSpeakers;
pub use stats::{dub_stats_key, recent_dub_runs, DubStats};
pub(crate) use text::spoken;
pub use text::{
    cues_signature, emphasize, fit_cue, group_cues, next_dub_chunk, place_clips, speech_ranges,
    CueFit, CueGroup, CLIP_GAP_SEC, DUB_SAMPLE_RATE, MAX_TEMPO, SLOT_TAIL_SEC,
};

use crate::commentary_db::{self as cdb, commentary_key, CommentaryTrackRow};
use crate::db::{self, Db, MatchRow};
use crate::dub_db::{self as ddb, DubTrackRow};
use crate::media::abort::AbortSignal;
use crate::media::commentary::{
    iso_ms, BoxFut, Commentary, CommentaryDeps, EnqueueOptions, ExtractFn, ResolveStreamFn,
};
use crate::media::voice_ai::VoiceSession;
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::Notify;

const NO_FRENCH: &str =
    "Aucune phrase n’a été traduite. Relancez la traduction ou corrigez au moins un sous-titre.";

fn entirely_untranslated(track: &CommentaryTrackRow) -> bool {
    track.complete == 1 && track.cues > 0 && track.untranslated >= track.cues
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Message d'erreur sur une ligne, 200 caractères au plus.
pub(crate) fn short(e: &str) -> String {
    let one: String = e.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(200).collect()
}

/// « m:ss ».
pub(crate) fn clock(s: f64) -> String {
    format!(
        "{}:{:0>2}",
        (s / 60.0).floor() as i64,
        (s % 60.0).floor() as i64
    )
}

/// « quota MiniMax épuisé : reprise automatique vers 18:40 » (heure de Paris).
fn quota_text(at: DateTime<Utc>) -> String {
    let key = crate::time::paris_date_key(at);
    let day = if key == crate::time::paris_date_key(Utc::now()) {
        String::new()
    } else {
        crate::time::label_for_date_key(&key).map_or(String::new(), |d| format!(" {d}"))
    };
    format!(
        "quota MiniMax épuisé : reprise automatique{day} vers {}",
        crate::time::paris_time(at)
    )
}

/// Dossier d'un doublage : `<données>/dub/<match>`.
pub fn dub_dir(match_id: i64) -> PathBuf {
    crate::media::local_ai::data_dir()
        .join("dub")
        .join(match_id.to_string())
}

/// Efface le doublage d'un match : fichiers (tranches, références de voix) ;
/// les lignes en base sont effacées par l'appelant.
pub fn erase_files(match_id: i64) {
    let _ = std::fs::remove_dir_all(dub_dir(match_id));
}

// ---------------------------------------------------------------- dépendances d'un travail

/// Montage d'un tronçon (`assemble(clips, duration, outFile, signal)`).
pub type AssembleFn = Arc<
    dyn Fn(Vec<AssembleClip>, f64, String, AbortSignal) -> BoxFut<Result<(), String>> + Send + Sync,
>;
/// Ouverture du moteur de voix (processus Python).
pub type OpenVoiceFn =
    Arc<dyn Fn(AbortSignal) -> BoxFut<Result<VoiceSession, String>> + Send + Sync>;

/// Dépendances externes d'un travail, remplaçables dans les tests.
#[derive(Clone)]
pub struct DubDeps {
    pub resolve_stream: ResolveStreamFn,
    pub extract: ExtractFn,
    /// Son seul (DASH), essayé avant les sources HLS.
    pub extract_dash: Option<ExtractFn>,
    pub open_voice: OpenVoiceFn,
    pub assemble: AssembleFn,
}

impl DubDeps {
    /// Flux et extraction comme la traduction (proxy vidéo, ffmpeg), moteur de
    /// voix lancé au premier besoin, montage ffmpeg.
    pub fn defaults(video: crate::video::Video) -> Self {
        let c = CommentaryDeps::defaults(video);
        DubDeps {
            resolve_stream: c.resolve_stream,
            extract: c.extract,
            extract_dash: c.extract_dash,
            open_voice: Arc::new(|signal| {
                Box::pin(async move { VoiceSession::open(Some(&signal)).await })
            }),
            assemble: Arc::new(|clips, duration, out, signal| {
                Box::pin(async move { assemble_chunk(&clips, duration, &out, Some(&signal)).await })
            }),
        }
    }
}

// ---------------------------------------------------------------- contrat de l'API

/// Pourquoi un doublage cède la place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DubYield {
    /// GPU pris par une traduction ou une analyse vidéo.
    Gpu,
    /// Un administrateur lit un autre match.
    Viewer,
    /// Quota MiniMax épuisé : reprise après tant de secondes.
    Quota(u64),
}

impl DubYield {
    fn text(self) -> &'static str {
        match self {
            DubYield::Gpu => "le GPU passe à la traduction ou à l’analyse vidéo",
            DubYield::Viewer => "un autre match est regardé",
            DubYield::Quota(_) => "le quota MiniMax est épuisé",
        }
    }
}

/// Nature d'un échec : `Reseau` (flux vidéo) et `Service` (moteur de voix)
/// sont réessayés vite, sans compter dans l'abandon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DubFailureKind {
    Reseau,
    Service,
    Erreur,
}

impl DubFailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DubFailureKind::Reseau => "reseau",
            DubFailureKind::Service => "service",
            DubFailureKind::Erreur => "erreur",
        }
    }
}

fn quick_retry(k: Option<&str>) -> bool {
    matches!(k, Some("reseau" | "service"))
}

/// Avancement d'un travail.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DubProgress {
    /// Tronçons doublés (à jour) sur `total` tronçons traduits publiés.
    pub done: f64,
    pub total: f64,
    /// Tronçon en cours (idx).
    pub chunk: Option<i64>,
    /// Étape en cours, en clair, affichée sur la fiche.
    pub step: Option<String>,
}

/// Rappel d'avancement d'un travail.
pub type DubProgressFn = Arc<dyn Fn(DubProgress) + Send + Sync>;

/// Résultat d'un travail.
#[derive(Debug, Clone, PartialEq)]
pub struct DubOutcome {
    pub ok: bool,
    pub reason: String,
    pub kind: Option<DubFailureKind>,
    /// A cédé la place (ni succès ni échec).
    pub yielded: Option<DubYield>,
}

impl DubOutcome {
    pub fn ok(reason: impl Into<String>) -> Self {
        DubOutcome {
            ok: true,
            reason: reason.into(),
            kind: None,
            yielded: None,
        }
    }

    pub fn failed(kind: DubFailureKind, reason: impl Into<String>) -> Self {
        DubOutcome {
            ok: false,
            reason: reason.into(),
            kind: Some(kind),
            yielded: None,
        }
    }

    pub fn yielded(why: DubYield, reason: impl Into<String>) -> Self {
        DubOutcome {
            ok: false,
            reason: reason.into(),
            kind: None,
            yielded: Some(why),
        }
    }
}

/// Pilotage d'un travail par la file, vérifié avant chaque tronçon et chaque réplique.
#[derive(Clone)]
pub struct DubControl {
    /// Céder la place ?
    pub yield_reason: Arc<dyn Fn() -> Option<DubYield> + Send + Sync>,
    /// Position à doubler en priorité (celle du spectateur).
    pub target: Arc<dyn Fn() -> f64 + Send + Sync>,
}

impl DubControl {
    pub fn run_to_end() -> Self {
        DubControl {
            yield_reason: Arc::new(|| None),
            target: Arc::new(|| 0.0),
        }
    }
}

/// Un travail de la file : toujours une demande explicite, doublé jusqu'au bout.
#[derive(Debug, Clone)]
pub struct DubJob {
    pub match_id: i64,
}

/// Exécuteur d'un travail ; par défaut [`Dub::run_dub`]. `Err` : échec.
pub type DubRunner = Arc<
    dyn Fn(DubJob, DubProgressFn, AbortSignal, DubControl) -> BoxFut<Result<DubOutcome, String>>
        + Send
        + Sync,
>;

/// Résultat d'une mise en file ou d'une demande.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DubRequestResult {
    pub queued: bool,
    pub started: bool,
    pub position: Option<usize>,
    pub message: String,
    /// Message de la mise en file de la traduction, quand les sous-titres n'étaient pas complets.
    pub translation: Option<String>,
}

impl DubRequestResult {
    fn new(queued: bool, started: bool, message: impl Into<String>) -> Self {
        DubRequestResult {
            queued,
            started,
            position: None,
            message: message.into(),
            translation: None,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("queued".into(), Value::from(self.queued));
        m.insert("started".into(), Value::from(self.started));
        if let Some(p) = self.position {
            m.insert("position".into(), Value::from(p));
        }
        m.insert("message".into(), Value::from(self.message.clone()));
        if let Some(t) = &self.translation {
            m.insert("translation".into(), Value::from(t.clone()));
        }
        Value::Object(m)
    }
}

/// Résultat de « Arrêter le doublage ».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DubStopResult {
    pub stopped: bool,
    pub message: String,
}

impl DubStopResult {
    pub fn to_json(&self) -> Value {
        json!({ "stopped": self.stopped, "message": self.message })
    }
}

/// Doublage en cours vu par le panneau d'activité.
#[derive(Debug, Clone, PartialEq)]
pub struct DubRunningActivity {
    pub match_id: i64,
    pub done: f64,
    pub total: f64,
    pub watched: bool,
}

/// Activité de la file.
#[derive(Debug, Clone, PartialEq)]
pub struct DubActivity {
    pub running: Option<DubRunningActivity>,
    /// Matchs en attente, dans l'ordre.
    pub queued: Vec<i64>,
    /// Des doublages attendent que le GPU se libère.
    pub waiting_for_gpu: bool,
}

/// Tronçon prêt du manifeste.
#[derive(Debug, Clone, PartialEq)]
pub struct DubManifestChunk {
    pub idx: i64,
    /// Début du tronçon dans la vidéo (s) : t = 0 de l'audio.
    pub start: f64,
    pub end: f64,
    pub url: String,
    /// Plages de parole française (s, temps absolu).
    pub speech: Value,
}

/// Contrat de `GET /api/matches/{id}/dub`.
#[derive(Debug, Clone, PartialEq)]
pub struct DubManifest {
    /// 'none' | 'waiting' | 'running' | 'partial' | 'ready' | 'disabled' | 'failed'.
    pub status: &'static str,
    pub reason: Option<String>,
    /// (`running`) tronçons doublés, tronçons traduits publiés.
    pub progress: Option<(f64, f64)>,
    pub step: Option<String>,
    /// Arrêté à la demande : « Reprendre le doublage » le relance.
    pub stopped: bool,
    pub chunks: Vec<DubManifestChunk>,
    /// Voix du doublage : numéro de commentateur → description.
    pub voices: Vec<(String, String)>,
}

impl DubManifest {
    fn new(
        status: &'static str,
        chunks: Vec<DubManifestChunk>,
        voices: Vec<(String, String)>,
    ) -> Self {
        DubManifest {
            status,
            reason: None,
            progress: None,
            step: None,
            stopped: false,
            chunks,
            voices,
        }
    }

    pub fn to_json(&self) -> Value {
        use crate::api::js_num_value as n;
        let mut m = Map::new();
        m.insert("status".into(), Value::from(self.status));
        if let Some(r) = &self.reason {
            m.insert("reason".into(), Value::from(r.clone()));
        }
        if let Some((d, t)) = self.progress {
            m.insert("progress".into(), json!({ "done": n(d), "total": n(t) }));
        }
        if let Some(s) = &self.step {
            m.insert("step".into(), Value::from(s.clone()));
        }
        if self.stopped {
            m.insert("stopped".into(), Value::Bool(true));
        }
        m.insert(
            "chunks".into(),
            Value::Array(
                self.chunks
                    .iter()
                    .map(|c| {
                        json!({ "idx": c.idx, "start": n(c.start), "end": n(c.end), "url": c.url, "speech": c.speech })
                    })
                    .collect(),
            ),
        );
        let mut v = Map::new();
        for (k, label) in &self.voices {
            v.insert(k.clone(), Value::from(label.clone()));
        }
        m.insert("voices".into(), Value::Object(v));
        Value::Object(m)
    }
}

/// Dernier résultat d'un match (`kv_cache` `dub:<id>`).
#[derive(Debug, Clone, PartialEq)]
pub struct DubRecord {
    pub at: String,
    pub ok: bool,
    pub failures: Option<f64>,
    pub net_failures: Option<f64>,
    /// 'reseau' | 'service' | 'erreur'.
    pub kind: Option<String>,
    pub reason: String,
    /// Piste traduite doublée (`commentaryKey`) ; vide ou absente : `None`.
    pub key: Option<String>,
    /// Arrêté à la demande.
    pub stopped: bool,
}

impl DubRecord {
    pub fn from_json(v: &Value) -> Option<DubRecord> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(String::from);
        Some(DubRecord {
            at: s("at").unwrap_or_default(),
            ok: o.get("ok").and_then(Value::as_bool).unwrap_or(false),
            failures: o.get("failures").and_then(Value::as_f64),
            net_failures: o.get("netFailures").and_then(Value::as_f64),
            kind: s("kind"),
            reason: s("reason").unwrap_or_default(),
            key: s("key").filter(|s| !s.is_empty()),
            stopped: o.get("stopped").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

/// Activité de l'analyse vidéo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnalysisActivity {
    pub running: Vec<AnalysisRun>,
    pub queued: Vec<i64>,
}

/// Analyse en cours.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisRun {
    pub match_id: i64,
    /// Phase en clair ; « en pause pendant la lecture » n'occupe pas le GPU.
    pub phase: String,
    pub done: f64,
    pub total: f64,
}

/// Crochet de l'activité de l'analyse vidéo.
pub type AnalysisActivityFn = Arc<dyn Fn() -> AnalysisActivity + Send + Sync>;

/// Journal du doublage : `(erreur ?, ligne)`.
pub type DubLog = Arc<dyn Fn(bool, &str) + Send + Sync>;

/// Réglages du service (injectables pour les tests).
#[derive(Clone)]
pub struct DubOptions {
    pub ffmpeg_available: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Le moteur de voix est-il installé ?
    pub voice_available: Arc<dyn Fn() -> bool + Send + Sync>,
    pub log: DubLog,
}

impl Default for DubOptions {
    fn default() -> Self {
        DubOptions {
            ffmpeg_available: Arc::new(crate::media::audio::ffmpeg_available),
            voice_available: Arc::new(crate::media::voice_ai::voice_available),
            log: Arc::new(|err, line| {
                if err {
                    eprintln!("{line}");
                } else {
                    println!("{line}");
                }
            }),
        }
    }
}

// ---------------------------------------------------------------- état de la file

struct Running {
    id: u64,
    job: DubJob,
    progress: Option<DubProgress>,
    signal: AbortSignal,
    /// Interrompu pour rendre la carte graphique à une traduction : remis en tête de file.
    gpu_yield: bool,
    /// Arrêté à la demande : ni remis en file, ni compté comme échec.
    stopped: bool,
}

#[derive(Default)]
struct QueueState {
    queue: Vec<DubJob>,
    /// Matchs en file qui attendent le retour du quota MiniMax : heure de reprise.
    quota: HashMap<i64, DateTime<Utc>>,
    running: Option<Running>,
    next_id: u64,
}

pub(crate) struct Inner {
    commentary: Commentary,
    deps: DubDeps,
    opts: DubOptions,
    state: Mutex<QueueState>,
    runner: Mutex<Option<DubRunner>>,
    analysis: Mutex<Option<AnalysisActivityFn>>,
    repump: Mutex<Option<tokio::task::JoinHandle<()>>>,
    idle: Notify,
}

/// Service de doublage (file, manifestes, travaux).
#[derive(Clone)]
pub struct Dub(pub(crate) Arc<Inner>);

/// `DUB_TIMEOUT_MS`, 6 h par défaut (ce qui est publié reste).
fn job_timeout_ms() -> f64 {
    let n = std::env::var("DUB_TIMEOUT_MS")
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    if n.is_finite() && n > 0.0 {
        n
    } else {
        6.0 * 3_600_000.0
    }
}

fn position_in(queue: &[DubJob], match_id: i64) -> Option<usize> {
    queue
        .iter()
        .position(|j| j.match_id == match_id)
        .map(|i| i + 1)
}

impl Dub {
    /// Service de production, branché sur `commentary` (même base, mêmes
    /// spectateurs et horloge) ; flux résolus par le proxy vidéo `video`.
    pub fn new(commentary: Commentary, video: crate::video::Video) -> Dub {
        Dub::with_options(commentary, DubDeps::defaults(video), DubOptions::default())
    }

    /// Service sans flux ni moteur de voix (tests des autres services) : il
    /// ne démarre jamais de travail réel.
    pub fn detached(commentary: Commentary) -> Dub {
        let deps = DubDeps {
            resolve_stream: Arc::new(|_, _| Box::pin(async { Err("aucun flux".to_string()) })),
            extract: Arc::new(|_| Box::pin(async { Err("aucune extraction".to_string()) })),
            extract_dash: None,
            open_voice: Arc::new(|_| Box::pin(async { Err("aucun moteur de voix".to_string()) })),
            assemble: Arc::new(|_, _, _, _| Box::pin(async { Err("aucun montage".to_string()) })),
        };
        Dub::with_options(commentary, deps, DubOptions::default())
    }

    /// Service aux dépendances et réglages choisis (tests).
    pub fn with_options(commentary: Commentary, deps: DubDeps, opts: DubOptions) -> Dub {
        let dub = Dub(Arc::new(Inner {
            commentary,
            deps,
            opts,
            state: Mutex::new(QueueState::default()),
            runner: Mutex::new(None),
            analysis: Mutex::new(None),
            repump: Mutex::new(None),
            idle: Notify::new(),
        }));
        dub.attach();
        dub
    }

    /// Branche les crochets de la traduction (portillon du GPU, doublages
    /// qui réservent la carte), le doublage tenu par référence faible.
    fn attach(&self) {
        let w = self.weak();
        self.0.commentary.set_gpu_gate(Some(Arc::new(move || {
            w.upgrade()
                .and_then(|inner| Dub(inner).release_gpu_for_translation(None))
        })));
        let w = self.weak();
        self.0
            .commentary
            .set_dub_gpu_reservations(Some(Arc::new(move || {
                w.upgrade()
                    .map(|inner| Dub(inner).gpu_reservations())
                    .unwrap_or_default()
            })));
    }

    /// Matchs dont le doublage demandé tourne ou attend en file : la
    /// pré-traduction et les analyses de fond des autres matchs passent après.
    pub fn gpu_reservations(&self) -> Vec<i64> {
        let st = self.st();
        st.running
            .iter()
            .filter(|r| !r.stopped)
            .map(|r| r.job.match_id)
            .chain(st.queue.iter().map(|j| j.match_id))
            .collect()
    }

    fn weak(&self) -> Weak<Inner> {
        Arc::downgrade(&self.0)
    }

    fn st(&self) -> MutexGuard<'_, QueueState> {
        lock(&self.0.state)
    }

    /// Service de traduction auquel le doublage est branché.
    pub fn commentary(&self) -> &Commentary {
        &self.0.commentary
    }

    pub(crate) fn db(&self) -> &Db {
        self.0.commentary.db()
    }

    pub(crate) fn log(&self, line: &str) {
        (self.0.opts.log)(false, line);
    }

    pub(crate) fn log_error(&self, line: &str) {
        (self.0.opts.log)(true, line);
    }

    fn now_iso(&self) -> String {
        iso_ms(self.0.commentary.now())
    }

    // ------------------------------------------------------------ crochets et outils de test

    /// Pose le crochet de l'activité de l'analyse vidéo ; `None` : aucune
    /// analyse ne tourne.
    pub fn set_analysis_activity(&self, f: Option<AnalysisActivityFn>) {
        *lock(&self.0.analysis) = f;
    }

    fn analysis_activity(&self) -> AnalysisActivity {
        let f = lock(&self.0.analysis).clone();
        f.and_then(|f| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f())).ok())
            .unwrap_or_default()
    }

    /// Remplace l'exécuteur (tests) ; vide la file.
    pub fn set_runner(&self, runner: Option<DubRunner>) {
        *lock(&self.0.runner) = runner;
        if let Some(t) = lock(&self.0.repump).take() {
            t.abort();
        }
        {
            let mut st = self.st();
            st.queue.clear();
            st.running = None;
        }
        self.0.idle.notify_waiters();
    }

    /// Attend que la file soit vide.
    pub async fn idle(&self) {
        loop {
            let n = self.0.idle.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            {
                let st = self.st();
                if st.running.is_none() && st.queue.is_empty() {
                    return;
                }
            }
            n.await;
        }
    }

    // ------------------------------------------------------------ moteur

    /// Pourquoi le doublage est inactif (`DUB_DISABLED=1`, moteur de voix
    /// absent, ffmpeg absent), ou `None`.
    pub fn disabled_reason(&self) -> Option<String> {
        if std::env::var("DUB_DISABLED").ok().as_deref() == Some("1") {
            return Some("doublage désactivé (DUB_DISABLED=1)".into());
        }
        if !(self.0.opts.voice_available)() {
            return Some(
                "moteur de voix non installé (environnement /opt/voice ou scripts/voice_worker.py absent)"
                    .into(),
            );
        }
        if !(self.0.opts.ffmpeg_available)() {
            return Some("ffmpeg absent du serveur".into());
        }
        None
    }

    /// `gpuHolder` : ce qui occupe le GPU, vu depuis le match `match_id`.
    fn gpu_holder(&self, match_id: i64) -> Option<&'static str> {
        if let Some(id) = self.0.commentary.translation_blocking_dub(match_id) {
            return Some(if id == match_id {
                "la traduction de ce match"
            } else {
                "la traduction d’un autre match"
            });
        }
        let a: Vec<AnalysisRun> = self
            .analysis_activity()
            .running
            .into_iter()
            .filter(|r| r.phase != "en pause pendant la lecture")
            .collect();
        if a.is_empty() {
            return None;
        }
        Some(if a.iter().any(|r| r.match_id == match_id) {
            "l’analyse vidéo de ce match"
        } else {
            "l’analyse vidéo d’un autre match"
        })
    }

    /// GPU pris par une traduction ou une analyse vidéo.
    pub fn gpu_busy(&self) -> bool {
        self.gpu_holder(0).is_some()
    }

    // ------------------------------------------------------------ lectures

    pub(crate) fn get_match(&self, id: i64) -> Option<MatchRow> {
        self.db().with(|c| db::get_match(c, id)).ok().flatten()
    }

    pub(crate) fn dub_track(&self, id: i64) -> Option<DubTrackRow> {
        self.db().with(|c| ddb::get_dub_track(c, id)).ok().flatten()
    }

    /// Piste traduite (complète ou partielle) du replay ACTUEL.
    pub(crate) fn current_track(&self, id: i64) -> Option<CommentaryTrackRow> {
        let m = self.get_match(id)?;
        let ok = m.video_ok_id.filter(|s| !s.is_empty())?;
        self.db()
            .with(|c| cdb::get_commentary_track(c, id))
            .ok()
            .flatten()
            .filter(|t| t.ok_id == ok && t.cues > 0)
    }

    /// Reste-t-il des tronçons traduits à doubler ?
    pub fn has_work(&self, id: i64) -> bool {
        self.current_track(id).is_some_and(|t| {
            let key = commentary_key(&t);
            self.db()
                .with(|c| ddb::dub_pending_chunks(c, id, &key))
                .unwrap_or(0)
                > 0
        })
    }

    /// Fichier audio d'un tronçon doublé publié.
    pub fn chunk_path(&self, match_id: i64, idx: i64) -> Option<PathBuf> {
        let row = self
            .db()
            .with(|c| ddb::get_dub_chunk(c, match_id, idx))
            .ok()
            .flatten()?;
        let base = std::path::Path::new(&row.file).file_name()?.to_owned();
        Some(dub_dir(match_id).join(base))
    }

    fn record_raw(&self, match_id: i64) -> Option<Value> {
        self.db()
            .with(|c| db::kv_get(c, &format!("dub:{match_id}"), None))
            .ok()
            .flatten()
    }

    pub fn record(&self, match_id: i64) -> Option<DubRecord> {
        self.record_raw(match_id)
            .and_then(|v| DubRecord::from_json(&v))
    }

    fn set_record(&self, match_id: i64, v: &Value) {
        if let Err(e) = self
            .db()
            .with(|c| db::kv_set(c, &format!("dub:{match_id}"), v))
        {
            self.log_error(&format!("[doublage] journalisation impossible : {e}"));
        }
    }

    /// La traduction de ce match tourne ou est en file.
    fn translation_pending(&self, id: i64) -> bool {
        self.0.commentary.running_match_id() == Some(id)
            || self.0.commentary.queue_position(id).is_some()
    }

    /// Un travail ne démarre pas tant que la traduction n'a pas publié de quoi doubler.
    fn waits_for_subtitles(&self, job: &DubJob) -> bool {
        !self.has_work(job.match_id) && self.translation_pending(job.match_id)
    }

    /// Heure de reprise d'un match qui attend le quota MiniMax.
    fn quota_until(st: &QueueState, id: i64) -> Option<DateTime<Utc>> {
        st.quota.get(&id).copied().filter(|t| *t > Utc::now())
    }

    /// Un administrateur lit un autre match : le doublage cède (comme une traduction demandée).
    fn must_wait(&self, job: &DubJob) -> bool {
        !self.0.commentary.viewer_active(job.match_id)
            && self.0.commentary.admin_playing_other(job.match_id)
    }

    pub fn queue_position(&self, match_id: i64) -> Option<usize> {
        position_in(&self.st().queue, match_id)
    }

    /// Match en cours de doublage (arrêt demandé compris).
    pub fn running_match_id(&self) -> Option<i64> {
        self.st().running.as_ref().map(|r| r.job.match_id)
    }

    fn control_for(&self, job: &DubJob) -> DubControl {
        let id = job.match_id;
        let w = self.weak();
        let w2 = self.weak();
        DubControl {
            yield_reason: Arc::new(move || {
                let d = Dub(w.upgrade()?);
                if d.gpu_holder(id).is_some() {
                    return Some(DubYield::Gpu);
                }
                let c = d.commentary();
                if !c.viewer_active(id) && c.admin_playing_other(id) {
                    return Some(DubYield::Viewer);
                }
                None
            }),
            target: Arc::new(move || {
                w2.upgrade()
                    .and_then(|i| Dub(i).commentary().viewer_position(id))
                    .unwrap_or(0.0)
            }),
        }
    }

    // ------------------------------------------------------------ file

    /// Met un match en file de doublage (`priority` : en tête).
    fn enqueue(&self, match_id: i64, priority: bool) -> DubRequestResult {
        if let Some(d) = self.disabled_reason() {
            return DubRequestResult::new(false, false, format!("Doublage inactif : {d}"));
        }
        {
            let st = self.st();
            if st
                .running
                .as_ref()
                .is_some_and(|r| !r.stopped && r.job.match_id == match_id)
            {
                return DubRequestResult::new(false, true, "Doublage déjà en cours");
            }
        }
        if !self.has_work(match_id) && !self.translation_pending(match_id) {
            return DubRequestResult::new(
                false,
                false,
                "Rien à doubler (sous-titres absents ou déjà doublés)",
            );
        }
        {
            let mut st = self.st();
            let job = DubJob { match_id };
            let existing = st.queue.iter().position(|j| j.match_id == match_id);
            match existing {
                Some(i) if priority => {
                    st.queue.remove(i);
                    st.queue.insert(0, job);
                }
                Some(_) => {}
                None if priority => st.queue.insert(0, job),
                None => st.queue.push(job),
            }
        }
        self.pump();
        if self.running_match_id() == Some(match_id) {
            return DubRequestResult::new(true, true, "Doublage lancé");
        }
        let Some(position) = self.queue_position(match_id) else {
            return DubRequestResult::new(false, false, "Doublage abandonné");
        };
        let job = DubJob { match_id };
        let message = if self.waits_for_subtitles(&job) {
            "Doublage en file : il commencera dès les premiers sous-titres français".to_string()
        } else {
            format!("Doublage en file (position {position})")
        };
        DubRequestResult {
            position: Some(position),
            ..DubRequestResult::new(true, false, message)
        }
    }

    /// Une traduction va démarrer : le doublage en cours rend la carte
    /// graphique TOUT DE SUITE (travail interrompu, moteur de voix fermé),
    /// remis en tête de file. `None` : rien à libérer ; sinon le futur se
    /// termine quand le travail est fini, au plus `max_wait_ms` (20 s) plus tard.
    pub fn release_gpu_for_translation(&self, max_wait_ms: Option<u64>) -> Option<BoxFut<()>> {
        let id = {
            let mut st = self.st();
            let r = st.running.as_mut()?;
            r.gpu_yield = true;
            r.signal.abort();
            r.id
        };
        let max = Duration::from_millis(max_wait_ms.unwrap_or(20_000));
        let w = self.weak();
        Some(Box::pin(async move {
            let t0 = std::time::Instant::now();
            while t0.elapsed() < max {
                let still = w
                    .upgrade()
                    .is_some_and(|i| Dub(i).st().running.as_ref().is_some_and(|r| r.id == id));
                if !still {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }))
    }

    fn schedule_repump(&self) {
        let ms = crate::media::commentary::env_num_or("DUB_REPUMP_MS", 20_000.0);
        let weak = self.weak();
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let h = rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms.max(0.0) as u64)).await;
            if let Some(inner) = weak.upgrade() {
                Dub(inner).pump();
            }
        });
        if let Some(old) = lock(&self.0.repump).replace(h) {
            old.abort();
        }
    }

    /// Lance le premier travail qui peut partir.
    fn pump(&self) {
        if let Some(t) = lock(&self.0.repump).take() {
            t.abort();
        }
        let start = {
            let mut st = self.st();
            let mut start = None;
            if st.running.is_none() && !st.queue.is_empty() {
                if self.disabled_reason().is_some() {
                    st.queue.clear();
                }
                while st.running.is_none() && !st.queue.is_empty() {
                    let Some(i) = st.queue.iter().position(|j| {
                        self.gpu_holder(j.match_id).is_none()
                            && !self.must_wait(j)
                            && !self.waits_for_subtitles(j)
                            && Self::quota_until(&st, j.match_id).is_none()
                    }) else {
                        self.schedule_repump();
                        break;
                    };
                    let job = st.queue.remove(i);
                    st.quota.remove(&job.match_id);
                    if !self.has_work(job.match_id) {
                        continue;
                    }
                    st.next_id += 1;
                    let id = st.next_id;
                    let signal = AbortSignal::new();
                    st.running = Some(Running {
                        id,
                        job: job.clone(),
                        progress: None,
                        signal: signal.clone(),
                        gpu_yield: false,
                        stopped: false,
                    });
                    start = Some((id, job, signal));
                }
            }
            start
        };
        if let Some((id, job, signal)) = start {
            self.start(id, job, signal);
        }
        let idle = {
            let st = self.st();
            st.running.is_none() && st.queue.is_empty()
        };
        if idle {
            self.0.idle.notify_waiters();
        }
    }

    fn runner(&self) -> DubRunner {
        if let Some(r) = lock(&self.0.runner).clone() {
            return r;
        }
        self.runner_with(self.0.deps.clone())
    }

    /// Exécuteur [`Dub::run_dub`] avec d'autres dépendances, à passer à [`Dub::set_runner`].
    pub fn runner_with(&self, deps: DubDeps) -> DubRunner {
        let w = self.weak();
        Arc::new(move |job, progress, signal, ctl| {
            let (w, deps) = (w.clone(), deps.clone());
            Box::pin(async move {
                let Some(inner) = w.upgrade() else {
                    return Err("service arrêté".into());
                };
                Dub(inner)
                    .run_dub(&job, progress, signal, &deps, &ctl)
                    .await
            })
        })
    }

    /// Lance un travail (déjà inscrit comme en cours).
    fn start(&self, id: u64, job: DubJob, signal: AbortSignal) {
        let match_id = job.match_id;
        let key = self.current_track(match_id).map(|t| commentary_key(&t));
        let runner = self.runner();
        let log_id = self
            .db()
            .with(|c| crate::ingest_db::log_ingest_start(c, &format!("doublage-{match_id}")))
            .ok();
        let w = self.weak();
        let progress: DubProgressFn = Arc::new(move |p: DubProgress| {
            if let Some(inner) = w.upgrade() {
                let d = Dub(inner);
                let mut st = d.st();
                if let Some(r) = st.running.as_mut().filter(|r| r.id == id) {
                    r.progress = Some(p);
                }
            }
        });
        let run = runner(
            job.clone(),
            progress,
            signal.clone(),
            self.control_for(&job),
        );
        let work = {
            let signal = signal.clone();
            async move {
                // Assez de mémoire libre sur le NAS pour les voix.
                crate::media::mem_guard::wait_for_room("doublage", &signal).await;
                run.await
            }
        };
        let this = self.clone();
        tokio::spawn(async move {
            let timeout = job_timeout_ms();
            // Le travail tourne à part : interrompu par le garde-fou, il finit
            // quand même proprement (moteur de voix fermé).
            let mut handle = tokio::spawn(work);
            let res = tokio::select! {
                r = &mut handle => r.unwrap_or_else(|e| Err(e.to_string())),
                why = crate::media::mem_guard::watch() => {
                    signal.abort();
                    this.log(&format!("[mémoire] match {match_id} : {why}"));
                    Ok(DubOutcome::failed(DubFailureKind::Service, format!("Doublage suspendu : {why}")))
                }
                _ = tokio::time::sleep(Duration::from_millis(timeout as u64)) => {
                    signal.abort();
                    Err(format!("délai dépassé ({} min)", (timeout / 60_000.0).round().max(1.0)))
                }
            };
            let res = res.unwrap_or_else(|e| {
                DubOutcome::failed(
                    DubFailureKind::Erreur,
                    format!("Doublage impossible : {}", short(&e)),
                )
            });
            this.finish(id, &job, key, log_id, res);
            {
                let mut st = this.st();
                if st.running.as_ref().is_some_and(|r| r.id == id) {
                    st.running = None;
                }
            }
            this.pump();
        });
    }

    fn end_log(&self, log_id: Option<i64>, ok: bool, detail: &str) {
        if let Some(l) = log_id {
            let _ = self
                .db()
                .with(|c| crate::ingest_db::log_ingest_end(c, l, ok, detail));
        }
    }

    /// Suite d'un travail terminé : remise en file, enregistrement, journaux.
    fn finish(
        &self,
        id: u64,
        job: &DubJob,
        key: Option<String>,
        log_id: Option<i64>,
        res: DubOutcome,
    ) {
        let match_id = job.match_id;
        let (stopped, gpu_yield) = {
            let st = self.st();
            st.running
                .as_ref()
                .filter(|r| r.id == id)
                .map_or((false, false), |r| (r.stopped, r.gpu_yield))
        };
        if stopped {
            self.end_log(log_id, true, "arrêté à la demande");
            self.log(&format!(
                "[doublage] match {match_id} arrêté à la demande ; ce qui est doublé reste disponible"
            ));
            return;
        }
        if gpu_yield || res.yielded == Some(DubYield::Gpu) {
            self.end_log(
                log_id,
                true,
                "interrompu : une traduction a besoin de la carte graphique",
            );
            {
                let mut st = self.st();
                if !st.queue.iter().any(|j| j.match_id == match_id) {
                    st.queue.insert(0, job.clone());
                }
            }
            self.log(&format!(
                "[doublage] match {match_id} en pause : une traduction a besoin de la carte graphique ; reprise ensuite"
            ));
            return;
        }
        if let Some(why) = res.yielded {
            // Ni succès ni échec : reprise après la lecture.
            self.end_log(log_id, true, &res.reason);
            {
                let mut st = self.st();
                if let DubYield::Quota(wait) = why {
                    // Au plus une semaine (quota hebdomadaire).
                    let wait = chrono::Duration::seconds(wait.min(8 * 86_400) as i64);
                    st.quota.insert(match_id, Utc::now() + wait);
                }
                if !st.queue.iter().any(|j| j.match_id == match_id) {
                    st.queue.push(job.clone());
                }
            }
            self.log(&format!(
                "[doublage] match {match_id} en pause : {} ; reprise ensuite",
                why.text()
            ));
            return;
        }
        let prev = self.record(match_id);
        let same_key = prev
            .as_ref()
            .and_then(|p| p.key.as_deref())
            .is_none_or(|k| Some(k) == key.as_deref());
        let kind = if res.ok {
            None
        } else {
            Some(res.kind.unwrap_or(DubFailureKind::Erreur))
        };
        let kind_s = kind.map(DubFailureKind::as_str);
        let failures = if res.ok {
            0.0
        } else {
            (if same_key {
                prev.as_ref().and_then(|p| p.failures).unwrap_or(0.0)
            } else {
                0.0
            }) + if quick_retry(kind_s) { 0.0 } else { 1.0 }
        };
        let net_failures = if quick_retry(kind_s) {
            (if same_key && quick_retry(prev.as_ref().and_then(|p| p.kind.as_deref())) {
                prev.as_ref().and_then(|p| p.net_failures).unwrap_or(0.0)
            } else {
                0.0
            }) + 1.0
        } else {
            0.0
        };
        let mut rec = Map::new();
        rec.insert("at".into(), Value::from(self.now_iso()));
        rec.insert("ok".into(), Value::from(res.ok));
        rec.insert("failures".into(), crate::api::js_num_value(failures));
        rec.insert("reason".into(), Value::from(res.reason.clone()));
        rec.insert("key".into(), key.map_or(Value::Null, Value::from));
        if let Some(k) = kind_s {
            rec.insert("kind".into(), Value::from(k));
        }
        if net_failures != 0.0 {
            rec.insert("netFailures".into(), crate::api::js_num_value(net_failures));
        }
        self.set_record(match_id, &Value::Object(rec));
        self.end_log(log_id, res.ok, &res.reason);
        if res.ok {
            self.log(&format!(
                "[doublage] match {match_id} terminé : {}",
                res.reason
            ));
        } else {
            self.log_error(&format!("[doublage] match {match_id} : {}", res.reason));
        }
        // Tant que la traduction peut publier d'autres tronçons, le doublage revient en file.
        if res.ok && self.translation_pending(match_id) {
            let requeued = {
                let mut st = self.st();
                if st.queue.iter().any(|j| j.match_id == match_id) {
                    false
                } else {
                    st.queue.push(job.clone());
                    true
                }
            };
            if requeued {
                self.log(&format!(
                    "[doublage] match {match_id} : la traduction continue, la suite sera doublée ensuite"
                ));
            }
        }
    }

    /// Le match est regardé : son doublage, s'il a été demandé et attend en
    /// file, passe en tête. Regarder un match ne lance jamais son doublage.
    pub fn prioritize_on_view(&self, match_id: i64) {
        let pos = self.queue_position(match_id);
        if pos.is_none_or(|p| p == 1) || self.running_match_id() == Some(match_id) {
            return;
        }
        let mut st = self.st();
        if let Some(i) = st.queue.iter().position(|j| j.match_id == match_id) {
            let j = st.queue.remove(i);
            st.queue.insert(0, j);
        }
    }

    /// « Arrêter le doublage » : retiré de la file, ou interrompu s'il tourne ;
    /// ce qui est doublé reste jouable.
    pub fn stop(&self, match_id: i64) -> DubStopResult {
        let (running, queued) = {
            let st = self.st();
            (
                st.running
                    .as_ref()
                    .is_some_and(|r| r.job.match_id == match_id && !r.stopped),
                position_in(&st.queue, match_id).is_some(),
            )
        };
        if !running && !queued {
            return DubStopResult {
                stopped: false,
                message: "Aucun doublage en cours pour ce match".into(),
            };
        }
        self.st().queue.retain(|j| j.match_id != match_id);
        let key = self.current_track(match_id).map(|t| commentary_key(&t));
        self.set_record(
            match_id,
            &json!({ "at": self.now_iso(), "ok": true, "failures": 0, "reason": "doublage arrêté", "key": key, "stopped": true }),
        );
        self.log(&format!("[doublage] match {match_id} : arrêt demandé"));
        if running {
            let mut st = self.st();
            if let Some(r) = st
                .running
                .as_mut()
                .filter(|r| r.job.match_id == match_id && !r.stopped)
            {
                r.stopped = true;
                r.signal.abort();
            }
        }
        self.pump();
        DubStopResult {
            stopped: true,
            message: "Doublage arrêté. Les passages déjà doublés restent disponibles.".into(),
        }
    }

    /// Efface le doublage d'un match (lignes et fichiers) ; refusé pendant le doublage.
    pub fn erase(&self, match_id: i64) -> Result<(), String> {
        if self.running_match_id() == Some(match_id) {
            return Err("Doublage en cours : arrêtez-le d'abord".into());
        }
        self.st().queue.retain(|j| j.match_id != match_id);
        self.db()
            .with(|c| ddb::delete_dub(c, match_id))
            .map_err(|e| e.to_string())?;
        erase_files(match_id);
        let _ = self.db().with(|c| {
            c.execute(
                "DELETE FROM kv_cache WHERE key = ?1 OR key = ?2",
                [format!("dub:{match_id}"), dub_stats_key(match_id)],
            )
        });
        self.log(&format!("[doublage] match {match_id} : doublage effacé"));
        Ok(())
    }

    fn no_work_reason(&self, match_id: i64) -> Option<&'static str> {
        let t = self.current_track(match_id)?;
        if entirely_untranslated(&t) {
            return (self.commentary().running_match_id() != Some(match_id)).then_some(NO_FRENCH);
        }
        let d = self.dub_track(match_id)?;
        (d.commentary_key == commentary_key(&t) && d.complete == 1)
            .then_some("Ce match est déjà doublé")
    }

    /// Demande EXPLICITE depuis la fiche (« VF doublée »). Sous-titres
    /// incomplets : la traduction est d'abord mise en file, explicite elle aussi.
    pub fn request(&self, match_id: i64) -> DubRequestResult {
        if let Some(d) = self.disabled_reason() {
            return DubRequestResult::new(false, false, format!("Doublage inactif : {d}"));
        }
        if let Some(Value::Object(mut raw)) = self.record_raw(match_id) {
            if raw.get("stopped").and_then(Value::as_bool) == Some(true) {
                // Repris après un arrêt.
                raw.shift_remove("stopped");
                raw.insert("at".into(), Value::from(self.now_iso()));
                raw.insert("reason".into(), Value::from("doublage repris"));
                self.set_record(match_id, &Value::Object(raw));
            }
        }
        if let Some(reason) = self.no_work_reason(match_id) {
            return DubRequestResult::new(false, false, reason);
        }
        let mut translation = None;
        if !self.0.commentary.ready(match_id) {
            let c = self.0.commentary.enqueue(
                match_id,
                EnqueueOptions {
                    priority: true,
                    explicit: true,
                    force: false,
                },
            );
            translation = Some(c.message.clone());
            if !c.queued && !c.started && !self.has_work(match_id) {
                return DubRequestResult {
                    translation,
                    ..DubRequestResult::new(false, false, c.message)
                };
            }
        }
        // Demande explicite : retenter tout de suite (forfait changé entre-temps).
        self.st().quota.remove(&match_id);
        let r = self.enqueue(match_id, true);
        // Une pré-traduction de fond d'un autre match qui tient la carte
        // graphique lui laisse la place (elle reprendra ensuite).
        if r.queued || r.started {
            self.0.commentary.yield_to_dub(match_id);
        }
        let message = if r.queued && !r.started && translation.is_some() {
            "Doublage demandé, traduction des commentaires en cours".to_string()
        } else {
            r.message.clone()
        };
        DubRequestResult {
            message,
            translation,
            ..r
        }
    }

    // ------------------------------------------------------------ activité et manifeste

    /// Panneau « En cours de traitement ».
    pub fn activity(&self) -> DubActivity {
        let (running, queued) = {
            let st = self.st();
            (
                st.running.as_ref().filter(|r| !r.stopped).map(|r| {
                    (
                        r.job.match_id,
                        r.progress.as_ref().map_or(0.0, |p| p.done),
                        r.progress.as_ref().map_or(0.0, |p| p.total),
                    )
                }),
                st.queue.iter().map(|j| j.match_id).collect::<Vec<_>>(),
            )
        };
        let waiting_for_gpu = running.is_none()
            && !queued.is_empty()
            && queued.iter().all(|&id| self.gpu_holder(id).is_some());
        DubActivity {
            running: running.map(|(match_id, done, total)| DubRunningActivity {
                match_id,
                done,
                total,
                watched: self.0.commentary.viewer_active(match_id),
            }),
            queued,
            waiting_for_gpu,
        }
    }

    /// Statut, tronçons prêts (URL de l'audio), voix utilisées.
    pub fn manifest(&self, match_id: i64) -> DubManifest {
        if let Some(d) = self.disabled_reason() {
            let mut m = DubManifest::new("disabled", Vec::new(), Vec::new());
            m.reason = Some(d);
            return m;
        }
        let track = self.current_track(match_id);
        // Une ancienne version a pu publier uniquement du silence quand le
        // traducteur a échoué sur toutes les répliques. Garder la VO disponible.
        if track.as_ref().is_some_and(entirely_untranslated)
            && self.commentary().running_match_id() != Some(match_id)
        {
            let mut m = DubManifest::new("failed", Vec::new(), Vec::new());
            m.reason = Some(NO_FRENCH.into());
            return m;
        }
        let dub = self.dub_track(match_id);
        let valid = match (&track, &dub) {
            (Some(t), Some(d)) => d.commentary_key == commentary_key(t),
            _ => false,
        };
        let chunks: Vec<DubManifestChunk> = if valid {
            self.db()
                .with(|c| ddb::get_dub_chunks(c, match_id))
                .unwrap_or_default()
                .into_iter()
                .map(|c| {
                    let v = crate::time::parse_instant(&c.created_at)
                        .map_or(0, |d| d.timestamp_millis());
                    DubManifestChunk {
                        idx: c.idx,
                        start: c.start_ts,
                        end: c.end_ts,
                        url: format!("/api/matches/{match_id}/dub/{}?v={v}", c.idx),
                        speech: crate::jsval::js_parse(&c.speech).unwrap_or_else(|| json!([])),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let voices: Vec<(String, String)> = match (&dub, valid) {
            (Some(d), true) => DubSpeakers::parse(&d.speakers).labels(),
            _ => Vec::new(),
        };
        let (running_here, any_running, progress, waiting_job, quota) = {
            let st = self.st();
            let here = st
                .running
                .as_ref()
                .filter(|r| r.job.match_id == match_id && !r.stopped);
            (
                here.is_some(),
                st.running.is_some(),
                here.and_then(|r| r.progress.clone()),
                position_in(&st.queue, match_id).map(|p| (p, st.queue[p - 1].clone())),
                Self::quota_until(&st, match_id),
            )
        };
        if running_here {
            let mut m = DubManifest::new("running", chunks, voices);
            if let Some(p) = progress
                .as_ref()
                .filter(|p| p.total != 0.0 && !p.total.is_nan())
            {
                m.progress = Some((p.done, p.total));
            }
            m.step = progress.and_then(|p| p.step).filter(|s| !s.is_empty());
            return m;
        }
        if let Some((position, job)) = waiting_job {
            let reason = if let Some(at) = quota {
                quota_text(at)
            } else if self.waits_for_subtitles(&job) {
                "en attente des prochains sous-titres français".to_string()
            } else if let Some(h) = self.gpu_holder(match_id) {
                format!("en attente du GPU : {h} passe d’abord, le doublage reprend ensuite")
            } else if any_running {
                format!("en file (position {position}) : un autre match est en cours de doublage")
            } else {
                format!("en file (position {position})")
            };
            let mut m = DubManifest::new("waiting", chunks, voices);
            m.reason = Some(reason);
            return m;
        }
        if valid && dub.as_ref().is_some_and(|d| d.complete == 1) {
            return DubManifest::new("ready", chunks, voices);
        }
        let rec = self.record(match_id);
        if rec.as_ref().is_some_and(|r| r.stopped) {
            let status = if chunks.is_empty() { "none" } else { "partial" };
            let mut m = DubManifest::new(status, chunks, voices);
            m.reason = Some("doublage arrêté".into());
            m.stopped = true;
            return m;
        }
        let Some(track) = track else {
            let mut m = DubManifest::new("none", chunks, voices);
            m.reason = Some("pas encore de sous-titres français".into());
            return m;
        };
        let key = commentary_key(&track);
        let failed = rec
            .filter(|r| !r.ok && r.key.as_deref().is_none_or(|k| k == key))
            .map(|r| r.reason)
            .filter(|r| !r.is_empty());
        if !chunks.is_empty() {
            let mut m = DubManifest::new("partial", chunks, voices);
            m.reason = failed;
            return m;
        }
        if let Some(f) = failed {
            let mut m = DubManifest::new("failed", chunks, voices);
            m.reason = Some(f);
            return m;
        }
        DubManifest::new("none", chunks, voices)
    }
}
