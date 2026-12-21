//! File de traduction des commentaires des replays (équivalent de
//! `src/lib/commentary.ts`) — portée en Rust à l'étape 6b ; le service est
//! construit au démarrage (`state::Media`), servi par `routes_media` et
//! alimenté par le cron (`scheduler`).
//!
//! TRADUCTION À LA DEMANDE, devant la tête de lecture : tronçons (1 à
//! 2 min) à partir de la position du spectateur — audio (ffmpeg) → Whisper →
//! filtre des hallucinations, sous-titres → traduction → publication du
//! tronçon (`commentary_cues` + `commentary_chunks`) → tronçon suivant.
//! Sans signe de vie du spectateur, le travail se met en pause et les
//! modèles sont déchargés ; en tâche de fond, seule la fenêtre de nuit
//! (`COMMENTARY_NIGHT_WINDOW`) traduit les matchs récents.
//!
//! File : un seul travail à la fois (GPU partagé). Backoff (état dans
//! `kv_cache`, clé `commentary:<id>`) : flux vidéo ou service injoignable →
//! nouvel essai rapide (15 min → 6 h), sans compter dans l'abandon ; autre
//! échec → 1 h, 4 h, 16 h, 24 h, puis abandon tant que la vidéo ne change pas.
//!
//! # Service
//!
//! [`Commentary`] porte l'état de la file (en mémoire, comme le
//! `globalThis.__commentaryQueue` de Node) : un seul par processus, partagé
//! par `Clone` (`Arc`). Il doit être utilisé dans un runtime Tokio (les
//! travaux sont lancés par `tokio::spawn`). Ses méthodes de file sont
//! synchrones, comme celles de Node (base SQLite locale lue directement).
//!
//! # Point de branchement
//!
//! [`Commentary::set_gpu_gate`] (`__commentaryGpuGate`) : appelé de façon
//! synchrone au démarrage de chaque travail de traduction ; rend `None` s'il
//! n'y a rien à libérer (la traduction part aussitôt), sinon une attente.
//!
//! Le service partage la table des spectateurs et l'horloge
//! ([`Commentary::viewers`], [`Commentary::now`]). Les routes appellent
//! [`Commentary::status`],
//! [`Commentary::served_cues`], [`Commentary::touch_viewer`],
//! [`Commentary::nudge`], [`Commentary::prioritize_on_view`] ; le cron
//! [`Commentary::enqueue_recent`].

mod plan;
mod run;
mod workdir;

pub use plan::{
    analysis_sources, audio_sources, backoff_ms, chunk_at, chunk_cues, chunk_name, chunk_words,
    covered_from, cues_from_chunks, network_backoff_ms, next_chunk, pick_analysis_source,
    pick_audio_source, plan_chunks, words_from_chunks, AnalysisSource, ChunkCue, ChunkPlan,
    SourceKind, StreamInfo, CHUNK_OVERLAP_SEC, MAX_AUTO_FAILURES,
};
pub use run::{
    CloseFn, CommentaryDeps, EnvelopeFn, ExtractFn, ExtractRequest, OpenTranscriberFn,
    OpenTranslatorFn, ResolveStreamFn, SessionTranscribeFn, TranscribeFn, Transcriber, TranslateFn,
    TranslatorSession,
};
pub use workdir::{prune_work_dirs, work_dir};

use crate::commentary_db::{self as cdb, CommentaryCueRow, CommentaryTrackRow};
use crate::db::{self, Db, MatchRow};
use crate::media::abort::AbortSignal;
use crate::media::commentary_ai::{
    commentary_config, is_quota_error, quota_pause_ms, CommentaryConfig, Service, ServiceError,
};
use crate::media::viewers::{viewers, Viewers};
use crate::settings::Settings;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::Notify;

/// Futur « boxé » des dépendances et crochets injectables.
pub type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Horloge (ms depuis l'époque, comme `Date.now()`), injectable pour les tests.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// `Number(process.env[name]) || def` (absente, vide, non numérique ou 0 : `def`).
pub(crate) fn env_num_or(name: &str, def: f64) -> f64 {
    let n = std::env::var(name)
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    if n.is_nan() || n == 0.0 {
        def
    } else {
        n
    }
}

// ---------------------------------------------------------------- contrat de l'API

/// Phase d'un travail (`CommentaryPhase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentaryPhase {
    Extraction,
    Preparation,
    Transcription,
    Traduction,
}

impl CommentaryPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            CommentaryPhase::Extraction => "extraction",
            CommentaryPhase::Preparation => "preparation",
            CommentaryPhase::Transcription => "transcription",
            CommentaryPhase::Traduction => "traduction",
        }
    }
}

/// Avancement d'un travail (`CommentaryProgress`). Extraction, transcription,
/// traduction : en tronçons ; préparation : téléchargement d'un modèle, en Mo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommentaryProgress {
    pub phase: CommentaryPhase,
    pub done: f64,
    pub total: f64,
    /// Secondes de vidéo couvertes par les sous-titres publiés jusqu'ici.
    pub available_until: Option<f64>,
}

/// Rappel d'avancement d'un travail.
pub type ProgressFn = Arc<dyn Fn(CommentaryProgress) + Send + Sync>;

/// Statut de la traduction d'un match (`CommentaryStatus`, contrat de l'API).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentaryStatus {
    /// 'disabled' | 'none' | 'queued' | 'running' | 'ready' | 'failed'.
    pub status: &'static str,
    pub phase: Option<CommentaryPhase>,
    pub progress: Option<(f64, f64)>,
    pub available_until: Option<f64>,
    pub position: Option<usize>,
    pub covered: Option<Vec<[f64; 2]>>,
    pub reason: Option<String>,
    /// (transcription, traduction).
    pub models: Option<(String, String)>,
    /// Arrêtée à la demande (« Arrêter la traduction ») : ni lancement à la
    /// lecture ni travail de fond, jusqu'à « Reprendre la traduction ».
    pub stopped: bool,
    /// Temps restant estimé avant la fin de la traduction du match (s),
    /// d'après le rythme du travail en cours.
    pub eta_sec: Option<f64>,
}

/// Temps restant d'un travail : rythme mesuré depuis son premier avancement
/// (`pace` : instant en ms, tronçons faits alors). `None` tant que deux
/// tronçons ne sont pas passés (estimation trop fragile) ou s'il ne reste rien.
pub fn eta_sec(pace: Option<(f64, f64)>, now_ms: f64, done: f64, total: f64) -> Option<f64> {
    let (t0, d0) = pace?;
    let made = done - d0;
    let left = total - done;
    let elapsed = (now_ms - t0) / 1000.0;
    if made < 2.0 || left <= 0.0 || elapsed <= 0.0 {
        return None;
    }
    Some((elapsed / made * left).round())
}

impl CommentaryStatus {
    fn new(status: &'static str) -> Self {
        CommentaryStatus {
            status,
            phase: None,
            progress: None,
            available_until: None,
            position: None,
            covered: None,
            reason: None,
            models: None,
            stopped: false,
            eta_sec: None,
        }
    }

    /// Objet JSON de Node, clés dans l'ordre où chaque branche de
    /// `commentaryStatus` les écrit.
    pub fn to_json(&self) -> Value {
        use crate::api::js_num_value as n;
        let mut m = Map::new();
        m.insert("status".into(), Value::from(self.status));
        if let Some(p) = self.phase {
            m.insert("phase".into(), Value::from(p.as_str()));
        }
        if let Some((d, t)) = self.progress {
            m.insert("progress".into(), json!({ "done": n(d), "total": n(t) }));
        }
        if let Some(p) = self.position {
            m.insert("position".into(), Value::from(p));
        }
        let models = self
            .models
            .as_ref()
            .map(|(t, l)| json!({ "transcribe": t, "translate": l }));
        if self.status == "ready" {
            if let Some(v) = models.clone() {
                m.insert("models".into(), v);
            }
        }
        if let Some(r) = &self.reason {
            m.insert("reason".into(), Value::from(r.clone()));
        }
        if let Some(u) = self.available_until {
            m.insert("available_until".into(), n(u));
        }
        if let Some(c) = &self.covered {
            m.insert(
                "covered".into(),
                Value::Array(c.iter().map(|[a, b]| json!([n(*a), n(*b)])).collect()),
            );
        }
        if self.status != "ready" {
            if let Some(v) = models {
                m.insert("models".into(), v);
            }
        }
        if self.stopped {
            m.insert("stopped".into(), Value::Bool(true));
        }
        if let Some(e) = self.eta_sec {
            m.insert("eta_sec".into(), n(e));
        }
        Value::Object(m)
    }
}

/// Nature d'un échec (`CommentaryFailureKind`) : `Reseau` et `Service` sont
/// réessayés vite, sans compter dans l'abandon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Reseau,
    Service,
    Contenu,
    Erreur,
}

impl FailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FailureKind::Reseau => "reseau",
            FailureKind::Service => "service",
            FailureKind::Contenu => "contenu",
            FailureKind::Erreur => "erreur",
        }
    }

    fn parse(s: &str) -> Option<FailureKind> {
        Some(match s {
            "reseau" => FailureKind::Reseau,
            "service" => FailureKind::Service,
            "contenu" => FailureKind::Contenu,
            "erreur" => FailureKind::Erreur,
            _ => return None,
        })
    }
}

/// `quickRetry`.
fn quick_retry(k: Option<FailureKind>) -> bool {
    matches!(k, Some(FailureKind::Reseau | FailureKind::Service))
}

/// Dernier résultat d'un match (`CommentaryRecord`, `kv_cache` `commentary:<id>`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentaryRecord {
    pub at: String,
    pub ok: bool,
    /// Absent du JSON : `None` (se comporte comme `undefined` côté Node).
    pub failures: Option<f64>,
    pub net_failures: Option<f64>,
    pub kind: Option<FailureKind>,
    pub reason: String,
    pub ok_id: Option<String>,
}

impl CommentaryRecord {
    pub fn from_json(v: &Value) -> Option<CommentaryRecord> {
        let o = v.as_object()?;
        Some(CommentaryRecord {
            at: crate::js::str_or_empty(o.get("at")),
            ok: crate::js::truthy(o.get("ok")),
            failures: o.get("failures").and_then(Value::as_f64),
            net_failures: o.get("netFailures").and_then(Value::as_f64),
            kind: o
                .get("kind")
                .and_then(Value::as_str)
                .and_then(FailureKind::parse),
            reason: crate::js::str_or_empty(o.get("reason")),
            ok_id: o.get("okId").and_then(Value::as_str).map(String::from),
        })
    }

    /// Objet écrit par Node : `{ at, ok, failures, reason, okId, kind?, netFailures? }`.
    pub fn to_json(&self) -> Value {
        use crate::api::js_num_value as n;
        let mut m = Map::new();
        m.insert("at".into(), Value::from(self.at.clone()));
        m.insert("ok".into(), Value::from(self.ok));
        m.insert("failures".into(), n(self.failures.unwrap_or(0.0)));
        m.insert("reason".into(), Value::from(self.reason.clone()));
        m.insert(
            "okId".into(),
            self.ok_id.clone().map_or(Value::Null, Value::from),
        );
        if let Some(k) = self.kind {
            m.insert("kind".into(), Value::from(k.as_str()));
        }
        if let Some(nf) = self.net_failures.filter(|x| *x != 0.0) {
            m.insert("netFailures".into(), n(nf));
        }
        Value::Object(m)
    }
}

fn parse_ms(at: &str) -> f64 {
    crate::time::parse_instant(at).map_or(f64::NAN, |d| d.timestamp_millis() as f64)
}

/// `commentaryRetryAllowed` : une mise en file AUTOMATIQUE est-elle permise
/// maintenant (`now` en ms) ?
pub fn commentary_retry_allowed(
    rec: Option<&CommentaryRecord>,
    ok_id: Option<&str>,
    now: f64,
) -> bool {
    let Some(rec) = rec else { return true };
    if rec.ok {
        return true; // succès : seule l'absence de piste pour la vidéo actuelle compte
    }
    if let (Some(a), Some(b)) = (
        ok_id.filter(|s| !s.is_empty()),
        rec.ok_id.as_deref().filter(|s| !s.is_empty()),
    ) {
        if a != b {
            return true; // nouvelle vidéo : on repart de zéro
        }
    }
    let at = parse_ms(&rec.at);
    if quick_retry(rec.kind) {
        return now - at >= network_backoff_ms_f(rec.net_failures.unwrap_or(1.0));
    }
    let failures = rec.failures.unwrap_or(f64::NAN);
    if failures >= MAX_AUTO_FAILURES as f64 {
        return false;
    }
    now - at >= backoff_ms_f(failures)
}

fn backoff_ms_f(f: f64) -> f64 {
    if f <= 0.0 {
        return 0.0;
    }
    crate::js::min(24.0 * 3_600_000.0, 3_600_000.0 * 4f64.powf(f - 1.0))
}

fn network_backoff_ms_f(f: f64) -> f64 {
    if f <= 0.0 {
        return 0.0;
    }
    crate::js::min(6.0 * 3_600_000.0, 15.0 * 60_000.0 * 2f64.powf(f - 1.0))
}

/// Erreur d'un travail ou d'une dépendance : panne d'un service
/// (transcription, traduction : échec « service ») ou autre (échec « erreur »).
#[derive(Debug, Clone, PartialEq)]
pub enum CommentaryError {
    Service(ServiceError),
    Other(String),
}

impl CommentaryError {
    pub fn message(&self) -> &str {
        match self {
            CommentaryError::Service(e) => &e.message,
            CommentaryError::Other(m) => m,
        }
    }

    /// `new ServiceError(msg, service)`.
    pub fn service(message: impl Into<String>, service: Service) -> Self {
        CommentaryError::Service(ServiceError {
            message: message.into(),
            service,
        })
    }
}

impl std::fmt::Display for CommentaryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl From<ServiceError> for CommentaryError {
    fn from(e: ServiceError) -> Self {
        CommentaryError::Service(e)
    }
}

impl From<crate::media::commentary_ai::AiError> for CommentaryError {
    fn from(e: crate::media::commentary_ai::AiError) -> Self {
        match e {
            crate::media::commentary_ai::AiError::Service(s) => CommentaryError::Service(s),
            crate::media::commentary_ai::AiError::Other(m) => CommentaryError::Other(m),
        }
    }
}

impl From<String> for CommentaryError {
    fn from(m: String) -> Self {
        CommentaryError::Other(m)
    }
}

/// Résultat d'un travail (`CommentaryOutcome`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentaryOutcome {
    pub ok: bool,
    pub reason: String,
    pub kind: Option<FailureKind>,
    /// Mis en pause (plus de spectateur, fin de la fenêtre de nuit) : ni succès ni échec.
    pub paused: bool,
}

impl CommentaryOutcome {
    pub fn ok(reason: impl Into<String>) -> Self {
        CommentaryOutcome {
            ok: true,
            reason: reason.into(),
            kind: None,
            paused: false,
        }
    }

    pub fn failed(kind: FailureKind, reason: impl Into<String>) -> Self {
        CommentaryOutcome {
            ok: false,
            reason: reason.into(),
            kind: Some(kind),
            paused: false,
        }
    }

    pub fn paused(reason: impl Into<String>) -> Self {
        CommentaryOutcome {
            ok: false,
            reason: reason.into(),
            kind: None,
            paused: true,
        }
    }
}

/// Un travail de la file (`Job`).
#[derive(Debug, Clone)]
pub struct Job {
    pub match_id: i64,
    /// Relance explicite (« retry ») : refait même une piste prête.
    pub force: bool,
    /// Demandé par quelqu'un qui regarde la fiche : passe devant un travail de fond.
    pub viewer: bool,
    /// Demande EXPLICITE : traduit jusqu'au bout, fiche fermée, hors fenêtre.
    /// Partagé : une demande explicite pendant le travail le rend explicite.
    explicit: Arc<AtomicBool>,
}

impl Job {
    pub fn new(match_id: i64, force: bool) -> Job {
        Job {
            match_id,
            force,
            viewer: false,
            explicit: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with(match_id: i64, force: bool, viewer: bool, explicit: bool) -> Job {
        Job {
            match_id,
            force,
            viewer,
            explicit: Arc::new(AtomicBool::new(explicit)),
        }
    }

    pub fn explicit(&self) -> bool {
        self.explicit.load(Ordering::SeqCst)
    }

    /// Copie détachée (`{ ...job }`) : la valeur d'`explicit` est recopiée.
    fn copy(&self, viewer: bool) -> Job {
        Job::with(self.match_id, self.force, viewer, self.explicit())
    }
}

/// Pilotage d'un travail par la file (`CommentaryControl`).
#[derive(Clone)]
pub struct CommentaryControl {
    /// Continuer ? Sinon pause après le tronçon en cours (modèles déchargés).
    pub keep_going: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Position (s) à traduire en priorité (celle du spectateur).
    pub target: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// Quelqu'un regarde ce match.
    pub watching: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    /// Vidéo en lecture : pas plus de `COMMENTARY_MAX_LEAD_SEC` d'avance.
    pub playing: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl CommentaryControl {
    /// `RUN_TO_END` : jusqu'au bout, depuis le début.
    pub fn run_to_end() -> Self {
        CommentaryControl {
            keep_going: Arc::new(|| true),
            target: Arc::new(|| 0.0),
            watching: None,
            playing: None,
        }
    }
}

/// Exécuteur d'un travail (`CommentaryRunner`) ; par défaut
/// [`Commentary::run_commentary`] avec les dépendances du service.
pub type Runner = Arc<
    dyn Fn(
            Job,
            ProgressFn,
            AbortSignal,
            CommentaryControl,
        ) -> BoxFut<Result<CommentaryOutcome, CommentaryError>>
        + Send
        + Sync,
>;

/// Crochet `__commentaryGpuGate` (voir la documentation du module).
pub type GpuGate = Arc<dyn Fn() -> Option<BoxFut<()>> + Send + Sync>;

/// Matchs dont le doublage DEMANDÉ tient ou attend la carte graphique : la
/// traduction de fond des autres matchs attend.
pub type DubGpuReservations = Arc<dyn Fn() -> Vec<i64> + Send + Sync>;

/// Options d'une mise en file (`enqueueCommentary`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnqueueOptions {
    /// En tête de file (demande de quelqu'un qui regarde la fiche).
    pub priority: bool,
    /// Refait même une piste déjà prête.
    pub force: bool,
    /// Demande explicite : jusqu'au bout.
    pub explicit: bool,
}

/// Résultat d'une mise en file (`CommentaryEnqueueResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueResult {
    pub queued: bool,
    pub started: bool,
    pub position: Option<usize>,
    pub message: String,
}

impl EnqueueResult {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("queued".into(), Value::from(self.queued));
        m.insert("started".into(), Value::from(self.started));
        if let Some(p) = self.position {
            m.insert("position".into(), Value::from(p));
        }
        m.insert("message".into(), Value::from(self.message.clone()));
        Value::Object(m)
    }
}

/// Travail en cours vu par le panneau d'activité.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningActivity {
    pub match_id: i64,
    pub phase: Option<CommentaryPhase>,
    pub done: f64,
    pub total: f64,
    pub watched: bool,
}

/// Activité de la file (`CommentaryActivity`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentaryActivity {
    pub running: Option<RunningActivity>,
    /// Matchs en attente, dans l'ordre.
    pub queued: Vec<i64>,
    /// Des travaux de fond attendent la fin d'une lecture.
    pub waiting_for_viewer: bool,
}

impl CommentaryActivity {
    /// Objet de Node (`{ running: { matchId, phase, done, total, watched } | null, queued, waitingForViewer }`).
    pub fn to_json(&self) -> Value {
        use crate::api::js_num_value as n;
        json!({
            "running": self.running.as_ref().map(|r| json!({
                "matchId": r.match_id,
                "phase": r.phase.map(CommentaryPhase::as_str),
                "done": n(r.done),
                "total": n(r.total),
                "watched": r.watched,
            })),
            "queued": self.queued,
            "waitingForViewer": self.waiting_for_viewer,
        })
    }
}

/// Réglages du service (injectables pour les tests).
#[derive(Clone)]
pub struct CommentaryOptions {
    /// Table des spectateurs (par défaut celle du processus).
    pub viewers: &'static Viewers,
    /// Horloge des spectateurs, des enregistrements et de la fenêtre de nuit.
    pub clock: Clock,
    /// `ffmpegAvailable`.
    pub ffmpeg_available: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Default for CommentaryOptions {
    fn default() -> Self {
        CommentaryOptions {
            viewers: viewers(),
            clock: Arc::new(crate::media::viewers::now_ms),
            ffmpeg_available: Arc::new(crate::media::audio::ffmpeg_available),
        }
    }
}

// ---------------------------------------------------------------- état de la file

struct Running {
    id: u64,
    job: Job,
    progress: Option<CommentaryProgress>,
    dub_parallel: bool,
    /// Premier avancement en tronçons de ce travail : (instant en ms, tronçons
    /// faits). Sert à estimer le temps restant.
    pace: Option<(f64, f64)>,
    ok_id: Option<String>,
    signal: AbortSignal,
    /// Interrompu pour laisser passer un match regardé : remis en file, sans compter d'échec.
    preempted: bool,
    /// Arrêté à la demande : ni remis en file ni compté comme un échec.
    stopped: bool,
}

#[derive(Default)]
struct QueueState {
    /// Arrêt du serveur demandé : plus aucun travail ne démarre.
    shutdown: bool,
    queue: Vec<Job>,
    running: Option<Running>,
    next_id: u64,
    /// Quota du service de traduction en ligne épuisé : aucun travail ne part
    /// avant cette heure (ms), sauf si la configuration de la traduction change.
    quota: Option<QuotaPause>,
}

/// File en pause après un quota épuisé.
#[derive(Debug, Clone)]
pub(crate) struct QuotaPause {
    pub until: f64,
    /// Configuration du service au moment de la pause (une autre la lève).
    pub config: String,
}

#[derive(Default)]
struct Hooks {
    gpu_gate: Option<GpuGate>,
    dub_gpu: Option<DubGpuReservations>,
}

pub(crate) struct Inner {
    db: Db,
    opts: CommentaryOptions,
    pub(crate) deps: CommentaryDeps,
    state: Mutex<QueueState>,
    hooks: Mutex<Hooks>,
    runner: Mutex<Option<Runner>>,
    repump: Mutex<Option<tokio::task::JoinHandle<()>>>,
    idle: Notify,
}

/// Service de traduction des commentaires (file, statuts, travaux).
#[derive(Clone)]
pub struct Commentary(pub(crate) Arc<Inner>);

/// `jobTimeoutMs` : `COMMENTARY_TIMEOUT_MS`, 6 h par défaut.
fn job_timeout_ms() -> f64 {
    let n = std::env::var("COMMENTARY_TIMEOUT_MS")
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    if n.is_finite() && n > 0.0 {
        n
    } else {
        6.0 * 3_600_000.0
    }
}

/// Identifiant de replay non vide (`m.video_ok_id` vrai au sens JavaScript).
fn ok_id_of(m: &MatchRow) -> Option<&str> {
    m.video_ok_id.as_deref().filter(|s| !s.is_empty())
}

impl Commentary {
    /// Service de production : spectateurs du processus, horloge réelle,
    /// dépendances par défaut (flux résolus par le proxy vidéo `video`).
    pub fn new(db: Db, video: crate::video::Video) -> Commentary {
        Commentary::with_options(
            db,
            CommentaryDeps::defaults(video),
            CommentaryOptions::default(),
        )
    }

    /// Service aux dépendances et réglages choisis (tests).
    pub fn with_options(db: Db, deps: CommentaryDeps, opts: CommentaryOptions) -> Commentary {
        Commentary(Arc::new(Inner {
            db,
            opts,
            deps,
            state: Mutex::new(QueueState::default()),
            hooks: Mutex::new(Hooks::default()),
            runner: Mutex::new(None),
            repump: Mutex::new(None),
            idle: Notify::new(),
        }))
    }

    fn weak(&self) -> Weak<Inner> {
        Arc::downgrade(&self.0)
    }

    fn st(&self) -> MutexGuard<'_, QueueState> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Base partagée.
    pub fn db(&self) -> &Db {
        &self.0.db
    }

    /// Instant courant (horloge du service).
    pub fn now(&self) -> f64 {
        (self.0.opts.clock)()
    }

    /// Table des spectateurs du service (partagée avec l'analyse vidéo).
    pub fn viewers(&self) -> &'static Viewers {
        self.0.opts.viewers
    }

    // ------------------------------------------------------------ crochets

    /// Pose le crochet des doublages demandés qui tiennent la carte graphique.
    pub fn set_dub_gpu_reservations(&self, f: Option<DubGpuReservations>) {
        self.0
            .hooks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dub_gpu = f;
    }

    /// Matchs dont un doublage demandé tient ou attend la carte graphique
    /// (lu AVANT de prendre le verrou de la file : le doublage a le sien).
    pub(crate) fn dub_gpu_reservations(&self) -> Vec<i64> {
        let f = self
            .0
            .hooks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dub_gpu
            .clone();
        f.map(|f| f()).unwrap_or_default()
    }

    /// Travail de fond (pré-traduction) d'un autre match qu'un doublage demandé :
    /// il attend que le doublage rende la carte graphique.
    fn waits_for_dub(job: &Job, reserved: &[i64]) -> bool {
        !job.viewer && !job.explicit() && reserved.iter().any(|m| *m != job.match_id)
    }

    /// Un doublage vient d'être demandé pour `dub_match` : une pré-traduction
    /// de fond d'un autre match qui tourne est interrompue et remise en file
    /// (sans compter d'échec) ; elle reprendra après le doublage.
    pub fn yield_to_dub(&self, dub_match: i64) {
        let mut st = self.st();
        let Some(r) = st.running.as_mut() else { return };
        if r.preempted || r.job.viewer || r.job.explicit() || r.job.match_id == dub_match {
            return;
        }
        r.preempted = true;
        println!(
            "[commentaires] match {} mis en pause : le doublage demandé du match {dub_match} passe en premier",
            r.job.match_id
        );
        r.signal.abort();
    }

    /// Pose le crochet `__commentaryGpuGate` ; `None` le retire.
    pub fn set_gpu_gate(&self, gate: Option<GpuGate>) {
        self.0
            .hooks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .gpu_gate = gate;
    }

    /// Remplace l'exécuteur des travaux (`__setCommentaryRunnerForTests`) ;
    /// `None` : [`Commentary::run_commentary`] avec les dépendances du service.
    /// Vide la file et oublie les spectateurs, comme Node.
    pub fn set_runner(&self, runner: Option<Runner>) {
        *self.0.runner.lock().unwrap_or_else(|e| e.into_inner()) = runner;
        self.viewers().clear();
        {
            let mut st = self.st();
            st.queue.clear();
            st.running = None;
        }
        self.0.idle.notify_waiters();
    }

    /// `__commentaryIdle` : attend que la file soit vide (rien en cours, rien en attente).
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

    // ------------------------------------------------------------ lectures

    pub(crate) fn settings(&self) -> Settings {
        self.0
            .db
            .with(Settings::load)
            .unwrap_or_else(|_| Settings::unreadable())
    }

    pub(crate) fn config(&self) -> CommentaryConfig {
        commentary_config(&self.settings())
    }

    pub(crate) fn get_match(&self, id: i64) -> Option<MatchRow> {
        self.0.db.with(|c| db::get_match(c, id)).ok().flatten()
    }

    pub(crate) fn track(&self, id: i64) -> Option<CommentaryTrackRow> {
        self.0
            .db
            .with(|c| cdb::get_commentary_track(c, id))
            .ok()
            .flatten()
    }

    /// `inNightWindow` (réglage « Traduction automatique » compris), à l'heure du service.
    pub fn in_night_window(&self) -> bool {
        let now = chrono::DateTime::from_timestamp_millis(self.now() as i64).unwrap_or_default();
        crate::media::night_window::in_night_window(&self.settings(), now)
    }

    /// `touchViewer` : signe de vie de la fiche (position en secondes si connue).
    pub fn touch_viewer(&self, match_id: i64, t: Option<f64>) {
        self.viewers().touch_at(match_id, t, self.now());
    }

    /// [`Self::touch_viewer`] ; `admin` : signe de vie d'un administrateur
    /// (sa lecture peut interrompre une demande explicite).
    pub fn touch_viewer_by(&self, match_id: i64, t: Option<f64>, admin: bool) {
        self.viewers().touch_by_at(match_id, t, self.now(), admin);
    }

    /// Un administrateur lit un AUTRE match que `except` : seule raison pour
    /// laquelle une demande explicite cède sa place (une fiche simplement
    /// ouverte, un replay trouvé ou la lecture d'un autre utilisateur, non).
    pub fn admin_playing_other(&self, except: i64) -> bool {
        let now = self.now();
        let v = self.viewers();
        v.active_ids_at(now)
            .into_iter()
            .any(|id| id != except && v.admin_playing_at(id, now))
    }

    /// `viewerActive`, à l'heure du service.
    pub fn viewer_active(&self, id: i64) -> bool {
        self.viewers().active_at(id, self.now())
    }

    /// `someoneWatching(except)`, à l'heure du service.
    pub fn someone_watching(&self, except: i64) -> bool {
        self.viewers().someone_watching_at(Some(except), self.now())
    }

    /// `viewerPosition`, à l'heure du service.
    pub fn viewer_position(&self, id: i64) -> Option<f64> {
        self.viewers().position_at(id, self.now())
    }

    /// `getCommentaryRecord`.
    pub fn record(&self, match_id: i64) -> Option<CommentaryRecord> {
        self.0
            .db
            .with(|c| db::kv_get(c, &format!("commentary:{match_id}"), None))
            .ok()
            .flatten()
            .and_then(|v| CommentaryRecord::from_json(&v))
    }

    /// `commentaryDisabledReason` : fonctionnalité inactive (configuration, ffmpeg) : la raison.
    pub fn disabled_reason(&self) -> Option<String> {
        let cfg = self.config();
        if let Some(r) = cfg.disabled_reason {
            return Some(r);
        }
        if !(self.0.opts.ffmpeg_available)() {
            return Some("ffmpeg absent du serveur".into());
        }
        None
    }

    /// `unavailableReason` : le match a-t-il un replay exploitable ?
    fn unavailable_reason(&self, id: i64) -> Option<&'static str> {
        let Some(m) = self.get_match(id) else {
            return Some("match introuvable");
        };
        if ok_id_of(&m).is_none() || !m.video_available {
            return Some("pas de replay disponible");
        }
        None
    }

    /// `currentTrack` : piste (complète ou partielle) du replay ACTUEL.
    fn current_track(&self, id: i64) -> Option<CommentaryTrackRow> {
        let m = self.get_match(id)?;
        let ok = ok_id_of(&m)?.to_string();
        self.track(id).filter(|t| t.ok_id == ok && t.cues > 0)
    }

    /// `commentaryReady` : piste du replay actuel complète.
    pub fn ready(&self, match_id: i64) -> bool {
        self.current_track(match_id)
            .is_some_and(|t| t.complete == 1)
    }

    /// `commentaryLeftoversPending` : piste complète avec des lignes restées
    /// en anglais, pas encore rattrapée (un seul essai par piste et modèle).
    pub fn leftovers_pending(&self, match_id: i64) -> bool {
        let Some(t) = self.current_track(match_id) else {
            return false;
        };
        if t.complete != 1 || t.untranslated == 0 {
            return false;
        }
        let rec = self
            .0
            .db
            .with(|c| db::kv_get(c, &format!("commentary-leftovers:{match_id}"), None))
            .ok()
            .flatten();
        !rec.is_some_and(|r| {
            r.get("okId").and_then(Value::as_str) == Some(t.ok_id.as_str())
                && r.get("model").and_then(Value::as_str) == Some(t.translate_model.as_str())
        })
    }

    /// `commentaryDone` : piste complète, sans rattrapage en attente.
    fn done(&self, id: i64) -> bool {
        self.ready(id) && !self.leftovers_pending(id)
    }

    /// `leftoversOnly` : travail de simple rattrapage.
    fn leftovers_only(&self, job: &Job) -> bool {
        !job.force && self.ready(job.match_id)
    }

    /// `servedCommentaryCues` : sous-titres publiés pour le replay actuel, sans
    /// les lignes restées en anglais.
    pub fn served_cues(&self, match_id: i64) -> Vec<CommentaryCueRow> {
        if self.current_track(match_id).is_none() {
            return Vec::new();
        }
        self.0
            .db
            .with(|c| cdb::get_commentary_cues(c, match_id))
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.untranslated == 0)
            .collect()
    }

    /// `availableUntil`.
    fn available_until(&self, id: i64, progress: Option<&CommentaryProgress>) -> Option<f64> {
        if let Some(u) = progress
            .and_then(|p| p.available_until)
            .filter(|u| *u != 0.0 && !u.is_nan())
        {
            return Some(u);
        }
        let t = self.current_track(id)?;
        if t.complete != 0 {
            return None;
        }
        let pos = self.viewer_position(id).unwrap_or(0.0);
        let ranges = self
            .0
            .db
            .with(|c| cdb::commentary_coverage(c, id))
            .unwrap_or_default();
        if ranges.is_empty() {
            let u = self
                .0
                .db
                .with(|c| cdb::commentary_published_until(c, id))
                .unwrap_or(0.0);
            return (u != 0.0 && !u.is_nan()).then_some(u);
        }
        ranges
            .iter()
            .find(|[a, b]| pos >= a - 0.5 && pos < *b)
            .map(|r| r[1])
            .filter(|u| *u != 0.0)
    }

    /// `coveredRanges` : plages traduites d'une piste partielle.
    fn covered_ranges(&self, id: i64) -> Option<Vec<[f64; 2]>> {
        let t = self.current_track(id)?;
        if t.complete != 0 {
            return None;
        }
        let r = self
            .0
            .db
            .with(|c| cdb::commentary_coverage(c, id))
            .unwrap_or_default();
        (!r.is_empty()).then_some(r)
    }

    /// `commentaryActivity` (panneau « En cours de traitement »).
    pub fn activity(&self) -> CommentaryActivity {
        let st = self.st();
        CommentaryActivity {
            running: st.running.as_ref().map(|r| RunningActivity {
                match_id: r.job.match_id,
                phase: r.progress.map(|p| p.phase),
                done: r.progress.map_or(0.0, |p| p.done),
                total: r.progress.map_or(0.0, |p| p.total),
                watched: self.viewer_active(r.job.match_id),
            }),
            queued: st.queue.iter().map(|j| j.match_id).collect(),
            waiting_for_viewer: st.queue.iter().any(|j| self.must_wait(j)),
        }
    }

    /// `commentaryRunningMatchId` : match en cours de traduction.
    pub fn running_match_id(&self) -> Option<i64> {
        self.st().running.as_ref().map(|r| r.job.match_id)
    }

    /// Le doublage ne peut rejoindre que le travail qui a vérifié la mémoire
    /// de la carte après sa première publication. Toute relance repart à zéro.
    pub(crate) fn translation_blocking_dub(&self, match_id: i64) -> Option<i64> {
        let st = self.st();
        let r = st.running.as_ref()?;
        if r.dub_parallel && r.job.match_id == match_id && !r.signal.is_aborted() {
            return None;
        }
        Some(r.job.match_id)
    }

    fn running_ok_id(&self) -> Option<String> {
        self.st().running.as_ref().and_then(|r| r.ok_id.clone())
    }

    /// `commentaryQueuePosition` : rang dans la file (1 = prochain travail).
    pub fn queue_position(&self, match_id: i64) -> Option<usize> {
        position_in(&self.st().queue, match_id)
    }

    // ------------------------------------------------------------ file

    /// `enqueueCommentary` : met un match en file.
    pub fn enqueue(&self, match_id: i64, opts: EnqueueOptions) -> EnqueueResult {
        // Demande explicite (« Reprendre la traduction », « Sous-titrer ce
        // match », « Doubler ce match »…) : la traduction n'est plus arrêtée.
        if opts.explicit {
            let _ = self
                .0
                .db
                .with(|c| db::kv_delete(c, &Self::stopped_key(match_id)));
        }
        if let Some(d) = self.disabled_reason() {
            return EnqueueResult {
                queued: false,
                started: false,
                position: None,
                message: format!("Traduction des commentaires inactive : {d}"),
            };
        }
        if let Some(u) = self.unavailable_reason(match_id) {
            return EnqueueResult {
                queued: false,
                started: false,
                position: None,
                message: format!("Traduction impossible : {u}"),
            };
        }
        {
            let st = self.st();
            if let Some(r) = st.running.as_ref().filter(|r| r.job.match_id == match_id) {
                // Demande explicite pendant un travail déjà lancé : il ira jusqu'au bout.
                if opts.explicit {
                    r.job.explicit.store(true, Ordering::SeqCst);
                }
                return EnqueueResult {
                    queued: false,
                    started: true,
                    position: None,
                    message: "Traduction déjà en cours".into(),
                };
            }
        }
        if !opts.force && self.done(match_id) {
            return EnqueueResult {
                queued: false,
                started: false,
                position: None,
                message: "Traduction des commentaires déjà prête".into(),
            };
        }
        let existed = {
            let mut st = self.st();
            // Revérifié sous le verrou de la file : un appel concurrent a pu
            // démarrer ce match depuis le premier contrôle (Node n'a qu'un fil :
            // le contrôle et l'insertion y sont d'un seul tenant).
            if let Some(r) = st.running.as_ref().filter(|r| r.job.match_id == match_id) {
                if opts.explicit {
                    r.job.explicit.store(true, Ordering::SeqCst);
                }
                return EnqueueResult {
                    queued: false,
                    started: true,
                    position: None,
                    message: "Traduction déjà en cours".into(),
                };
            }
            let existing = st.queue.iter().position(|j| j.match_id == match_id);
            let prev = existing.map(|i| st.queue[i].clone());
            let job = Job::with(
                match_id,
                opts.force || prev.as_ref().is_some_and(|p| p.force),
                opts.priority || prev.as_ref().is_some_and(|p| p.viewer),
                opts.explicit || prev.as_ref().is_some_and(|p| p.explicit()),
            );
            match existing {
                Some(i) if opts.priority => {
                    st.queue.remove(i);
                    st.queue.insert(0, job);
                }
                Some(i) => st.queue[i] = job,
                None if opts.priority => st.queue.insert(0, job),
                None => st.queue.push(job),
            }
            existing.is_some()
        };
        if opts.priority {
            self.preempt_background();
        }
        self.pump();
        if self.running_match_id() == Some(match_id) {
            return EnqueueResult {
                queued: true,
                started: true,
                position: None,
                message: "Traduction des commentaires lancée".into(),
            };
        }
        let position = self.queue_position(match_id);
        let pos_text = position.map_or("undefined".to_string(), |p| p.to_string());
        EnqueueResult {
            queued: true,
            started: false,
            position,
            message: if existed && !opts.priority {
                format!("Traduction déjà en file (position {pos_text})")
            } else {
                format!("Traduction en file (position {pos_text})")
            },
        }
    }

    /// `preemptBackground` : un match demandé depuis sa fiche (ou dont le
    /// replay vient d'être trouvé) passe devant un travail de FOND, ou d'une
    /// fiche quittée (`viewerGone`) : celui-ci est interrompu puis remis en
    /// file juste derrière, sans compter comme un échec. Un travail EXPLICITE
    /// ne cède qu'à un match en file qu'un administrateur est en train de lire.
    fn preempt_background(&self) {
        let now = self.now();
        let mut st = self.st();
        let explicit = st.running.as_ref().is_some_and(|r| r.job.explicit());
        let watched = st
            .queue
            .iter()
            .find(|j| j.viewer && (!explicit || self.viewers().admin_playing_at(j.match_id, now)))
            .map(|j| j.match_id);
        let Some(watched) = watched else { return };
        let Some(r) = st.running.as_mut() else { return };
        if r.preempted {
            return;
        }
        let id = r.job.match_id;
        let yields = explicit || !r.job.viewer || self.viewers().gone_at(id, now);
        if !yields {
            return;
        }
        r.preempted = true;
        let why = if explicit {
            "un administrateur le lit"
        } else {
            "demandé depuis sa fiche ou replay trouvé"
        };
        println!(
            "[commentaires] match {id} mis en pause : le match {watched} passe en premier ({why})"
        );
        r.signal.abort();
    }

    /// `nudgeCommentaryQueue` : signe de vie de la fiche d'un match EN FILE :
    /// le travail en cours est réexaminé (il cède la place dès que sa propre
    /// fiche est quittée).
    pub fn nudge(&self, match_id: i64) {
        {
            let st = self.st();
            if st
                .running
                .as_ref()
                .is_some_and(|r| r.job.match_id == match_id)
            {
                return;
            }
            if !st.queue.iter().any(|j| j.match_id == match_id && j.viewer) {
                return;
            }
        }
        self.preempt_background();
    }

    /// `outsideWindow` : travail de fond hors de la fenêtre (et personne ne regarde ce match).
    fn outside_window(&self, job: &Job, night: bool) -> bool {
        !job.viewer && !job.explicit() && !self.viewer_active(job.match_id) && !night
    }

    /// `mustWait` : travail de fond (ou explicite, fiche fermée) qui attend :
    /// quelqu'un regarde un autre match.
    /// Un travail explicite n'attend que si un administrateur lit un autre match.
    fn must_wait(&self, job: &Job) -> bool {
        if job.explicit() {
            return !self.viewer_active(job.match_id) && self.admin_playing_other(job.match_id);
        }
        !job.viewer && !self.viewer_active(job.match_id) && self.someone_watching(job.match_id)
    }

    fn schedule_repump(&self) {
        let ms = env_num_or("COMMENTARY_REPUMP_MS", 20_000.0);
        let weak = self.weak();
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let h = rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(crate::js::max(0.0, ms) as u64)).await;
            if let Some(inner) = weak.upgrade() {
                Commentary(inner).pump();
            }
        });
        if let Some(old) = self
            .0
            .repump
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(h)
        {
            old.abort();
        }
    }

    /// Service de traduction en ligne (fournisseur, modèle, clé) : la pause
    /// pour quota ne vaut que pour lui.
    fn quota_config(&self) -> String {
        let c = self.config();
        format!(
            "{}|{}|{}",
            c.translate_provider.as_str(),
            c.translate_model,
            c.translate_api_key
        )
    }

    /// File en pause pour quota : jusqu'à quand (ms), sinon `None`.
    pub fn quota_paused_until(&self) -> Option<f64> {
        let q = self.st().quota.clone()?;
        (self.now() < q.until && q.config == self.quota_config()).then_some(q.until)
    }

    /// Arrêt du serveur (SIGTERM) : plus de démarrage, le travail en cours est
    /// interrompu comme une mise en pause (ni échec ni arrêt demandé : il
    /// reprendra au prochain démarrage) et on attend sa fin, `grace` au plus.
    /// Ses processus (ffmpeg, Whisper) s'arrêtent avec le signal. Rend `true`
    /// si plus rien ne tourne.
    pub async fn shutdown(&self, grace: Duration) -> bool {
        {
            let mut st = self.st();
            st.shutdown = true;
            if let Some(r) = st.running.as_mut() {
                r.preempted = true;
                r.signal.abort();
                println!(
                    "[commentaires] arrêt du serveur : match {} interrompu",
                    r.job.match_id
                );
            }
        }
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            if self.st().running.is_none() {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// `pump` : lance le premier travail qui peut partir.
    fn pump(&self) {
        if let Some(t) = self
            .0
            .repump
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            t.abort();
        }
        // Tout ce qui vient de la base (ou de ffmpeg) est lu AVANT le verrou de
        // la file : un fil lent ne la bloque pas. Si la file a reçu entre-temps
        // un match qu'on n'a pas lu, on recommence.
        let reserved = self.dub_gpu_reservations();
        let start = loop {
            struct Probe {
                unavailable: bool,
                done: bool,
                ok_id: Option<String>,
            }
            let ids: Vec<i64> = self.st().queue.iter().map(|j| j.match_id).collect();
            let quota_config = self.quota_config();
            let night = self.in_night_window();
            let disabled = self.disabled_reason().is_some();
            let probes: HashMap<i64, Probe> = ids
                .iter()
                .map(|id| {
                    (
                        *id,
                        Probe {
                            unavailable: self.unavailable_reason(*id).is_some(),
                            done: self.done(*id),
                            ok_id: self.get_match(*id).and_then(|m| m.video_ok_id),
                        },
                    )
                })
                .collect();
            let mut st = self.st();
            if st.queue.iter().any(|j| !probes.contains_key(&j.match_id)) {
                continue;
            }
            let mut start = None;
            if let Some(q) = st.quota.clone() {
                if self.now() < q.until && q.config == quota_config {
                    if !st.queue.is_empty() {
                        self.schedule_repump();
                    }
                    return;
                }
                st.quota = None;
                println!("[commentaires] fin de la pause pour quota : la file reprend");
            }
            while !st.shutdown && st.running.is_none() && !st.queue.is_empty() {
                let queue = std::mem::take(&mut st.queue);
                st.queue = queue
                    .into_iter()
                    .filter(|j| !self.outside_window(j, night))
                    .collect();
                // Ceux des spectateurs partent toujours ; ceux de fond quand personne ne regarde.
                // Pendant un doublage demandé, la pré-traduction des autres matchs attend.
                let Some(i) = st
                    .queue
                    .iter()
                    .position(|j| !self.must_wait(j) && !Self::waits_for_dub(j, &reserved))
                else {
                    if !st.queue.is_empty() {
                        self.schedule_repump();
                    }
                    break;
                };
                let job = st.queue.remove(i);
                let probe = &probes[&job.match_id];
                if disabled || probe.unavailable {
                    continue;
                }
                if !job.force && probe.done {
                    continue;
                }
                st.next_id += 1;
                let id = st.next_id;
                let signal = AbortSignal::new();
                st.running = Some(Running {
                    id,
                    ok_id: probe.ok_id.clone(),
                    job: job.clone(),
                    progress: None,
                    pace: None,
                    dub_parallel: false,
                    signal: signal.clone(),
                    preempted: false,
                    stopped: false,
                });
                start = Some((id, job, signal, st.queue.len()));
            }
            break start;
        };
        if let Some((id, job, signal, waiting)) = start {
            self.start(id, job, signal, waiting);
        }
        let idle = {
            let st = self.st();
            st.running.is_none() && st.queue.is_empty()
        };
        if idle {
            self.0.idle.notify_waiters();
        }
    }

    /// `controlFor` : continuer tant qu'on regarde le match (ou, pour un travail de fond, la nuit).
    fn control_for(&self, job: &Job) -> CommentaryControl {
        let id = job.match_id;
        let viewer = job.viewer;
        let explicit = job.explicit.clone();
        let w = self.weak();
        let up = move || w.upgrade().map(Commentary);
        let (u1, u2, u3, u4) = (up.clone(), up.clone(), up.clone(), up);
        CommentaryControl {
            // Un travail de fond cède la place dès que quelqu'un regarde un
            // AUTRE match ; un travail explicite, seulement quand un
            // administrateur lit un autre match.
            keep_going: Arc::new(move || {
                u1().is_some_and(|c| {
                    c.viewer_active(id)
                        || if explicit.load(Ordering::SeqCst) {
                            !c.admin_playing_other(id)
                        } else {
                            !viewer && c.in_night_window() && !c.someone_watching(id)
                        }
                })
            }),
            target: Arc::new(move || u2().and_then(|c| c.viewer_position(id)).unwrap_or(0.0)),
            watching: Some(Arc::new(move || u3().is_some_and(|c| c.viewer_active(id)))),
            playing: Some(Arc::new(move || {
                u4().is_some_and(|c| c.viewers().playing_at(id, c.now()))
            })),
        }
    }

    fn runner(&self) -> Runner {
        if let Some(r) = self
            .0
            .runner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return r;
        }
        self.runner_with(self.0.deps.clone())
    }

    /// Exécuteur [`Commentary::run_commentary`] avec d'autres dépendances
    /// (`(job, p, sig, c) => runCommentary(job, p, sig, deps, c)` des tests de
    /// Node), à passer à [`Commentary::set_runner`]. Le service est tenu par
    /// référence faible : pas de cycle.
    pub fn runner_with(&self, deps: CommentaryDeps) -> Runner {
        let w = self.weak();
        Arc::new(move |job, progress, signal, ctl| {
            let (w, deps) = (w.clone(), deps.clone());
            Box::pin(async move {
                let Some(inner) = w.upgrade() else {
                    return Err(CommentaryError::Other("service arrêté".into()));
                };
                Commentary(inner)
                    .run_commentary(&job, progress, signal, &deps, &ctl)
                    .await
            })
        })
    }

    /// `start` : lance un travail (déjà inscrit comme en cours).
    fn start(&self, id: u64, job: Job, signal: AbortSignal, waiting: usize) {
        let match_id = job.match_id;
        let log_id = self
            .0
            .db
            .with(|c| crate::ingest_db::log_ingest_start(c, &format!("commentaires-{match_id}")))
            .ok();
        let ok_id = self.get_match(match_id).and_then(|m| m.video_ok_id);
        let t0 = std::time::Instant::now();
        println!(
            "[commentaires] match {match_id} : traduction démarrée{} — {}",
            if waiting > 0 {
                format!(" ({waiting} en attente)")
            } else {
                String::new()
            },
            self.config().engines_label()
        );
        let w = self.weak();
        let progress: ProgressFn = Arc::new(move |p: CommentaryProgress| {
            if let Some(inner) = w.upgrade() {
                let c = Commentary(inner);
                let now = c.now();
                let mut st = c.st();
                if let Some(r) = st.running.as_mut().filter(|r| r.id == id) {
                    r.progress = Some(p);
                    if r.pace.is_none() && p.phase != CommentaryPhase::Preparation && p.total > 0.0
                    {
                        r.pace = Some((now, p.done));
                    }
                }
            }
        });
        let runner = self.runner();
        let ctl = self.control_for(&job);
        // La carte graphique d'abord libérée si un crochet le demande ; sinon
        // le travail démarre aussitôt.
        let gate = self
            .0
            .hooks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .gpu_gate
            .clone();
        let gpu_wait = gate.and_then(|g| g());
        // Avant de travailler : assez de mémoire libre sur le NAS pour Whisper
        // et Ollama (le travail est créé tout de suite, il attend pour tourner).
        let room = {
            let signal = signal.clone();
            async move { crate::media::mem_guard::wait_for_room("traduction", &signal).await }
        };
        // Disque presque plein : pas de travail (panne de service : reprise
        // espacée, sans compter dans l'abandon du match).
        let disk_full = crate::media::disk_guard::check(&crate::media::local_ai::data_dir()).err();
        let work: BoxFut<Result<CommentaryOutcome, CommentaryError>> = match gpu_wait {
            _ if disk_full.is_some() => {
                let why = disk_full.unwrap_or_default();
                Box::pin(async move {
                    Ok(CommentaryOutcome::failed(
                        FailureKind::Service,
                        format!("Traduction suspendue : {why}"),
                    ))
                })
            }
            None => {
                let run = runner(job.clone(), progress, signal.clone(), ctl);
                Box::pin(async move {
                    room.await;
                    run.await
                })
            }
            Some(wait) => {
                let (job, signal) = (job.clone(), signal.clone());
                Box::pin(async move {
                    wait.await;
                    room.await;
                    runner(job, progress, signal, ctl).await
                })
            }
        };
        let this = self.clone();
        tokio::spawn(async move {
            let timeout = job_timeout_ms();
            // Le travail tourne à part : interrompu par le garde-fou, il finit
            // quand même proprement (sessions fermées).
            let mut handle = tokio::spawn(work);
            let res = tokio::select! {
                r = &mut handle => r.unwrap_or_else(|e| Err(CommentaryError::Other(e.to_string()))),
                // RAM du NAS presque pleine : arrêt (processus fermés), reprise
                // automatique rapide comme après une panne de service.
                why = crate::media::mem_guard::watch() => {
                    signal.abort();
                    println!("[mémoire] match {match_id} : {why}");
                    Ok(CommentaryOutcome::failed(FailureKind::Service, format!("Traduction suspendue : {why}")))
                }
                _ = tokio::time::sleep(Duration::from_millis(timeout as u64)) => {
                    signal.abort();
                    Err(CommentaryError::Other(format!(
                        "délai dépassé ({} min)",
                        crate::js::max(1.0, crate::js::round(timeout / 60_000.0))
                    )))
                }
            };
            // Garde-fou (mémoire, délai) : le travail interrompu ferme encore
            // Whisper et Ollama. Le suivant attend cette fin (15 s au plus),
            // sinon il se branchait sur un Ollama en train de s'arrêter et
            // tombait sur « serveur injoignable ».
            if !handle.is_finished()
                && tokio::time::timeout(Duration::from_secs(15), &mut handle)
                    .await
                    .is_err()
            {
                handle.abort();
                eprintln!(
                    "[commentaires] match {match_id} : le travail interrompu ne s'est pas arrêté en 15 s"
                );
            }
            // Disque plein en cours de travail (ENOSPC) : même classement que
            // le contrôle avant démarrage, pas une erreur du match.
            let res = match res {
                Err(CommentaryError::Other(m)) if crate::media::disk_guard::is_disk_full(&m) => {
                    Ok(CommentaryOutcome::failed(
                        FailureKind::Service,
                        format!("Traduction suspendue : disque plein ({m})"),
                    ))
                }
                other => other,
            };
            let res = res.unwrap_or_else(|e| match e {
                CommentaryError::Service(s) => CommentaryOutcome::failed(
                    FailureKind::Service,
                    format!(
                        "{} impossible : {}",
                        if s.service == Service::Transcription {
                            "Transcription"
                        } else {
                            "Traduction"
                        },
                        s.message
                    ),
                ),
                CommentaryError::Other(m) => CommentaryOutcome::failed(
                    FailureKind::Erreur,
                    format!("Traduction des commentaires impossible : {m}"),
                ),
            });
            let quota = !res.ok && is_quota_error(&res.reason);
            this.finish(id, &job, ok_id, log_id, res, t0);
            if quota {
                let until = this.now() + quota_pause_ms();
                this.st().quota = Some(QuotaPause {
                    until,
                    config: this.quota_config(),
                });
                println!(
                    "[commentaires] quota du service de traduction épuisé : file en pause jusqu'à {} (les matchs en attente partiront ensuite)",
                    iso_ms(until)
                );
            }
            {
                let mut st = this.st();
                if st.running.as_ref().is_some_and(|r| r.id == id) {
                    st.running = None;
                }
            }
            this.pump();
        });
    }

    fn log_end(&self, log_id: Option<i64>, ok: bool, detail: &str) -> Result<(), String> {
        match log_id {
            Some(l) => self
                .0
                .db
                .with(|c| crate::ingest_db::log_ingest_end(c, l, ok, detail)),
            None => Ok(()),
        }
    }

    /// Suite d'un travail terminé : remise en file, enregistrement, journaux.
    fn finish(
        &self,
        id: u64,
        job: &Job,
        ok_id: Option<String>,
        log_id: Option<i64>,
        res: CommentaryOutcome,
        t0: std::time::Instant,
    ) {
        let match_id = job.match_id;
        let stopped = self
            .st()
            .running
            .as_ref()
            .is_some_and(|r| r.id == id && r.stopped);
        if stopped {
            // Ni succès ni échec : ce qui est traduit reste publié.
            let _ = self.log_end(log_id, true, "arrêtée à la demande");
            println!("[commentaires] match {match_id} : traduction arrêtée à la demande");
            return;
        }
        let preempted = self
            .st()
            .running
            .as_ref()
            .is_some_and(|r| r.id == id && r.preempted);
        if preempted {
            // Pas un échec : reprise derrière le match regardé.
            let _ = self.log_end(
                log_id,
                false,
                "interrompu : un match regardé est passé devant",
            );
            let mut st = self.st();
            if !st.queue.iter().any(|j| j.match_id == match_id) {
                let at = st.queue.len().min(1);
                st.queue.insert(at, job.copy(false));
            }
            return;
        }
        if res.paused {
            // Ni succès ni échec : un travail de fond qui a cédé la place à une
            // lecture retourne en file ; sinon reprise à la prochaine ouverture.
            let _ = self.log_end(log_id, true, &res.reason);
            if (job.explicit() || (!job.viewer && self.in_night_window()))
                && self.someone_watching(match_id)
            {
                let mut st = self.st();
                if !st.queue.iter().any(|j| j.match_id == match_id) {
                    st.queue.push(job.copy(job.viewer));
                }
                drop(st);
                println!(
                    "[commentaires] match {match_id} en pause : une vidéo est regardée, la traduction reprendra après"
                );
            } else {
                println!("[commentaires] match {match_id} {}", res.reason);
            }
            return;
        }
        let prev = self.record(match_id);
        let same_video = prev
            .as_ref()
            .and_then(|p| p.ok_id.as_deref().filter(|s| !s.is_empty()))
            .is_none_or(|p| Some(p) == ok_id.as_deref());
        let kind = if res.ok {
            None
        } else {
            Some(res.kind.unwrap_or(FailureKind::Erreur))
        };
        let failures = if res.ok {
            0.0
        } else {
            (if same_video {
                prev.as_ref().and_then(|p| p.failures).unwrap_or(0.0)
            } else {
                0.0
            }) + if quick_retry(kind) { 0.0 } else { 1.0 }
        };
        let net_failures = if quick_retry(kind) {
            (if same_video && quick_retry(prev.as_ref().and_then(|p| p.kind)) {
                prev.as_ref().and_then(|p| p.net_failures).unwrap_or(0.0)
            } else {
                0.0
            }) + 1.0
        } else {
            0.0
        };
        let rec = CommentaryRecord {
            at: iso_ms(self.now()),
            ok: res.ok,
            failures: Some(failures),
            net_failures: Some(net_failures),
            kind,
            reason: res.reason.clone(),
            ok_id,
        };
        let saved = self
            .0
            .db
            .with(|c| db::kv_set(c, &format!("commentary:{match_id}"), &rec.to_json()))
            .and_then(|_| self.log_end(log_id, res.ok, &res.reason));
        if let Err(e) = saved {
            eprintln!("[commentaires] journalisation impossible : {e}");
        }
        if !res.ok {
            eprintln!("[commentaires] match {match_id} : {}", res.reason);
        } else {
            // L'analyse vidéo n'est PAS lancée ici : elle tourne la nuit.
            println!(
                "[commentaires] match {match_id} traduit en {} min : {}",
                crate::js::max(
                    1.0,
                    crate::js::round(t0.elapsed().as_millis() as f64 / 60_000.0)
                ),
                res.reason
            );
        }
    }

    fn current_models(&self) -> (String, String) {
        let cfg = self.config();
        // Parakeet indisponible au dernier chargement : Whisper turbo transcrit.
        let asr = if crate::media::commentary_ai::is_parakeet_model(&cfg.transcribe_model)
            && crate::media::local_ai::asr_fallback().is_some()
        {
            crate::media::commentary_ai::DEFAULT_TRANSCRIBE_MODEL.to_string()
        } else {
            cfg.transcribe_model
        };
        (asr, cfg.translate_model)
    }

    fn ready_status(&self, id: i64) -> CommentaryStatus {
        let mut s = CommentaryStatus::new("ready");
        if let Some(t) = self.track(id) {
            s.models = Some((t.transcribe_model.clone(), t.translate_model.clone()));
            if t.untranslated != 0 {
                s.reason = Some(format!(
                    "{} ligne(s) sans traduction (non affichées)",
                    t.untranslated
                ));
            }
        }
        s
    }

    /// `commentaryStatus` : statut de la traduction d'un match (contrat de l'API).
    pub fn status(&self, match_id: i64) -> CommentaryStatus {
        let (job, running_progress, pace) = {
            let st = self.st();
            match st.running.as_ref().filter(|r| r.job.match_id == match_id) {
                Some(r) => (Some(r.job.clone()), Some(r.progress), r.pace),
                None => (
                    st.queue.iter().find(|j| j.match_id == match_id).cloned(),
                    None,
                    None,
                ),
            }
        };
        // Rattrapage des lignes restées en anglais : la piste reste « prête » à l'écran.
        if job.as_ref().is_some_and(|j| self.leftovers_only(j)) {
            return self.ready_status(match_id);
        }
        if let Some(p) = running_progress {
            let mut s = CommentaryStatus::new("running");
            if let Some(p) = p {
                s.phase = Some(p.phase);
                s.progress = Some((p.done, p.total));
                if p.phase != CommentaryPhase::Preparation {
                    s.eta_sec = eta_sec(pace, self.now(), p.done, p.total);
                }
            }
            s.available_until = self.available_until(match_id, p.as_ref());
            s.covered = self.covered_ranges(match_id);
            s.models = Some(self.current_models());
            return s;
        }
        if let Some(position) = self.queue_position(match_id) {
            let mut s = CommentaryStatus::new("queued");
            s.position = Some(position);
            if let Some(until) = self.quota_paused_until() {
                s.reason = Some(format!(
                    "Quota du service de traduction épuisé : la traduction reprend automatiquement vers {}.",
                    chrono::DateTime::from_timestamp_millis(until as i64)
                        .map(crate::time::paris_time)
                        .unwrap_or_default()
                ));
            }
            s.available_until = self.available_until(match_id, None);
            s.covered = self.covered_ranges(match_id);
            s.models = Some(self.current_models());
            return s;
        }
        if self.ready(match_id) {
            return self.ready_status(match_id);
        }
        if let Some(d) = self.disabled_reason() {
            let mut s = CommentaryStatus::new("disabled");
            s.reason = Some(d);
            return s;
        }
        if let Some(u) = self.unavailable_reason(match_id) {
            let mut s = CommentaryStatus::new("none");
            s.reason = Some(u.into());
            return s;
        }
        let rec = self.record(match_id);
        let ok_id = self.get_match(match_id).and_then(|m| m.video_ok_id);
        let until = self.available_until(match_id, None);
        let covered = self.covered_ranges(match_id);
        if let Some(rec) = rec.filter(|r| {
            !r.ok
                && r.ok_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .is_none_or(|o| Some(o) == ok_id.as_deref())
        }) {
            let mut s = CommentaryStatus::new("failed");
            s.reason = Some(rec.reason);
            s.available_until = until;
            s.covered = covered;
            return s;
        }
        let mut s = CommentaryStatus::new("none");
        s.available_until = until;
        s.covered = covered;
        s.stopped = self.stopped(match_id);
        s
    }

    /// « Retraduire ce passage » (administrateurs) : les sous-titres autour de
    /// `t` (30 s avant, 5 s après : on clique après avoir lu) repassent un par
    /// un par le traducteur, avec leur traduction actuelle comme contre-exemple.
    /// Ils sont masqués le temps de la reprise, puis reviennent, retraduits ou
    /// à défaut tels qu'ils étaient. Piste complète seulement : pendant la
    /// traduction du match, la file est déjà occupée par lui.
    pub fn redo_passage(&self, match_id: i64, t: f64) -> (bool, String) {
        if !t.is_finite() || t < 0.0 {
            return (false, "Position de lecture invalide.".into());
        }
        if !self.ready(match_id) {
            return (
                false,
                "Possible une fois la traduction de ce match terminée.".into(),
            );
        }
        let (from, to) = (t - 30.0, t + 5.0);
        let seqs = match self
            .0
            .db
            .with(|c| cdb::flag_commentary_cues(c, match_id, from, to))
        {
            Ok(s) => s,
            Err(e) => return (false, format!("Retraduction impossible : {e}")),
        };
        if seqs.is_empty() {
            return (false, "Aucun sous-titre à retraduire à cet endroit.".into());
        }
        let _ = self
            .0
            .db
            .with(|c| db::kv_delete(c, &format!("commentary-leftovers:{match_id}")));
        let r = self.enqueue(
            match_id,
            EnqueueOptions {
                priority: true,
                force: false,
                explicit: true,
            },
        );
        if !r.queued {
            // Rien n'est parti (traduction inactive, ou une reprise de ce
            // match tourne déjà et ne verrait pas ces lignes) : elles reviennent.
            let _ = self
                .0
                .db
                .with(|c| cdb::unflag_commentary_cues(c, match_id, &seqs));
            return (
                false,
                if r.started {
                    "Une retraduction de ce match est déjà en cours : réessayez dans un instant."
                        .into()
                } else {
                    r.message
                },
            );
        }
        println!(
            "[commentaires] match {match_id} : {} sous-titre(s) à retraduire autour de {} s",
            seqs.len(),
            t.round()
        );
        (
            true,
            format!(
                "{} sous-titre(s) en cours de retraduction : ils reviennent dans moins d'une minute.",
                seqs.len()
            ),
        )
    }

    fn stopped_key(match_id: i64) -> String {
        format!("commentary-stopped:{match_id}")
    }

    /// Traduction arrêtée à la demande (enregistré en base : survit au redémarrage).
    pub fn stopped(&self, match_id: i64) -> bool {
        self.0
            .db
            .with(|c| db::kv_get(c, &Self::stopped_key(match_id), None))
            .ok()
            .flatten()
            .is_some()
    }

    /// « Arrêter la traduction » : retirée de la file ou interrompue ; ce qui
    /// est traduit reste publié. Plus de lancement à la lecture ni de travail
    /// de fond pour ce match jusqu'à une demande explicite (« Reprendre la
    /// traduction », « Sous-titrer ce match », « Doubler ce match »).
    pub fn stop(&self, match_id: i64) -> (bool, String) {
        let saved = self.0.db.with(|c| {
            db::kv_set(
                c,
                &Self::stopped_key(match_id),
                &json!({ "at": iso_ms(self.now()) }),
            )
        });
        if let Err(e) = saved {
            eprintln!("[commentaires] journalisation impossible : {e}");
        }
        let (was_queued, was_running) = {
            let mut st = self.st();
            let before = st.queue.len();
            st.queue.retain(|j| j.match_id != match_id);
            let queued = st.queue.len() != before;
            let running = match st.running.as_mut().filter(|r| r.job.match_id == match_id) {
                Some(r) if !r.stopped => {
                    r.stopped = true;
                    r.signal.abort();
                    true
                }
                _ => false,
            };
            (queued, running)
        };
        if !was_queued && !was_running {
            return (
                false,
                "Traduction arrêtée : elle ne reprendra que sur « Reprendre la traduction »."
                    .into(),
            );
        }
        println!("[commentaires] match {match_id} : arrêt demandé");
        self.0.idle.notify_waiters();
        self.pump();
        (
            true,
            "Traduction arrêtée. Les sous-titres déjà traduits restent disponibles.".into(),
        )
    }

    /// `prioritizeOnView` : ouverture de la fiche : en tête de file si le
    /// match est terminé, a un replay, n'a pas de piste à jour, et que le
    /// backoff le permet.
    pub fn prioritize_on_view(&self, match_id: i64) {
        self.prioritize_on_view_with(match_id, false);
    }

    /// [`Self::prioritize_on_view`] ; `explicit` : lancé depuis la fiche, le
    /// travail va jusqu'au bout même si la lecture s'arrête ou que la fiche
    /// est quittée (il ne cède la place qu'à la lecture d'un autre match).
    pub fn prioritize_on_view_with(&self, match_id: i64, explicit: bool) {
        if self.stopped(match_id) {
            return;
        }
        let Some(m) = self.get_match(match_id) else {
            return;
        };
        let Some(ok) = ok_id_of(&m).map(String::from) else {
            return;
        };
        if m.status != "final" || !m.video_available {
            return;
        }
        if self.running_match_id() == Some(match_id) || self.queue_position(match_id) == Some(1) {
            return;
        }
        if self.disabled_reason().is_some() || self.done(match_id) {
            return;
        }
        if !commentary_retry_allowed(self.record(match_id).as_ref(), Some(&ok), self.now()) {
            return;
        }
        self.enqueue(
            match_id,
            EnqueueOptions {
                priority: true,
                explicit,
                ..Default::default()
            },
        );
    }

    /// `enqueueRecentCommentaries` : job périodique (10 jours, 30 matchs par
    /// défaut) — matchs terminés récents avec replay, sans piste à jour,
    /// backoff échu ; puis pistes complètes avec des lignes restées en anglais.
    pub fn enqueue_recent(&self, days: Option<f64>, limit: Option<i64>) -> usize {
        let days = days.unwrap_or(10.0);
        let limit = limit.unwrap_or(30);
        if self.disabled_reason().is_some() {
            return 0;
        }
        let mut keep: Vec<std::path::PathBuf> = self
            .running_ok_id()
            .map(|o| work_dir(&o))
            .into_iter()
            .collect();
        // Matchs doublés : leurs mots et voix servent encore aux extraits de référence.
        let dubbed: Vec<String> = self
            .db()
            .with(|c| {
                let mut st = c.prepare("SELECT ok_id FROM dub_tracks")?;
                let rows = st.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap_or_default();
        keep.extend(dubbed.iter().map(|o| work_dir(o)));
        prune_work_dirs(Some(10.0 * 24.0 * 3_600_000.0), &keep);
        let since = iso_ms(self.now() - days * 86_400_000.0);
        let model = self.config().translate_model;
        let mut n = 0;
        let list = self
            .0
            .db
            .with(|c| cdb::final_matches_needing_commentary(c, &since, limit, Some(&model)))
            .unwrap_or_default();
        for m in list {
            if self.running_match_id() == Some(m.id)
                || self.queue_position(m.id).is_some()
                || self.stopped(m.id)
            {
                continue;
            }
            if !commentary_retry_allowed(
                self.record(m.id).as_ref(),
                m.video_ok_id.as_deref(),
                self.now(),
            ) {
                continue;
            }
            // Piste complète d'un autre modèle de traduction : à refaire.
            let force = self.ready(m.id);
            if self
                .enqueue(
                    m.id,
                    EnqueueOptions {
                        force,
                        ..Default::default()
                    },
                )
                .queued
            {
                n += 1;
            }
        }
        // Pistes complètes avec des lignes restées en anglais : rattrapage seul.
        let list = self
            .0
            .db
            .with(|c| cdb::final_matches_with_untranslated_cues(c, &since, limit))
            .unwrap_or_default();
        for m in list {
            if self.running_match_id() == Some(m.id)
                || self.queue_position(m.id).is_some()
                || !self.leftovers_pending(m.id)
                || self.stopped(m.id)
            {
                continue;
            }
            if self.enqueue(m.id, EnqueueOptions::default()).queued {
                n += 1;
            }
        }
        n
    }
}

fn position_in(queue: &[Job], match_id: i64) -> Option<usize> {
    queue
        .iter()
        .position(|j| j.match_id == match_id)
        .map(|i| i + 1)
}

/// `new Date(ms).toISOString()`.
pub(crate) fn iso_ms(ms: f64) -> String {
    crate::time::iso_utc(chrono::DateTime::from_timestamp_millis(ms as i64).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::dub::Dub;

    #[tokio::test]
    async fn seule_la_vf_du_match_autorise_peut_rejoindre_la_traduction() {
        let c = Commentary::new(Db::new(":memory:".into()), crate::video::Video::new());
        let dub = Dub::detached(c.clone());
        let signal = AbortSignal::new();
        c.st().running = Some(Running {
            id: 1,
            job: Job::new(42, false),
            progress: None,
            dub_parallel: false,
            pace: None,
            ok_id: None,
            signal: signal.clone(),
            preempted: false,
            stopped: false,
        });
        assert_eq!(c.translation_blocking_dub(42), Some(42));
        c.st().running.as_mut().unwrap().dub_parallel = true;
        assert_eq!(c.translation_blocking_dub(42), None);
        assert_eq!(c.translation_blocking_dub(43), Some(42));
        assert!(dub.gpu_busy());
        signal.abort();
        assert_eq!(c.translation_blocking_dub(42), Some(42));
        c.st().running = None;
        assert!(!dub.gpu_busy());
    }
}
