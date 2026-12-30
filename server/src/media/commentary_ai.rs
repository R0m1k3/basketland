//! Clients de la transcription et de la traduction des commentaires
//! (équivalent de `commentaryAi.ts`).
//!
//! - Transcription : serveur compatible OpenAI (speaches) —
//!   `POST {TRANSCRIBE_URL}/audio/transcriptions` (multipart), réponse
//!   `verbose_json` ; ou Whisper embarqué ([`super::local_ai::WhisperSession`]).
//! - Traduction : Ollama (API native `/api/chat` ou `/api/generate` pour
//!   l'Ollama embarqué, `/chat/completions` pour un serveur externe) par défaut ;
//!   MiniMax (API compatible OpenAI) seulement si on le choisit.
//!
//! Deux natures d'échec : [`ServiceError`] (serveur injoignable, HTTP 5xx,
//! modèle absent… — le travail s'arrête et sera repris plus tard), et
//! réponse du LLM inexploitable (nouvel essai du lot, puis moitiés, puis la
//! ligne seule en texte brut, et enfin l'anglais, marqué `untranslated`).

use super::abort::{is_aborted, sleep, wait_aborted, AbortSignal};
use super::basket_jargon::{
    basketball_terms, english_commentary, french_commentary, jargon_in, shot_reaction, strip_jargon,
};
use super::commentary_cues::{parse_verbose_json, Transcript};
use super::commentary_facts;
use super::commentary_meaning;
use super::local_ai::{
    ai_client, embedded_ollama_available, embedded_ollama_url, embedded_whisper_available,
    ollama_num_ctx,
};
use super::roster_names::{name_rendered, roster_names_in, RosterIndex};
use crate::api::js_num_value;
use crate::js::{self, jsre};
use crate::jsval::{js_parse, js_string};
use crate::settings::{self, env, env_trim, Settings};
use futures_util::StreamExt;
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

// ---------------------------------------------------------------- configuration

/// Whisper large-v3-turbo (CTranslate2), ~1,6 Go en fp16.
pub const DEFAULT_TRANSCRIBE_MODEL: &str = "deepdml/faster-whisper-large-v3-turbo-ct2";
/// Whisper large-v3 complet (CTranslate2, 32 couches de décodeur contre 4
/// pour turbo) : plus précis sur l'audio bruité (public, musique) et les
/// noms, environ 2 à 3 fois plus lent ; ~1,6 Go de carte graphique en int8.
pub const WHISPER_LARGE_MODEL: &str = "Systran/faster-whisper-large-v3";
/// NVIDIA Parakeet TDT 0.6B v3, export ONNX `istupakov/parakeet-tdt-0.6b-v3-onnx`
/// (nom onnx-asr) : moteur de transcription embarqué par défaut (Paramètres).
pub const PARAKEET_MODEL: &str = "nemo-parakeet-tdt-0.6b-v3";
/// Modèle de transcription exécuté par Parakeet (onnx-asr) plutôt que par
/// faster-whisper.
pub fn is_parakeet_model(model: &str) -> bool {
    model.to_lowercase().contains("parakeet")
}
/// Hy-MT3 7B (Tencent, novembre 2026), GGUF officiel en Q8_0 (≈ 8,7 Go) :
/// avec le contexte (8192, cache q8_0, 2 places ≈ 1,1 Go) il tient à l'aise
/// sur une carte de 16 Go.
pub const DEFAULT_TRANSLATE_MODEL: &str = "hf.co/tencent/Hy-MT3-7B-GGUF:Q8_0";
/// Hy-MT3 7B en Q4_K_M (≈ 5,1 Go) : version légère.
pub const HY_MT3_LIGHT_MODEL: &str = "hf.co/tencent/Hy-MT3-7B-GGUF:Q4_K_M";
/// TranslateGemma 12B (Ollama `translategemma:12b`), l'ancien défaut.
pub const TRANSLATEGEMMA_MODEL: &str = "translategemma:12b";
/// Lignes précédentes données au modèle pour le sens (non traduites).
pub const CONTEXT_LINES: usize = 5;

/// Pilotage du modèle : `Mt` (modèle de traduction pur, complétion brute,
/// une phrase à la fois) ou `Chat` (lots de lignes en JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateEngine {
    Mt,
    Chat,
}

/// Service embarqué dans le conteneur, ou serveur externe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceMode {
    Embedded,
    Remote,
}

/// Qui traduit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateProvider {
    Ollama,
    Minimax,
}

impl TranslateEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            TranslateEngine::Mt => "mt",
            TranslateEngine::Chat => "chat",
        }
    }
}

impl ServiceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ServiceMode::Embedded => "embedded",
            ServiceMode::Remote => "remote",
        }
    }
}

impl TranslateProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            TranslateProvider::Ollama => "ollama",
            TranslateProvider::Minimax => "minimax",
        }
    }
}

/// Configuration de la traduction des commentaires (`CommentaryConfig`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommentaryConfig {
    pub transcribe_mode: ServiceMode,
    pub translate_mode: ServiceMode,
    pub transcribe_url: String,
    pub transcribe_model: String,
    pub translate_url: String,
    pub translate_model: String,
    pub translate_engine: TranslateEngine,
    pub translate_provider: TranslateProvider,
    /// Jeton `Bearer` du serveur de traduction (clé MiniMax, ou TRANSLATE_API_KEY).
    pub translate_api_key: String,
    /// Sous-titres par requête de traduction.
    pub batch: usize,
    /// Lots traduits en même temps.
    pub parallel: usize,
    /// Durée d'un tronçon audio (s).
    pub chunk_sec: u32,
    /// Raison de l'inactivité de la fonctionnalité, ou `None` si elle est active.
    pub disabled_reason: Option<String>,
    /// Modèle de secours (même fournisseur en ligne) pour reprendre les lignes
    /// que le modèle principal a laissées en anglais ou mal écrites.
    pub repair_model: Option<String>,
}

impl CommentaryConfig {
    /// Forme de l'objet Node (clés en camelCase), pour les journaux et les tests.
    pub fn to_json(&self) -> Value {
        json!({
            "transcribeMode": self.transcribe_mode.as_str(),
            "translateMode": self.translate_mode.as_str(),
            "transcribeUrl": self.transcribe_url,
            "transcribeModel": self.transcribe_model,
            "translateUrl": self.translate_url,
            "translateModel": self.translate_model,
            "translateEngine": self.translate_engine.as_str(),
            "translateProvider": self.translate_provider.as_str(),
            "translateApiKey": self.translate_api_key,
            "batch": self.batch,
            "parallel": self.parallel,
            "chunkSec": self.chunk_sec,
            "disabledReason": self.disabled_reason,
        })
    }
}

impl CommentaryConfig {
    /// Contexte à fournir au début d'un lot et lors d'une reprise isolée.
    pub(super) fn context_lines(&self) -> usize {
        match self.translate_engine {
            TranslateEngine::Chat => CONTEXT_LINES,
            TranslateEngine::Mt if is_hy_mt3(&self.translate_model) => 1,
            TranslateEngine::Mt => 0,
        }
    }

    /// Moteurs employés, pour le journal du démarrage d'une traduction :
    /// « transcription : Whisper embarqué (…) ; traduction : MiniMax (…) ».
    pub fn engines_label(&self) -> String {
        let asr = if self.transcribe_mode == ServiceMode::Remote {
            format!(
                "serveur externe {} ({})",
                self.transcribe_url, self.transcribe_model
            )
        } else if is_parakeet_model(&self.transcribe_model) {
            format!("Parakeet embarqué ({})", self.transcribe_model)
        } else {
            format!("Whisper embarqué ({})", self.transcribe_model)
        };
        let mt = match self.translate_provider {
            TranslateProvider::Minimax => "MiniMax",
            TranslateProvider::Ollama if self.translate_mode == ServiceMode::Remote => {
                "serveur externe"
            }
            TranslateProvider::Ollama => "Ollama embarqué",
        };
        format!(
            "transcription : {asr} ; traduction : {mt} ({})",
            self.translate_model
        )
    }
}

/// Pourquoi le moteur choisi dans les Paramètres (`transcribe_engine`) n'est
/// PAS celui qui servira, ou `None` s'il est bien appliqué : serveur externe
/// (`TRANSCRIBE_URL`) ou modèle imposé (`TRANSCRIBE_MODEL`).
pub fn transcribe_engine_override(s: &Settings) -> Option<String> {
    if let Some(url) = env_trim("TRANSCRIBE_URL") {
        return Some(format!(
            "La transcription passe par un serveur externe (TRANSCRIBE_URL = {url}) : ce choix est sans effet."
        ));
    }
    if let Some(model) = env_trim("TRANSCRIBE_MODEL") {
        return Some(format!(
            "La variable TRANSCRIBE_MODEL = {model} est définie dans le conteneur : elle l'emporte sur ce choix. Retirez-la pour utiliser le moteur choisi ici."
        ));
    }
    if settings::transcribe_engine(s) == "parakeet" {
        if let Some(why) = super::local_ai::asr_fallback() {
            return Some(format!(
                "Parakeet n'a pas pu être chargé au dernier travail ({why}) : Whisper turbo l'a remplacé. Nouvel essai de Parakeet au prochain match."
            ));
        }
    }
    None
}

/// `intEnv` : entier borné d'une variable, `def` si absente, vide ou non numérique.
pub(crate) fn int_env(name: &str, def: f64, min: f64, max: f64) -> f64 {
    match env(name) {
        Some(v) if !v.is_empty() => {
            let n = crate::api::js_number(&v);
            if n.is_finite() {
                js::min(max, js::max(min, n.trunc()))
            } else {
                def
            }
        }
        _ => def,
    }
}

fn trim_url(s: Option<String>) -> String {
    let t = s.unwrap_or_default();
    js::trim(&t).trim_end_matches('/').to_string()
}

/// Réglages de vitesse de la traduction locale choisis dans les Paramètres
/// (posés au démarrage et à chaque enregistrement, lus par chaque travail).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TranslateTuning {
    /// Lots traduits en même temps par Ollama (1 à 8) ; `None` : `TRANSLATE_PARALLEL`, sinon 2.
    pub parallel: Option<usize>,
    /// Prompt court ([`TRANSLATE_SHORT_PROMPT`]) et contexte de 4096 au lieu de 8192.
    pub short_prompt: bool,
    /// Réponse compacte `{"<id>":"<traduction>"}` imposée par schéma.
    pub compact: bool,
}

static TUNING: Mutex<TranslateTuning> = Mutex::new(TranslateTuning {
    parallel: None,
    short_prompt: false,
    compact: false,
});

pub fn set_translate_tuning(t: TranslateTuning) {
    *TUNING.lock().unwrap_or_else(|e| e.into_inner()) = t;
}

pub fn translate_tuning() -> TranslateTuning {
    *TUNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Requêtes de traduction simultanées avec Ollama : choix des Paramètres,
/// sinon `TRANSLATE_PARALLEL`, sinon 2.
pub fn translate_parallel() -> usize {
    match translate_tuning().parallel {
        Some(n) => n.clamp(1, 8),
        None => translate_parallel_default(),
    }
}

/// Sans choix dans les Paramètres : `TRANSLATE_PARALLEL`, sinon 2.
pub fn translate_parallel_default() -> usize {
    int_env("TRANSLATE_PARALLEL", 2.0, 1.0, 8.0) as usize
}

/// `engineFor` : moteur forcé (`TRANSLATE_ENGINE`), sinon 'mt' pour MiLMMT.
pub fn engine_for(model: &str, forced: Option<&str>) -> TranslateEngine {
    match forced.map(|f| js::trim(f).to_lowercase()).as_deref() {
        Some("mt") => TranslateEngine::Mt,
        Some("chat") => TranslateEngine::Chat,
        _ if jsre!("milmmt", "i").is_match(model) || is_hunyuan_mt(model) => TranslateEngine::Mt,
        _ => TranslateEngine::Chat,
    }
}

/// Service de traduction en ligne : adresse, clé, modèle.
#[derive(Debug, Clone, PartialEq)]
pub struct OnlineTranslator {
    pub url: String,
    pub key: String,
    pub model: String,
}

/// `minimaxTranslateConfig` : traduction par MiniMax demandée ET une clé
/// MiniMax présente ; `None` sinon (et si les réglages sont illisibles).
pub fn minimax_translate_config(s: &Settings) -> Option<OnlineTranslator> {
    if !s.is_readable() || !settings::minimax_translate_wanted(s) {
        return None;
    }
    settings::minimax_api_key(s).map(|key| OnlineTranslator {
        url: format!("{}/v1", settings::minimax_api_url()),
        key,
        model: settings::minimax_translate_model(s),
    })
}

/// `commentaryConfig`.
pub fn commentary_config(s: &Settings) -> CommentaryConfig {
    let minimax = minimax_translate_config(s);
    // Seule voie en ligne : MiniMax (API compatible OpenAI), jamais sans choix
    // explicite (« Moteur de traduction » ou case MiniMax des Paramètres).
    let online = minimax.clone();
    let translate_model = match &online {
        Some(o) => o.model.clone(),
        None => settings::translate_local_model(s)
            .or_else(|| env_trim("TRANSLATE_MODEL"))
            .unwrap_or_else(|| DEFAULT_TRANSLATE_MODEL.into()),
    };
    let remote_asr = trim_url(env("TRANSCRIBE_URL"));
    let remote_mt = match &online {
        Some(o) => o.url.clone(),
        None => trim_url(env("TRANSLATE_URL")),
    };
    // Moteur embarqué choisi dans les Paramètres : Parakeet (défaut), Whisper
    // turbo ou Whisper large-v3 ; `TRANSCRIBE_MODEL` l'emporte, et un serveur
    // externe (`TRANSCRIBE_URL`) garde son propre modèle.
    let chosen = (remote_asr.is_empty() && env_trim("TRANSCRIBE_MODEL").is_none())
        .then(|| crate::settings::transcribe_engine(s));
    let asr_ok = !remote_asr.is_empty() || embedded_whisper_available();
    let mt_ok = !remote_mt.is_empty() || embedded_ollama_available();
    let disabled_reason = if env("COMMENTARY_DISABLED").as_deref() == Some("1") {
        Some("traduction des commentaires désactivée (COMMENTARY_DISABLED=1)")
    } else if !asr_ok && !mt_ok {
        Some("serveurs de transcription et de traduction non configurés (TRANSCRIBE_URL, TRANSLATE_URL)")
    } else if !asr_ok {
        Some("serveur de transcription non configuré (TRANSCRIBE_URL)")
    } else if !mt_ok {
        Some("serveur de traduction non configuré (TRANSLATE_URL)")
    } else {
        None
    };
    let mode = |remote: &str| {
        if remote.is_empty() {
            ServiceMode::Embedded
        } else {
            ServiceMode::Remote
        }
    };
    CommentaryConfig {
        transcribe_mode: mode(&remote_asr),
        translate_mode: mode(&remote_mt),
        transcribe_url: remote_asr.clone(),
        transcribe_model: match chosen {
            Some("whisper-large") => WHISPER_LARGE_MODEL.into(),
            Some("parakeet") => PARAKEET_MODEL.into(),
            _ => env_trim("TRANSCRIBE_MODEL").unwrap_or_else(|| DEFAULT_TRANSCRIBE_MODEL.into()),
        },
        translate_url: if remote_mt.is_empty() {
            format!("{}/v1", embedded_ollama_url())
        } else {
            remote_mt.clone()
        },
        translate_engine: if online.is_some() {
            TranslateEngine::Chat
        } else {
            engine_for(&translate_model, env("TRANSLATE_ENGINE").as_deref())
        },
        translate_model,
        translate_provider: if minimax.is_some() {
            TranslateProvider::Minimax
        } else {
            TranslateProvider::Ollama
        },
        translate_api_key: match &online {
            Some(o) => o.key.clone(),
            None => env_trim("TRANSLATE_API_KEY").unwrap_or_default(),
        },
        // En ligne, chaque lot repaie toute la consigne (≈ 2 700 jetons) et
        // compte dans les requêtes par minute : lots deux fois plus grands
        // (même qualité mesurée, 39 % de jetons envoyés en moins).
        batch: int_env(
            "TRANSLATE_BATCH",
            if online.is_some() { 28.0 } else { 14.0 },
            1.0,
            60.0,
        ) as usize,
        parallel: if online.is_some() {
            // API en ligne (MiniMax) : 8 lots à la fois par défaut, comme Node.
            int_env("TRANSLATE_PARALLEL", 8.0, 1.0, 16.0) as usize
        } else {
            settings::translate_tuning(s)
                .parallel
                .unwrap_or_else(translate_parallel)
        },
        chunk_sec: int_env("COMMENTARY_CHUNK_SEC", 120.0, 30.0, 3600.0) as u32,
        disabled_reason: disabled_reason.map(String::from),
        // Secours : réglable pour MiniMax (Paramètres), jamais en local.
        repair_model: if minimax.is_some() {
            settings::translate_repair_model(s)
        } else {
            None
        },
    }
}

/// Requêtes de traduction envoyées à MiniMax par minute, au plus
/// (`MINIMAX_RPM`). Le forfait en accepte 60, tous modèles de texte confondus
/// (mesuré le 2026-12-30), puis refuse tout jusqu'à la minute suivante.
fn minimax_rpm() -> usize {
    int_env("MINIMAX_RPM", 55.0, 1.0, 10_000.0) as usize
}

/// Attente après un refus « trop de requêtes », et nombre d'attentes : plus de
/// deux minutes en tout, le débit revient au plus tard à la minute suivante.
const THROTTLE_WAIT_MS: u64 = 15_000;
const THROTTLE_TRIES: usize = 9;

/// Heures de départ des requêtes de la dernière minute.
#[derive(Default)]
struct Pace(std::collections::VecDeque<std::time::Instant>);

impl Pace {
    /// Réserve un départ (`None`), ou dit combien de temps attendre.
    fn take(&mut self, now: std::time::Instant, per_minute: usize) -> Option<Duration> {
        const MINUTE: Duration = Duration::from_secs(60);
        while self
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t) >= MINUTE)
        {
            self.0.pop_front();
        }
        if self.0.len() < per_minute {
            self.0.push_back(now);
            return None;
        }
        self.0.front().map(|t| MINUTE - now.duration_since(*t))
    }
}

/// Attend son tour avant une requête MiniMax (débit partagé par tous les lots).
async fn minimax_turn(signal: Option<&AbortSignal>) {
    static PACE: Mutex<Pace> = Mutex::new(Pace(std::collections::VecDeque::new()));
    while !is_aborted(signal) {
        let wait = PACE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(std::time::Instant::now(), minimax_rpm());
        match wait {
            Some(w) => sleep(w.as_millis() as u64 + 1, signal).await,
            None => return,
        }
    }
}

/// Code d'erreur MiniMax : `base_resp.status_code`, ou entre parenthèses à la
/// fin de `error.message` (« Token Plan rate limit reached: … (2062) »).
fn minimax_code(d: Option<&Value>) -> Option<i64> {
    js::prop(js::prop(d, "base_resp"), "status_code")
        .and_then(Value::as_i64)
        .filter(|c| *c != 0)
        .or_else(|| {
            let m = js::prop(js::prop(d, "error"), "message")?.as_str()?;
            m.trim_end()
                .strip_suffix(')')?
                .rsplit_once('(')?
                .1
                .parse()
                .ok()
        })
}

/// Trop de requêtes ou de jetons par minute : une attente suffit.
fn is_throttle(code: Option<i64>) -> bool {
    matches!(code, Some(1002 | 1039 | 2062))
}

/// Quota ou crédit d'un service en ligne épuisé (MiniMax) : rien ne
/// sert de réessayer tout de suite, ni d'enchaîner d'autres matchs.
pub fn is_quota_error(msg: &str) -> bool {
    let m = msg.to_lowercase();
    [
        "quota",
        "crédit épuisé",
        "usage limit",
        "insufficient balance",
        "(code 1008)",
        "(code 2056)",
    ]
    .iter()
    .any(|k| m.contains(k))
}

/// Pause de la file de traduction après un quota épuisé
/// (`QUOTA_PAUSE_MIN`, 60 min par défaut), en ms.
pub fn quota_pause_ms() -> f64 {
    int_env("QUOTA_PAUSE_MIN", 60.0, 1.0, 1440.0) * 60_000.0
}

/// Service local ou en ligne injoignable ou en erreur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Transcription,
    Traduction,
}

/// `ServiceError` : le travail s'arrête et sera repris plus tard.
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceError {
    pub message: String,
    pub service: Service,
}

impl ServiceError {
    fn new(message: impl Into<String>, service: Service) -> Self {
        ServiceError {
            message: message.into(),
            service,
        }
    }
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Erreur de [`transcribe_audio`] : service en cause, ou autre (fichier illisible…).
#[derive(Debug, Clone, PartialEq)]
pub enum AiError {
    Service(ServiceError),
    Other(String),
}

impl AiError {
    pub fn message(&self) -> &str {
        match self {
            AiError::Service(e) => &e.message,
            AiError::Other(m) => m,
        }
    }
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// `fetchErrorText` : cause lisible d'un échec réseau (`ECONNREFUSED`, délai…).
fn fetch_error_text(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "délai dépassé".into();
    }
    let mut src: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = src {
        if let Some(io) = s.downcast_ref::<std::io::Error>() {
            match io.kind() {
                std::io::ErrorKind::ConnectionRefused => return "ECONNREFUSED".into(),
                std::io::ErrorKind::ConnectionReset => return "ECONNRESET".into(),
                std::io::ErrorKind::TimedOut => return "ETIMEDOUT".into(),
                std::io::ErrorKind::ConnectionAborted => return "ECONNABORTED".into(),
                _ => {}
            }
        }
        if s.to_string().contains("dns error") {
            return "ENOTFOUND".into();
        }
        src = s.source();
    }
    "fetch failed".into()
}

enum Sent {
    Ok(reqwest::Response),
    /// Échec réseau : texte de `fetchErrorText`.
    Failed(String),
}

/// Envoie une requête sous délai et interruption.
async fn send(
    req: reqwest::RequestBuilder,
    timeout: Duration,
    signal: Option<&AbortSignal>,
) -> Sent {
    tokio::select! {
        r = req.timeout(timeout).send() => match r {
            Ok(r) => Sent::Ok(r),
            Err(e) => Sent::Failed(fetch_error_text(&e)),
        },
        _ = wait_aborted(signal) => Sent::Failed("interrompu".into()),
    }
}

/// Corps de la réponse (`res.text()`), `None` si sa lecture échoue.
async fn body_text(res: reqwest::Response, signal: Option<&AbortSignal>) -> Option<String> {
    tokio::select! {
        t = res.text() => t.ok(),
        _ = wait_aborted(signal) => None,
    }
}

/// `(await res.text()).replace(/\s+/g, ' ').slice(0, 200)`.
fn detail_of(text: Option<String>) -> String {
    let t = text.unwrap_or_default();
    js::slice_utf16(&jsre!(r"\s+").replace_all(&t, " "), 200)
}

fn with_detail(head: String, detail: &str) -> String {
    if detail.is_empty() {
        head
    } else {
        format!("{head} — {detail}")
    }
}

fn ms(d: Option<Duration>, def: u64) -> u64 {
    d.map_or(def, |d| d.as_millis() as u64)
}

// ---------------------------------------------------------------- transcription

/// Options de [`transcribe_audio`].
#[derive(Clone, Default)]
pub struct TranscribeOptions {
    /// Prompt initial de Whisper (noms des équipes et des joueurs).
    pub prompt: Option<String>,
    pub signal: Option<AbortSignal>,
    /// Délai max d'un tronçon (`TRANSCRIBE_TIMEOUT_MS`, 20 min par défaut).
    pub timeout: Option<Duration>,
    /// Attente avant le nouvel essai après une erreur réseau ou 5xx (3 s).
    pub retry_delay: Option<Duration>,
}

/// `transcribeAudio` : transcrit un tronçon par le serveur externe. Une
/// erreur réseau ou 5xx est retentée une fois ; au-delà, [`ServiceError`].
pub async fn transcribe_audio(
    file: &str,
    cfg: &CommentaryConfig,
    o: &TranscribeOptions,
) -> Result<Transcript, AiError> {
    let audio = tokio::fs::read(file).await.map_err(|e| {
        AiError::Other(match e.kind() {
            std::io::ErrorKind::NotFound => {
                format!("ENOENT: no such file or directory, open '{file}'")
            }
            _ => e.to_string(),
        })
    })?;
    let url = format!("{}/audio/transcriptions", cfg.transcribe_url);
    let timeout = o.timeout.unwrap_or_else(|| {
        Duration::from_millis(
            int_env("TRANSCRIBE_TIMEOUT_MS", 1_200_000.0, 10_000.0, 21_600_000.0) as u64,
        )
    });
    let signal = o.signal.as_ref();
    let svc = |m: String| AiError::Service(ServiceError::new(m, Service::Transcription));
    let name = file
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("audio.ogg")
        .to_string();
    let mime = if file.ends_with(".mp3") {
        "audio/mpeg"
    } else {
        "audio/ogg"
    };
    let mut last = String::new();
    for _attempt in 0..2 {
        if is_aborted(signal) {
            return Err(svc("transcription interrompue".into()));
        }
        let part = reqwest::multipart::Part::bytes(audio.clone())
            .file_name(name.clone())
            .mime_str(mime)
            .map_err(|e| AiError::Other(e.to_string()))?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("model", cfg.transcribe_model.clone())
            .text("language", "en")
            .text("response_format", "verbose_json")
            .text("timestamp_granularities[]", "segment")
            .text("timestamp_granularities[]", "word")
            .text("temperature", "0");
        if let Some(p) = o.prompt.as_deref().filter(|p| !p.is_empty()) {
            form = form.text("prompt", p.to_string());
        }
        let mut req = ai_client().post(&url).multipart(form);
        if let Some(k) = env("TRANSCRIBE_API_KEY").filter(|k| !k.is_empty()) {
            req = req.header("Authorization", format!("Bearer {k}"));
        }
        let res = match send(req, timeout, signal).await {
            Sent::Ok(r) => r,
            Sent::Failed(why) => {
                last = format!(
                    "serveur de transcription injoignable ({}) : {why}",
                    cfg.transcribe_url
                );
                if is_aborted(signal) {
                    break;
                }
                sleep(ms(o.retry_delay, 3000), signal).await;
                continue;
            }
        };
        let status = res.status().as_u16();
        if res.status().is_success() {
            let body = body_text(res, signal).await.and_then(|t| js_parse(&t));
            let Some(body) = body else {
                return Err(svc("réponse de transcription illisible (JSON attendu, response_format=verbose_json)".into()));
            };
            let has = |k: &str| body.as_object().is_some_and(|o| o.contains_key(k));
            if !body.is_object() || (!has("segments") && !has("words") && !has("text")) {
                return Err(svc(
                    "réponse de transcription inattendue (ni segments ni texte)".into(),
                ));
            }
            return Ok(parse_verbose_json(&body));
        }
        let detail = detail_of(body_text(res, signal).await);
        last = with_detail(format!("serveur de transcription : HTTP {status}"), &detail);
        if status < 500 {
            break;
        }
        sleep(ms(o.retry_delay, 3000), signal).await;
    }
    Err(svc(if last.is_empty() {
        "transcription impossible".into()
    } else {
        last
    }))
}

/// `whisperPrompt` : contexte et orthographe des noms propres (tronqué à 600 caractères).
pub fn whisper_prompt<S: AsRef<str>>(home: &str, away: &str, players: &[S]) -> String {
    let base = format!("NBA basketball game commentary: {away} at {home}.");
    let mut out = base.clone();
    for p in players {
        let next = format!(
            "{out}{}{}",
            if out == base { " " } else { ", " },
            p.as_ref()
        );
        if js::utf16_len(&next) > 600 {
            break;
        }
        out = next;
    }
    if out == base {
        out
    } else {
        format!("{out}.")
    }
}

// ---------------------------------------------------------------- traduction

/// Prompt système par défaut de la traduction (texte exact de Node).
pub const TRANSLATE_SYSTEM_PROMPT: &str = include_str!("translate_prompt.txt");

/// Prompt effectif : fichier `TRANSLATE_PROMPT_FILE` s'il est lisible, sinon le prompt par défaut.
pub fn translate_system_prompt() -> String {
    if let Some(file) = env_trim("TRANSLATE_PROMPT_FILE") {
        match std::fs::read_to_string(&file) {
            Ok(t) => {
                let t = js::trim(&t);
                if !t.is_empty() {
                    return t.to_string();
                }
            }
            Err(e) => eprintln!(
                "[commentaires] prompt {file} illisible, prompt par défaut utilisé : {}",
                if e.kind() == std::io::ErrorKind::NotFound {
                    format!("ENOENT: no such file or directory, open '{file}'")
                } else {
                    e.to_string()
                }
            ),
        }
    }
    base_prompt().to_string()
}

/// Prompt court (réglage « prompt court ») : mêmes règles, glossaire réduit à
/// l'essentiel, environ trois fois moins de jetons. Il tient avec l'effectif,
/// un lot et la réponse dans un contexte de 4096.
pub const TRANSLATE_SHORT_PROMPT: &str = include_str!("translate_prompt_short.txt");

fn base_prompt() -> &'static str {
    if translate_tuning().short_prompt {
        TRANSLATE_SHORT_PROMPT.trim_end()
    } else {
        TRANSLATE_SYSTEM_PROMPT
    }
}

/// Début de la consigne de réponse, à la fin des prompts.
const ANSWER_MARK: &str = "\n\nRéponds uniquement";

/// Consigne de la réponse compacte : une clé par ligne, plus de `"i"` ni de
/// `"fr"` à écrire (un cinquième de jetons en moins par lot).
const COMPACT_ANSWER: &str = "Réponds uniquement avec ce JSON, sans texte autour : {\"<id>\":\"<traduction>\"} — une clé par ligne de « lines » (son id, entre guillemets), dans le même ordre, et rien d'autre.";

/// Réponse compacte demandée pour ce modèle ? (Réglage des Paramètres, avec
/// Ollama seulement : une API en ligne garde le format d'origine.)
pub fn compact_answer(cfg: &CommentaryConfig) -> bool {
    translate_tuning().compact && cfg.translate_provider == TranslateProvider::Ollama
}

/// Prompt système des lots pour cette configuration : [`translate_system_prompt`],
/// avec la consigne de réponse compacte quand elle est demandée.
pub fn batch_system_prompt(cfg: &CommentaryConfig) -> String {
    let p = translate_system_prompt();
    if !compact_answer(cfg) {
        return p;
    }
    let cut = p.rfind(ANSWER_MARK).unwrap_or(p.len());
    format!("{}\n\n{COMPACT_ANSWER}", p[..cut].trim_end())
}

/// Dernier recours pour une ligne : mêmes consignes basket, réponse en texte brut.
pub fn plain_translate_prompt() -> &'static str {
    static FULL: OnceLock<String> = OnceLock::new();
    static SHORT: OnceLock<String> = OnceLock::new();
    let short = translate_tuning().short_prompt;
    (if short { &SHORT } else { &FULL }).get_or_init(|| {
        let p = base_prompt();
        let cut = p.rfind(ANSWER_MARK).unwrap_or(p.len());
        format!("{}\n\nRéponds uniquement avec la traduction française de la ligne demandée, sur une seule ligne : ni guillemets, ni étiquette, ni explication.", &p[..cut])
    })
}

/// Qwen3 « réfléchit » à voix haute par défaut : `/no_think` le coupe.
pub fn needs_no_think(model: &str) -> bool {
    jsre!("qwen3", "i").is_match(model)
}

/// Ligne à traduire.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslateLine {
    pub i: i64,
    pub en: String,
    /// Moment fort (commentateur qui crie, `emphasis` 2) : traduit avec l'élan
    /// d'un commentateur (`"fort": true` dans la requête).
    pub strong: bool,
}

/// Mesures d'un travail de traduction (toutes requêtes confondues) : combien
/// d'appels au modèle, combien de reprises, et le débit réel du modèle quand
/// le serveur le donne (Ollama : `eval_count`, `eval_duration`…). Sert au
/// bilan écrit dans le journal en fin de travail ([`TranslateStats::summary`]).
#[derive(Debug, Default)]
pub struct TranslateStats {
    /// Phrases déjà traduites pendant ce match, y compris les attentes partagées.
    pub mt_hits: AtomicU64,
    /// Nouvelles demandes après un échec du contrôle en mode phrase.
    pub mt_retries: AtomicU64,
    /// Requêtes envoyées au modèle (tous essais).
    pub requests: AtomicU64,
    /// Requêtes sans réponse exploitable (réseau, délai dépassé, HTTP ≥ 400).
    pub failed: AtomicU64,
    /// Lots redemandés en entier (réponse décalée ou trop douteuse).
    pub whole_retries: AtomicU64,
    /// Reprises limitées aux lignes manquantes d'un lot.
    pub targeted_retries: AtomicU64,
    /// Lots coupés en deux.
    pub splits: AtomicU64,
    /// Lignes demandées seules, en texte brut (dernier recours).
    pub plain: AtomicU64,
    /// Lignes reprises avec la consigne stricte (anglais resté, nom perdu).
    pub repairs: AtomicU64,
    /// Jetons de prompt comptés par le serveur et temps passé à les lire (ns) :
    /// un temps élevé dit que le cache du prompt ne joue pas.
    pub prompt_tokens: AtomicU64,
    pub prompt_ns: AtomicU64,
    /// Jetons produits et temps passé à les produire (ns).
    pub output_tokens: AtomicU64,
    pub output_ns: AtomicU64,
    /// Temps total des requêtes, vu d'ici (ms).
    pub wall_ms: AtomicU64,
}

impl TranslateStats {
    fn add(counter: &AtomicU64, n: u64) {
        counter.fetch_add(n, Ordering::Relaxed);
    }

    /// Compteurs de débit d'une réponse native d'Ollama.
    fn record_ollama(&self, d: Option<&Value>) {
        let n = |k: &str| js::prop(d, k).and_then(Value::as_u64).unwrap_or(0);
        Self::add(&self.prompt_tokens, n("prompt_eval_count"));
        Self::add(&self.prompt_ns, n("prompt_eval_duration"));
        Self::add(&self.output_tokens, n("eval_count"));
        Self::add(&self.output_ns, n("eval_duration"));
    }

    /// Débit du modèle (jetons produits par seconde), si le serveur l'a donné.
    pub fn tokens_per_sec(&self) -> Option<f64> {
        let ns = self.output_ns.load(Ordering::Relaxed);
        let n = self.output_tokens.load(Ordering::Relaxed);
        (ns > 0 && n > 0).then(|| n as f64 / (ns as f64 / 1e9))
    }

    /// Compteurs en JSON (bilan gardé par match, affiché dans les Paramètres).
    pub fn to_json(&self) -> Value {
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        json!({
            "requests": g(&self.requests),
            "mtHits": g(&self.mt_hits),
            "mtRetries": g(&self.mt_retries),
            "failed": g(&self.failed),
            "wholeRetries": g(&self.whole_retries),
            "targetedRetries": g(&self.targeted_retries),
            "splits": g(&self.splits),
            "plain": g(&self.plain),
            "repairs": g(&self.repairs),
            "outputTokens": g(&self.output_tokens),
            "tokensPerSec": self.tokens_per_sec().map(|t| (t * 10.0).round() / 10.0),
            "promptTokens": g(&self.prompt_tokens),
            "promptSec": (g(&self.prompt_ns) as f64 / 1e8).round() / 10.0,
            "requestSec": (g(&self.wall_ms) as f64 / 100.0).round() / 10.0,
        })
    }

    /// Bilan sur une ligne ; `None` si aucune requête n'est partie.
    pub fn summary(&self) -> Option<String> {
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let requests = g(&self.requests);
        if requests == 0 {
            return None;
        }
        let mut s = format!(
            "{requests} requête(s) en {:.0} s cumulées ({} échouée(s)) ; reprises : {} phrase(s) MT, {} lot(s) entier(s), {} ciblée(s), {} lot(s) coupé(s), {} ligne(s) en texte brut, {} réparation(s)",
            g(&self.wall_ms) as f64 / 1000.0,
            g(&self.failed),
            g(&self.mt_retries),
            g(&self.whole_retries),
            g(&self.targeted_retries),
            g(&self.splits),
            g(&self.plain),
            g(&self.repairs),
        );
        if let Some(tps) = self.tokens_per_sec() {
            s.push_str(&format!(
                " ; {} jetons produits à {tps:.0} jetons/s, {} jetons de prompt lus en {:.0} s",
                g(&self.output_tokens),
                g(&self.prompt_tokens),
                g(&self.prompt_ns) as f64 / 1e9
            ));
        }
        Some(s)
    }
}

fn count(o: &TranslateContext, pick: impl Fn(&TranslateStats) -> &AtomicU64) {
    if let Some(s) = &o.stats {
        TranslateStats::add(pick(s), 1);
    }
}

/// Contexte d'une traduction.
#[derive(Clone, Default)]
pub struct TranslateContext {
    /// Graine reproductible pour le banc MT. Les matchs gardent le tirage normal.
    pub mt_seed: Option<u32>,
    /// Début de réplique qui ne peut pas être traduit avec la précédente.
    pub mt_breaks: Vec<i64>,
    /// Phrases du moteur MT, partagées uniquement pendant ce match.
    pub mt_cache: Option<Arc<MtCache>>,
    /// Mesures du travail en cours (facultatif).
    pub stats: Option<Arc<TranslateStats>>,
    /// « Retraduire ce passage » : traduction actuelle de la ligne, jugée
    /// mauvaise par un spectateur ; le modèle doit en proposer une autre.
    pub previous: Option<String>,
    /// Match en cours (« Memphis Grizzlies @ Portland Trail Blazers »).
    pub match_label: Option<String>,
    /// Effectif du match (donné au LLM, toléré par le contrôle des noms).
    pub roster: Option<RosterIndex>,
    pub signal: Option<AbortSignal>,
    pub timeout: Option<Duration>,
    /// Attente avant le nouvel essai après une erreur réseau ou 5xx (3 s).
    pub retry_delay: Option<Duration>,
    /// Places de traduction partagées par tous les tronçons (`lot_slots`) :
    /// les reprises de lignes et les phrases du moteur `Mt` en prennent une
    /// chacune. `None` : pas de limite (banc d'essai).
    pub slots: Option<Arc<tokio::sync::Semaphore>>,
    /// Place tenue par le lot en cours : rendue avant ces requêtes à part
    /// (sinon un lot qui attend ses reprises bloquerait les places).
    pub held: Option<Arc<Mutex<Option<tokio::sync::OwnedSemaphorePermit>>>>,
}

impl TranslateContext {
    /// Rend la place tenue par le lot, s'il en tient une.
    fn release_held(&self) {
        if let Some(h) = &self.held {
            h.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
    }

    /// Attend une place pour une requête (sans effet sans `slots`).
    async fn slot(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.slots.clone()?.acquire_owned().await.ok()
    }
}

/// `buildUserMessage` : contexte à ne pas traduire, puis lignes, en JSON.
pub fn build_user_message(
    lines: &[TranslateLine],
    context: &[String],
    model: &str,
    roster: Option<&RosterIndex>,
    match_label: Option<&str>,
) -> String {
    let mut payload = Map::new();
    if let Some(m) = match_label.filter(|m| !m.is_empty()) {
        payload.insert("match".into(), Value::from(m));
    }
    if let Some(r) = roster.filter(|r| !r.full.is_empty()) {
        payload.insert("joueurs".into(), json!(r.full));
    }
    let mut terms = Map::new();
    for line in lines {
        for (src, fr) in basketball_terms(&line.en) {
            terms.insert(src.to_owned(), Value::from(fr));
        }
    }
    if !terms.is_empty() {
        payload.insert(
            "lexique anglais-français du basket".into(),
            Value::Object(terms),
        );
    }
    let jargon = jargon_in(&lines.iter().map(|l| l.en.as_str()).collect::<Vec<_>>());
    if !jargon.is_empty() {
        payload.insert("jargon".into(), json!(jargon));
    }
    payload.insert("context".into(), json!(context));
    payload.insert(
        "lines".into(),
        Value::Array(
            lines
                .iter()
                .map(|l| {
                    let en = english_commentary(&l.en, &names_for(&l.en, roster));
                    if l.strong {
                        json!({ "i": l.i, "en": en, "fort": true })
                    } else {
                        json!({ "i": l.i, "en": en })
                    }
                })
                .collect(),
        ),
    );
    format!(
        "Traduis ces lignes. Réponds uniquement avec le JSON demandé.\n{}{}",
        Value::Object(payload),
        if needs_no_think(model) {
            "\n/no_think"
        } else {
            ""
        }
    )
}

/// `buildPlainMessage` : une seule ligne, en texte brut.
pub fn build_plain_message(
    en: &str,
    context: &[String],
    model: &str,
    roster: Option<&RosterIndex>,
    match_label: Option<&str>,
) -> String {
    let mut parts =
        vec!["Traduis cette ligne en français. Réponds uniquement avec la traduction.".to_string()];
    if let Some(m) = match_label.filter(|m| !m.is_empty()) {
        parts.push(format!("match : {m}"));
    }
    if let Some(r) = roster.filter(|r| !r.full.is_empty()) {
        parts.push(format!("joueurs : {}", r.full.join(", ")));
    }
    for (src, fr) in basketball_terms(en) {
        parts.push(format!("Au basket, « {src} » se traduit par « {fr} »."));
    }
    let jargon = jargon_in(&[en]);
    if !jargon.is_empty() {
        parts.push(format!(
            "jargon (à garder tel quel) : {}",
            jargon.join(", ")
        ));
    }
    if !context.is_empty() {
        parts.push(format!(
            "context (à ne pas traduire) :\n{}",
            context.join("\n")
        ));
    }
    parts.push(format!(
        "ligne :\n{}",
        english_commentary(en, &names_for(en, roster))
    ));
    format!(
        "{}{}",
        parts.join("\n\n"),
        if needs_no_think(model) {
            "\n/no_think"
        } else {
            ""
        }
    )
}

fn strip_think(content: &str) -> String {
    let re = jsre!(r"<think>[\s\S]*?</think>", "i");
    js::trim(&re.replace_all(content, "")).to_string()
}

/// Préfixes de refus (`REFUSAL`), suivis d'autre chose qu'une lettre.
const REFUSALS: [&str; 13] = [
    "je suis désolée",
    "je suis désolé",
    "désolée",
    "désolé",
    "je ne peux pas",
    "je ne suis pas",
    "i'm sorry",
    "im sorry",
    "i am sorry",
    "sorry",
    "i cannot",
    "i can't",
    "as an ai",
];

/// `REFUSAL.test(s)` : refus ou excuse du modèle à la place d'une traduction.
fn is_refusal(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    REFUSALS.iter().any(|p| {
        let pc: Vec<char> = p.chars().collect();
        if chars.len() < pc.len() {
            return false;
        }
        let same = chars
            .iter()
            .zip(&pc)
            .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
        same && chars
            .get(pc.len())
            .is_none_or(|c| !jsre!(r"^\p{L}$").is_match(&c.to_string()))
    })
}

/// `parsePlainTranslation` : bloc <think>, balises ```, étiquette et
/// guillemets retirés ; un JSON n'est lu que s'il ne contient qu'une
/// traduction. Rend '' pour un refus ou une réponse inexploitable.
pub fn parse_plain_translation(content: &str) -> String {
    let mut s = strip_think(content);
    if let Some(c) = jsre!(r"```(?:\w+)?\s*([\s\S]*?)```").captures(&s) {
        s = js::trim(&c[1]).to_string();
    }
    if s.starts_with('[') || s.starts_with('{') {
        let found = parse_translation(&s);
        if found.len() == 1 {
            return found.values().next().cloned().unwrap_or_default();
        }
        let Some(Value::Object(o)) = js_parse(&s) else {
            return String::new();
        };
        let v = [o.get("fr"), o.get("traduction"), o.get("translation")]
            .into_iter()
            .find(|v| !matches!(v, None | Some(Value::Null)))
            .flatten();
        return match v {
            Some(Value::String(t)) => squash(t),
            _ => String::new(),
        };
    }
    let s1 = jsre!(
        r"^(?:traduction(?: française)?|français|french|fr)\s*:\s*",
        "i"
    )
    .replace(&s, "");
    let mut s = squash(&s1);
    if let Some(c) = jsre!(r#"^(?:«\s*(.*?)\s*»|"(.*)"|“(.*)”)$"#).captures(&s) {
        let inner = c
            .get(1)
            .or_else(|| c.get(2))
            .or_else(|| c.get(3))
            .map_or("", |m| m.as_str());
        s = js::trim(inner).to_string();
    }
    if is_refusal(&s) {
        String::new()
    } else {
        s
    }
}

/// `s.replace(/\s+/g, ' ').trim()`.
fn squash(s: &str) -> String {
    js::trim(&jsre!(r"\s+").replace_all(s, " ")).to_string()
}

/// `parseTranslation` : extrait les traductions (id → texte) d'une réponse de
/// LLM même mal emballée : bloc <think>, balises ```, texte autour du JSON,
/// tableau nu, clés approchantes. Vide si rien d'exploitable.
pub fn parse_translation(content: &str) -> IndexMap<i64, String> {
    let mut out = IndexMap::new();
    let mut s = strip_think(content);
    if let Some(c) = jsre!(r"```(?:json)?\s*([\s\S]*?)```", "i").captures(&s) {
        s = js::trim(&c[1]).to_string();
    }
    let mut data = js_parse(&s);
    if data.is_none() {
        if let (Some(a), Some(b)) = (s.find('{'), s.rfind('}')) {
            if b > a {
                data = js_parse(&s[a..=b]);
            }
        }
    }
    if data.is_none() {
        if let (Some(a), Some(b)) = (s.find('['), s.rfind(']')) {
            if b > a {
                data = js_parse(&s[a..=b]);
            }
        }
    }
    let list = match &data {
        Some(Value::Object(o)) => ["t", "translations", "lignes", "lines"]
            .iter()
            .map(|k| o.get(*k))
            .find(|v| !matches!(v, None | Some(Value::Null)))
            .flatten()
            .or_else(|| o.values().find(|v| v.is_array())),
        other => other.as_ref(),
    };
    let Some(Value::Array(list)) = list else {
        // Réponse compacte : {"<id>":"<traduction>"}, seule ou sous « t ».
        let map = match &data {
            Some(Value::Object(o)) => match o.get("t") {
                Some(Value::Object(t)) => Some(t),
                _ => Some(o),
            },
            _ => None,
        };
        for (k, v) in map.into_iter().flatten() {
            if let (Ok(id), Value::String(fr)) = (k.trim().parse::<i64>(), v) {
                out.insert(id, squash(fr));
            }
        }
        return out;
    };
    for item in list {
        let r = match item {
            Value::Object(r) => r,
            Value::Array(_) => continue,
            _ => continue,
        };
        let id_v = crate::jsval::or_else(r.get("i"), r.get("id"));
        let id = js::to_number(id_v);
        let fr = [r.get("fr"), r.get("text"), r.get("translation")]
            .into_iter()
            .find(|v| !matches!(v, None | Some(Value::Null)))
            .flatten();
        if let (true, Some(Value::String(fr))) = (id.is_finite() && id.fract() == 0.0, fr) {
            out.insert(id as i64, squash(fr));
        }
    }
    out
}

/// Minuscules sans accents ni ponctuation (comparaisons tolérantes).
fn fold(s: &str) -> String {
    let no_marks: String = s
        .nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect();
    let lower = no_marks.to_lowercase();
    let spaced = jsre!(r"[^\p{L}\p{N}\s]").replace_all(&lower, " ");
    squash(&spaced)
}

/// Défaut rédhibitoire d'une traduction (petits modèles : MiniMax Flash…),
/// absent de la ligne anglaise : écriture non latine (« il a certainement江区 »),
/// mots collés par `=`, `/`, `_`, `\`, un point ou une majuscule
/// (« en=float », « l/elbow », « vraimentTransitif », « les.extend »),
/// entité HTML (« &lt; ») ou barre verticale. `None` : rien à redire.
pub fn translation_defect(en: &str, fr: &str) -> Option<&'static str> {
    let foreign = jsre!(
        r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}\p{Cyrillic}\p{Arabic}\p{Hebrew}\p{Thai}\p{Devanagari}\u{3000}-\u{303F}\u{FF00}-\u{FFEF}]"
    );
    if foreign.is_match(fr) && !foreign.is_match(en) {
        return Some("écriture non latine");
    }
    if jsre!(r"&(lt|gt|amp|quot|apos|nbsp|#\d+);").is_match(fr) {
        return Some("entité HTML");
    }
    if fr.contains('|') && !en.contains('|') {
        return Some("barre verticale");
    }
    // Mot collé : présent tel quel dans l'anglais (DeRozan, Suns.com…), il passe.
    for m in jsre!(r"[\p{L}\d'’.=/_\\-]+").find_iter(fr) {
        let tok = m
            .as_str()
            .trim_matches(|c: char| c == '.' || c == '-' || c == '\'');
        // Nom à majuscules internes (VanVleet, MarJon) : pas un mot collé.
        let camel_name = jsre!(r"^\p{Lu}\p{Ll}+(?:\p{Lu}\p{Ll}+)+$").is_match(tok);
        let glued = jsre!(r"\p{L}[=/_\\]\p{L}").is_match(tok)
            || jsre!(r"\p{Ll}\.\p{L}").is_match(tok)
            || (!camel_name && jsre!(r"\p{Ll}{2}\p{Lu}").is_match(tok));
        if glued && !en.contains(tok) {
            return Some("mots collés");
        }
    }
    None
}

/// Mots outils anglais qui n'existent pas en français : leur présence en
/// minuscules trahit une phrase restée (en partie) en anglais.
const ENGLISH_ONLY: &[&str] = &[
    "the",
    "and",
    "with",
    "that",
    "this",
    "these",
    "those",
    "they",
    "them",
    "their",
    "there",
    "then",
    "than",
    "have",
    "has",
    "had",
    "was",
    "were",
    "would",
    "could",
    "should",
    "will",
    "what",
    "when",
    "where",
    "which",
    "who",
    "whose",
    "why",
    "how",
    "just",
    "really",
    "very",
    "going",
    "gonna",
    "wanna",
    "trying",
    "about",
    "because",
    "from",
    "into",
    "been",
    "being",
    "does",
    "did",
    "doesn't",
    "don't",
    "didn't",
    "can't",
    "won't",
    "isn't",
    "wasn't",
    "aren't",
    "it's",
    "that's",
    "he's",
    "she's",
    "they're",
    "we're",
    "you're",
    "i'm",
    "you",
    "your",
    "our",
    "his",
    "him",
    "her",
    "she",
    "he",
    "it",
    "its",
    "my",
    "of",
    "to",
    "for",
    "is",
    "are",
    "be",
    "at",
    "by",
    "we",
    "get",
    "got",
    "gets",
    "makes",
    "made",
    "takes",
    "took",
    "think",
    "know",
    "knows",
    "something",
    "nothing",
    "anything",
    "little",
    "guys",
    "some",
    "any",
    "every",
    "other",
    "another",
    "more",
    "most",
    "much",
    "many",
    "well",
    "good",
    "great",
    "nice",
    "not",
    "appreciate",
    "superb",
    "career",
    "unfortunate",
    "overdo",
];

/// Anglicismes en -ing et -ly d'usage courant en français : pas de l'anglais.
const FRENCH_LOANS: &[&str] = &[
    "timing",
    "pressing",
    "shooting",
    "coaching",
    "scouting",
    "spacing",
    "dribbling",
    "marketing",
    "parking",
    "meeting",
    "briefing",
    "planning",
    "casting",
    "standing",
    "ranking",
    "trading",
    "jogging",
    "camping",
    "building",
    "feeling",
    "bowling",
    "footing",
    "trash-talking",
    "trashtalking",
    "rugby",
    "rally",
    "jelly",
    "lobbying",
    "zapping",
    "brushing",
    "lifting",
    "sparring",
    "dancing",
    "smoking",
    "booking",
    "streaming",
    "running",
    "training",
    "warning",
];

/// Mots anglais restés dans une traduction (mots outils, adverbes en -ly,
/// formes en -ing), hors noms propres (majuscule) et passages entre
/// guillemets (citation, slogan). Vide : la ligne est bien en français.
pub fn english_leftovers(fr: &str) -> Vec<String> {
    let unquoted = jsre!(r#"«[^»]*»|"[^"]*"|“[^”]*”"#).replace_all(fr, " ");
    // Jargon gardé en anglais (« pick and roll », « catch and shoot ») : pas de l'anglais resté.
    let unquoted = strip_jargon(&unquoted);
    let mut out = Vec::new();
    for m in jsre!(r"[\p{L}'’-]+").find_iter(&unquoted) {
        let w = m.as_str().replace('’', "'");
        let w = w.trim_matches(|c: char| c == '\'' || c == '-');
        if w.is_empty() || !w.chars().next().is_some_and(char::is_lowercase) {
            continue;
        }
        let lower = w.to_lowercase();
        let ascii = lower
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '\'' || c == '-');
        let english = ENGLISH_ONLY.contains(&lower.as_str())
            || (ascii
                && !FRENCH_LOANS.contains(&lower.as_str())
                && ((lower.len() >= 5 && lower.ends_with("ly"))
                    || (lower.len() >= 6 && lower.ends_with("ing"))));
        if english && !out.contains(&lower) {
            out.push(lower);
        }
    }
    out
}

/// `validTranslation` : une traduction est-elle acceptable pour cette ligne ?
pub fn valid_translation(en: &str, fr: Option<&str>) -> bool {
    let Some(fr) = fr.filter(|f| !f.is_empty()) else {
        return false;
    };
    if translation_defect(en, fr).is_some() || literal_basket(en, fr) {
        return false;
    }
    if !jsre!(r"[\p{L}\p{N}]").is_match(fr) {
        return false;
    }
    if js::utf16_len(fr) as f64 > js::utf16_len(en) as f64 * 2.2 + 30.0 {
        return false;
    }
    if jsre!(r#""(i|fr|en)"\s*:"#).is_match(fr) {
        return false;
    }
    // Recopie de l'anglais : refusée, sauf pour une ligne faite seulement de
    // noms, de chiffres et de jargon (« LeBron James, Anthony Davis, Austin
    // Reaves »), qui se dit pareil en français.
    let words = jsre!(r"\s+").split(js::trim(en)).count();
    if words >= 4 && fold(fr) == fold(en) && !english_leftovers(en).is_empty() {
        return false;
    }
    true
}

/// Mots qu'un commentateur écrit avec une majuscule sans que ce soit un nom propre.
const NOT_NAMES: [&str; 14] = [
    "i", "i'm", "i've", "i'll", "i'd", "ok", "okay", "oh", "mr", "mrs", "god", "lord", "game",
    "coach",
];

/// Noms propres et chiffres d'une ligne anglaise.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchors {
    pub numbers: Vec<String>,
    /// 5 premières lettres pliées de chaque nom.
    pub names: Vec<String>,
}

/// `anchors` : chaque nombre, et chaque mot à majuscule qui n'ouvre pas une phrase.
pub fn anchors(en: &str) -> Anchors {
    let numbers = jsre!(r"\d+")
        .find_iter(en)
        .map(|m| m.as_str().to_string())
        .collect();
    let tokens: Vec<&str> = jsre!(r"\s+").split(en).filter(|t| !t.is_empty()).collect();
    let mut names = Vec::new();
    for (k, tok) in tokens.iter().enumerate() {
        let w1 = jsre!(r"^[^\p{L}]+|[^\p{L}']+$").replace_all(tok, "");
        let word = jsre!(r"'s$", "i").replace(&w1, "").into_owned();
        if !jsre!(r"^\p{Lu}").is_match(&word) || js::utf16_len(&word) < 2 {
            continue;
        }
        let Some(prev) = k.checked_sub(1).map(|p| tokens[p]) else {
            continue;
        };
        if jsre!(r#"[.!?…:"“]$"#).is_match(prev) {
            continue;
        }
        if NOT_NAMES.contains(&word.to_lowercase().as_str()) {
            continue;
        }
        names.push(js::slice_utf16(&fold(&word), 5));
    }
    Anchors { numbers, names }
}

/// `consistentTranslation` : la traduction garde-t-elle les chiffres et les
/// noms de la ligne (un nom corrigé vers un joueur proche compte comme rendu) ?
pub fn consistent_translation(en: &str, fr: &str, roster: Option<&RosterIndex>) -> bool {
    let a = anchors(&english_commentary(en, &[]));
    let fr_digits: Vec<&str> = jsre!(r"\d+").find_iter(fr).map(|m| m.as_str()).collect();
    if a.numbers.iter().any(|n| !fr_digits.contains(&n.as_str())) {
        return false;
    }
    let f = format!(" {}", fold(fr));
    a.names.iter().all(|n| name_rendered(n, &f, roster)) && names_kept(en, fr, roster)
}

/// Les joueurs de l'effectif nommés dans la ligne anglaise, même en tête de
/// phrase (que [`anchors`] ne retient pas), sont-ils tous dans la traduction ?
/// Un nom qui est aussi un mot anglais (Green, White, Smart, Holiday…) ne doit
/// jamais être traduit (« Vert », « Blanc »).
pub fn names_kept(en: &str, fr: &str, roster: Option<&RosterIndex>) -> bool {
    let Some(roster) = roster else { return true };
    has_players(fr, &roster_names_in(en, roster))
}

fn has_players(fr: &str, names: &[String]) -> bool {
    if names.is_empty() {
        return true;
    }
    // Un nom déjà identifié dans l'effectif ne doit pas être « retrouvé »
    // par proximité avec un autre joueur de la phrase (Brown et Braun).
    let f = format!(" {} ", fold(fr));
    names.iter().all(|n| f.contains(&format!(" {} ", fold(n))))
}

/// `schemaSafe` : schéma JSON imposé sans décaler les lignes (Gemma 4 E2B/E4B ;
/// `TRANSLATE_JSON_SCHEMA` = 1 / 0 pour forcer).
pub fn schema_safe(model: &str) -> bool {
    match env_trim("TRANSLATE_JSON_SCHEMA").as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => jsre!(r"gemma4:e[24]b", "i").is_match(model),
    }
}

fn translation_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "t": {
                "type": "array",
                "items": { "type": "object", "properties": { "i": { "type": "integer" }, "fr": { "type": "string" } }, "required": ["i", "fr"] },
            },
        },
        "required": ["t"],
    })
}

/// Schéma de la réponse compacte : une propriété obligatoire par ligne
/// demandée, dans l'ordre, et aucune autre. Le modèle ne peut ni sauter une
/// ligne, ni en ajouter, ni changer un numéro. Seuls `properties`, `required`
/// et `additionalProperties` servent : la base de tout convertisseur de
/// schéma en grammaire.
pub fn compact_schema(ids: &[i64]) -> Value {
    let mut props = Map::new();
    for i in ids {
        props.insert(i.to_string(), json!({ "type": "string" }));
    }
    json!({
        "type": "object",
        "properties": props,
        "required": ids.iter().map(|i| i.to_string()).collect::<Vec<_>>(),
        "additionalProperties": false,
    })
}

/// Ollama a refusé le schéma de la réponse compacte (version trop ancienne) :
/// plus envoyé jusqu'au redémarrage, la consigne du prompt suffit.
static SCHEMA_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// TranslateGemma n'accepte qu'un message utilisateur : gabarit Gemma brut.
pub fn needs_raw_gemma(model: &str) -> bool {
    jsre!("translategemma", "i").is_match(model)
}

pub fn gemma_raw_prompt(system: &str, user: &str) -> String {
    format!("<start_of_turn>user\n{system}\n\n{user}<end_of_turn>\n<start_of_turn>model\n")
}

/// Adresse de la requête de [`chat_completion`].
pub fn chat_url(cfg: &CommentaryConfig) -> String {
    let native = cfg.translate_mode == ServiceMode::Embedded;
    if native && needs_raw_gemma(&cfg.translate_model) {
        format!("{}/api/generate", ollama_base(&cfg.translate_url))
    } else if native {
        format!("{}/api/chat", ollama_base(&cfg.translate_url))
    } else {
        format!("{}/chat/completions", cfg.translate_url)
    }
}

/// Corps exact (JSON) de la requête de [`chat_completion`].
pub fn chat_body(
    system: &str,
    user: &str,
    cfg: &CommentaryConfig,
    temperature: f64,
    json_mode: bool,
) -> String {
    chat_body_for(system, user, cfg, temperature, json_mode, &[])
}

/// [`chat_body`] d'un lot dont on connaît les lignes (`ids`) : avec la réponse
/// compacte et l'Ollama embarqué, le schéma exact du lot est imposé.
pub fn chat_body_for(
    system: &str,
    user: &str,
    cfg: &CommentaryConfig,
    temperature: f64,
    json_mode: bool,
    ids: &[i64],
) -> String {
    let compact = json_mode
        && !ids.is_empty()
        && compact_answer(cfg)
        && !SCHEMA_REFUSED.load(Ordering::Relaxed);
    let native = cfg.translate_mode == ServiceMode::Embedded;
    let raw = native && needs_raw_gemma(&cfg.translate_model);
    let t = js_num_value(temperature);
    let messages = json!([
        { "role": "system", "content": system },
        { "role": "user", "content": user },
    ]);
    let mut b = Map::new();
    b.insert("model".into(), Value::from(cfg.translate_model.clone()));
    if raw {
        b.insert("prompt".into(), Value::from(gemma_raw_prompt(system, user)));
        b.insert("raw".into(), Value::Bool(true));
        b.insert("stream".into(), Value::Bool(false));
        b.insert("keep_alive".into(), Value::from("10m"));
        if compact {
            b.insert("format".into(), compact_schema(ids));
        }
        b.insert(
            "options".into(),
            json!({ "temperature": t, "top_p": 0.9, "num_ctx": ollama_num_ctx(), "num_predict": 1200, "stop": ["<end_of_turn>"] }),
        );
    } else if native {
        b.insert("messages".into(), messages);
        b.insert("stream".into(), Value::Bool(false));
        b.insert("keep_alive".into(), Value::from("10m"));
        // Gemma 4, Qwen 3… « réfléchissent » par défaut sous Ollama : des
        // centaines de jetons cachés par lot (bien plus lent),
        // comptés dans `num_predict` (réponse tronquée, lot retenté). Inutile
        // pour traduire des sous-titres ; sans effet sur un modèle qui ne
        // réfléchit pas.
        b.insert("think".into(), Value::Bool(false));
        if compact {
            b.insert("format".into(), compact_schema(ids));
        } else if json_mode && !compact_answer(cfg) && schema_safe(&cfg.translate_model) {
            b.insert("format".into(), translation_schema());
        }
        b.insert(
            "options".into(),
            json!({ "temperature": t, "top_p": 0.9, "num_ctx": ollama_num_ctx(), "num_predict": 1200 }),
        );
    } else if cfg.translate_provider == TranslateProvider::Minimax {
        b.insert("messages".into(), messages);
        b.insert("stream".into(), Value::Bool(false));
        b.insert("temperature".into(), t);
        if cfg.translate_model.starts_with("DeepSeek") {
            // Réfléchit par défaut (« high »), et se coupe, au contraire des modèles MiniMax.
            b.insert("thinking".into(), json!({ "type": "disabled" }));
        } else {
            b.insert("reasoning_effort".into(), Value::from("low"));
        }
    } else {
        b.insert("messages".into(), messages);
        b.insert("temperature".into(), t);
        b.insert("top_p".into(), json!(0.9));
        b.insert("stream".into(), Value::Bool(false));
        if json_mode {
            b.insert("response_format".into(), json!({ "type": "json_object" }));
        }
    }
    Value::Object(b).to_string()
}

fn post_json(url: &str, body: &str, key: &str) -> reqwest::RequestBuilder {
    let mut req = ai_client()
        .post(url)
        .header("Content-Type", "application/json")
        .body(body.to_string());
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    req
}

fn translate_timeout(o: &TranslateContext) -> Duration {
    o.timeout.unwrap_or_else(|| {
        Duration::from_millis(
            int_env("TRANSLATE_TIMEOUT_MS", 300_000.0, 5_000.0, 3_600_000.0) as u64,
        )
    })
}

fn missing_model(cfg: &CommentaryConfig) -> String {
    format!(
        "modèle de traduction « {m} » absent d'Ollama (ollama pull {m})",
        m = cfg.translate_model
    )
}

/// Signale (une fois) un modèle qui réfléchit encore malgré `think: false`
/// (Ollama trop ancien) : c'est ce qui rend la traduction locale très lente.
fn warn_if_thinking(d: Option<&Value>, model: &str) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let thinking = js::prop(js::prop(d, "message"), "thinking")
        .and_then(Value::as_str)
        .is_some_and(|t| !t.trim().is_empty());
    if thinking && !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "[commentaires] {model} réfléchit avant de traduire malgré think=false (Ollama trop ancien ?) : traduction ralentie"
        );
    }
}

/// Modèle rechargé pendant une requête (`load_duration` > 1 s) : un
/// `num_ctx` différent du préchargement, ou un modèle sorti de la mémoire.
fn log_reload(d: Option<&Value>, model: &str) {
    let ns = js::prop(d, "load_duration")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if ns > 1e9 {
        eprintln!(
            "[commentaires] {model} rechargé pendant une traduction ({:.1} s)",
            ns / 1e9
        );
    }
}

/// `chatCompletion` : appel brut au LLM ; [`ServiceError`] si le serveur ne
/// répond pas correctement. Réponse vide ou mal formée : `''` (le lot sera retenté).
pub async fn chat_completion(
    system: &str,
    user: &str,
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    temperature: f64,
    json_mode: bool,
) -> Result<String, ServiceError> {
    chat_completion_for(system, user, cfg, o, temperature, json_mode, &[]).await
}

/// [`chat_completion`] d'un lot dont on connaît les lignes (`ids`, voir [`chat_body_for`]).
pub async fn chat_completion_for(
    system: &str,
    user: &str,
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    temperature: f64,
    json_mode: bool,
    ids: &[i64],
) -> Result<String, ServiceError> {
    let native = cfg.translate_mode == ServiceMode::Embedded;
    let raw = native && needs_raw_gemma(&cfg.translate_model);
    let url = chat_url(cfg);
    let timeout = translate_timeout(o);
    let mut body = chat_body_for(system, user, cfg, temperature, json_mode, ids);
    let signal = o.signal.as_ref();
    let minimax = cfg.translate_provider == TranslateProvider::Minimax;
    let online = minimax;
    let mut last = String::new();
    let mut attempt = 0;
    let mut throttled = 0;
    while attempt < 2 {
        attempt += 1;
        if minimax {
            minimax_turn(signal).await;
        }
        if is_aborted(signal) {
            return Err(ServiceError::new(
                "traduction interrompue",
                Service::Traduction,
            ));
        }
        count(o, |s| &s.requests);
        let started = std::time::Instant::now();
        let sent = send(
            post_json(&url, &body, &cfg.translate_api_key),
            timeout,
            signal,
        )
        .await;
        let res = match sent {
            Sent::Ok(r) => r,
            Sent::Failed(why) => {
                count(o, |s| &s.failed);
                if let Some(s) = &o.stats {
                    TranslateStats::add(&s.wall_ms, started.elapsed().as_millis() as u64);
                }
                last = format!(
                    "serveur de traduction injoignable ({}) : {why}",
                    cfg.translate_url
                );
                if is_aborted(signal) {
                    break;
                }
                // Échec silencieux jusqu'ici : un délai dépassé (300 s par
                // défaut) coûtait 5 min par lot sans aucune trace.
                eprintln!(
                    "[commentaires] requête de traduction échouée ({}, essai {}/2, délai {} s) : {why}",
                    cfg.translate_model,
                    attempt,
                    timeout.as_secs()
                );
                sleep(ms(o.retry_delay, 3000), signal).await;
                continue;
            }
        };
        let status = res.status().as_u16();
        if res.status().is_success() {
            let data = body_text(res, signal).await.and_then(|t| js_parse(&t));
            let d = data.as_ref();
            if let Some(s) = &o.stats {
                TranslateStats::add(&s.wall_ms, started.elapsed().as_millis() as u64);
                if native {
                    s.record_ollama(d);
                }
            }
            if minimax {
                let code = js::prop(js::prop(d, "base_resp"), "status_code");
                if js::truthy(code) {
                    let code = code.cloned().unwrap_or(Value::Null);
                    let msg_v = js::prop(js::prop(d, "base_resp"), "status_msg");
                    let msg = if js::truthy(msg_v) {
                        js::string_of(msg_v)
                    } else {
                        "erreur".into()
                    };
                    let n = code.as_f64();
                    last = if n == Some(1004.0) {
                        "API MiniMax : clé refusée (vérifier la clé dans les paramètres)".into()
                    } else if n == Some(1008.0) {
                        "API MiniMax : crédit épuisé".into()
                    } else if n == Some(2056.0) {
                        "API MiniMax : quota du forfait atteint (code 2056)".into()
                    } else {
                        format!("API MiniMax : {msg} (code {})", js_string(&code))
                    };
                    if is_throttle(minimax_code(d)) && throttled < THROTTLE_TRIES {
                        throttled += 1;
                        attempt -= 1;
                        sleep(ms(o.retry_delay, THROTTLE_WAIT_MS), signal).await;
                        continue;
                    }
                    break;
                }
            }
            if native {
                warn_if_thinking(d, &cfg.translate_model);
                log_reload(d, &cfg.translate_model);
            }
            if incomplete_response(d) {
                return Ok(String::new());
            }
            let content = if raw {
                js::prop(d, "response")
            } else if native {
                js::prop(js::prop(d, "message"), "content")
            } else {
                js::prop(
                    js::prop(js::prop(js::prop(d, "choices"), "0"), "message"),
                    "content",
                )
            };
            return Ok(match content {
                Some(Value::String(s)) => s.clone(),
                _ => String::new(),
            });
        }
        let text = body_text(res, signal).await;
        let code = if minimax {
            minimax_code(text.as_deref().and_then(js_parse).as_ref())
        } else {
            None
        };
        let detail = detail_of(text);
        count(o, |s| &s.failed);
        if let Some(s) = &o.stats {
            TranslateStats::add(&s.wall_ms, started.elapsed().as_millis() as u64);
        }
        if is_throttle(code) {
            last = format!(
                "API MiniMax : trop de requêtes par minute (code {})",
                code.unwrap_or_default()
            );
            if throttled == THROTTLE_TRIES {
                break;
            }
            throttled += 1;
            attempt -= 1;
            sleep(ms(o.retry_delay, THROTTLE_WAIT_MS), signal).await;
            continue;
        }
        if code == Some(2056) {
            last = "API MiniMax : quota du forfait atteint (code 2056)".into();
            break;
        }
        // Schéma de la réponse compacte refusé par cet Ollama : la requête
        // repart sans lui (la consigne du prompt reste), une fois pour toutes.
        if native
            && (status == 400 || status == 500)
            && body.contains("\"format\":{")
            && jsre!("format|schema|grammar", "i").is_match(&detail)
            && !SCHEMA_REFUSED.swap(true, Ordering::Relaxed)
        {
            eprintln!(
                "[commentaires] schéma de la réponse compacte refusé par Ollama (HTTP {status} — {detail}) : envoyé sans schéma désormais"
            );
            body = chat_body_for(system, user, cfg, temperature, json_mode, ids);
            attempt -= 1;
            continue;
        }
        let api = "API MiniMax";
        last = if online {
            match status {
                401 => format!("{api} : clé refusée (vérifier la clé dans les paramètres)"),
                429 => with_detail(
                    format!("{api} : quota ou crédit épuisé (HTTP 429)"),
                    &detail,
                ),
                _ => with_detail(format!("{api} : HTTP {status}"), &detail),
            }
        } else if status == 404 && jsre!("model", "i").is_match(&detail) {
            missing_model(cfg)
        } else {
            with_detail(format!("serveur de traduction : HTTP {status}"), &detail)
        };
        if status < 500 && status != 429 {
            break;
        }
        eprintln!("[commentaires] requête de traduction refusée (essai {attempt}/2) : {last}");
        sleep(
            ms(o.retry_delay, if status == 429 { 10_000 } else { 3000 }),
            signal,
        )
        .await;
    }
    Err(ServiceError::new(
        if last.is_empty() {
            "traduction impossible".to_string()
        } else {
            last
        },
        Service::Traduction,
    ))
}

/// Ligne traduite ; `untranslated` : traduction impossible, `fr` est l'anglais (jamais affiché).
#[derive(Debug, Clone, PartialEq)]
pub struct TranslatedLine {
    pub i: i64,
    pub fr: String,
    pub untranslated: bool,
}

struct Attempt {
    got: IndexMap<i64, String>,
    missing: usize,
    suspect: usize,
    /// Lignes renvoyées sous un numéro qui n'était pas demandé : réponse décalée.
    extra: usize,
}

async fn chat_attempt(
    system: &str,
    lines: &[TranslateLine],
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    temperature: f64,
) -> Result<Attempt, ServiceError> {
    let user = build_user_message(
        lines,
        context,
        &cfg.translate_model,
        o.roster.as_ref(),
        o.match_label.as_deref(),
    );
    let ids: Vec<i64> = lines.iter().map(|l| l.i).collect();
    let mut raw = parse_translation(
        &chat_completion_for(system, &user, cfg, o, temperature, true, &ids).await?,
    );
    // Ligne seule renvoyée sous un autre id : c'est bien elle.
    if lines.len() == 1 && raw.len() == 1 && !raw.contains_key(&lines[0].i) {
        let fr = raw.pop().map(|(_, v)| v).unwrap_or_default();
        raw.insert(lines[0].i, fr);
    }
    let mut got = IndexMap::new();
    let mut suspect = 0;
    for l in lines {
        let Some(raw_fr) = raw.get(&l.i) else {
            continue;
        };
        let fr = french_commentary(&l.en, raw_fr);
        if !valid_translation(&l.en, Some(&fr)) {
            continue;
        }
        if !consistent_translation(&l.en, &fr, o.roster.as_ref()) {
            suspect += 1;
        }
        got.insert(l.i, fr);
    }
    let extra = raw
        .keys()
        .filter(|i| !lines.iter().any(|l| l.i == **i))
        .count();
    Ok(Attempt {
        missing: lines.len() - got.len() + extra,
        got,
        suspect,
        extra,
    })
}

async fn plain_attempt(
    line: &TranslateLine,
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    temperature: f64,
) -> Result<Option<String>, ServiceError> {
    plain_attempt_note(line, context, cfg, o, temperature, None).await
}

/// [`plain_attempt`] avec une consigne en plus (`note`), placée avant la ligne.
async fn plain_attempt_note(
    line: &TranslateLine,
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    temperature: f64,
    note: Option<&str>,
) -> Result<Option<String>, ServiceError> {
    let mut user = build_plain_message(
        &line.en,
        context,
        &cfg.translate_model,
        o.roster.as_ref(),
        o.match_label.as_deref(),
    );
    if let Some(n) = note {
        user = format!("{n}\n\n{user}");
        count(o, |s| &s.repairs);
    } else {
        count(o, |s| &s.plain);
    }
    let fr = parse_plain_translation(
        &chat_completion(plain_translate_prompt(), &user, cfg, o, temperature, false).await?,
    );
    let fr = french_commentary(&line.en, &fr);
    Ok(valid_translation(&line.en, Some(&fr)).then_some(fr))
}

fn doubtful(r: &Attempt, n: usize) -> bool {
    r.missing > 0 || r.suspect >= 2usize.max(n.div_ceil(4))
}

fn badness(r: &Attempt) -> usize {
    r.missing * 2 + r.suspect
}

/// `translateBatch` : traduit un lot (moteur `Chat` : lot contrôlé, nouvel
/// essai, moitiés, ligne seule en texte brut, puis l'anglais marqué ; moteur
/// `Mt` : [`translate_batch_mt`]). `context` : lignes précédentes, pour le sens.
pub async fn translate_batch(
    lines: &[TranslateLine],
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) -> Result<Vec<TranslatedLine>, ServiceError> {
    if cfg.translate_engine == TranslateEngine::Mt {
        return translate_batch_mt(lines, context, cfg, o).await;
    }
    if let (Some(prev), [line]) = (o.previous.as_deref(), lines) {
        if let Some(l) = redo_line(line, prev, context, cfg, o).await? {
            return Ok(vec![l]);
        }
    }
    let system = batch_system_prompt(cfg);
    let mut out = translate_chat(&system, lines, context, cfg, o).await?;
    repair_lines(lines, &mut out, context, cfg, o).await;
    // Dernière barrière, y compris si le service de réparation est en panne.
    // Une ligne douteuse reste récupérable à la seconde passe. Elle ne doit
    // ni passer dans le doublage ni remplacer une traduction signalée.
    for (line, result) in lines.iter().zip(&mut out) {
        if !result.untranslated && !publishable(&line.en, &result.fr, o) {
            result.untranslated = true;
            result.fr = line.en.clone();
        }
    }
    Ok(out)
}

/// « Retraduire ce passage » : la ligne seule, en texte brut, avec la
/// traduction signalée comme mauvaise. Deux essais (le second plus libre) ;
/// `None` si le modèle rend encore la même phrase ou une réponse invalide.
async fn redo_line(
    line: &TranslateLine,
    previous: &str,
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) -> Result<Option<TranslatedLine>, ServiceError> {
    let note = format!(
        "Un spectateur a signalé que cette traduction de la ligne est mauvaise : « {previous} ». Relis l'anglais et le contexte, puis propose une autre traduction, juste et naturelle, différente de celle-ci."
    );
    for temperature in [0.3, 0.7] {
        let fr = plain_attempt_note(line, context, cfg, o, temperature, Some(&note)).await?;
        if let Some(fr) = fr.filter(|f| publishable(&line.en, f, o)) {
            return Ok(Some(TranslatedLine {
                i: line.i,
                fr,
                untranslated: false,
            }));
        }
    }
    Ok(None)
}

/// Consigne ajoutée pour reprendre une ligne mal traduite.
const REPAIR_NOTE: &str = "Attention : la traduction précédente de cette ligne était fautive. Reprends l'action en français oral et concis. Garde chaque joueur, le score dans le même ordre, les minutes et les secondes. Conserve chaque statistique avec son chiffre et son unité. Recopie exactement les noms propres (Green, White, Smart…) et garde le jargon du basket d'usage en France (pick-and-roll, close-out, step-back, dunk, lay-up…). Aucun autre mot anglais ni symbole parasite.";

/// Même contrôle pour tous les moteurs, leurs reprises et les signalements.
/// Contrôler une phrase MT entière avant de répartir les mots sur les lignes.
pub(crate) fn faithful(en: &str, fr: &str, roster: Option<&RosterIndex>) -> bool {
    let names = roster.map(|r| roster_names_in(en, r)).unwrap_or_default();
    has_players(fr, &names) && facts_kept(en, fr, &names)
}

/// Le banc compte les omissions de noms dans une colonne distincte.
/// Il a tout de même besoin de l'effectif pour rattacher une stat au joueur.
pub(crate) fn facts_kept(en: &str, fr: &str, names: &[String]) -> bool {
    english_leftovers(fr).is_empty()
        && commentary_facts::kept(en, fr, names)
        && !(fold(en) == fold(fr)
            && jsre!(r"\b(?:scores|misses|shoots|throws|gets|rebound|foul|timeout|steal|blocked|clock|yes|no|makes|drives|points? left|what a play)\b", "i").is_match(en))
}

/// Sur une demande manuelle, la proposition doit aussi différer de la précédente.
fn publishable(en: &str, fr: &str, o: &TranslateContext) -> bool {
    faithful(en, fr, o.roster.as_ref()) && o.previous.as_deref().is_none_or(|p| fold(fr) != fold(p))
}

/// Reprend une à une, avec une consigne stricte, les lignes non traduites ou
/// restées en partie en anglais : par le modèle de secours s'il est réglé
/// (`repair_model`), sinon par le modèle principal. Une reprise n'est gardée
/// que si elle est meilleure ; une erreur de service laisse la ligne telle quelle.
async fn repair_lines(
    lines: &[TranslateLine],
    out: &mut [TranslatedLine],
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) {
    let en_of = |i: i64| {
        lines
            .iter()
            .find(|l| l.i == i)
            .map_or("", |l| l.en.as_str())
    };
    let todo: Vec<usize> = (0..out.len())
        .filter(|k| out[*k].untranslated || !publishable(en_of(out[*k].i), &out[*k].fr, o))
        .collect();
    if todo.is_empty() {
        return;
    }
    let mut rcfg = cfg.clone();
    if let Some(m) = cfg.repair_model.as_deref().filter(|m| !m.is_empty()) {
        rcfg.translate_model = m.to_string();
    }
    let rcfg = &rcfg;
    // Le lot rend sa place : chaque reprise en prend une (R18).
    o.release_held();
    let tries: Vec<_> = todo
        .iter()
        .copied()
        .map(|k| {
            let position = lines.iter().position(|l| l.i == out[k].i);
            async move {
                let position = position?;
                let line = &lines[position];
                // Le contexte d'une reprise commence juste avant la ligne
                // visée et non avant le lot, parfois bien plus tôt.
                let mut preceding: Vec<_> = context
                    .iter()
                    .chain(lines[..position].iter().map(|l| &l.en))
                    .rev()
                    .take(rcfg.context_lines())
                    .cloned()
                    .collect();
                preceding.reverse();
                let _slot = o.slot().await;
                plain_attempt_note(line, &preceding, rcfg, o, 0.0, Some(REPAIR_NOTE))
                    .await
                    .ok()
                    .flatten()
            }
        })
        .collect();
    // Ollama ne sert que quelques requêtes à la fois et ce lot occupe déjà une
    // de ses places : les reprises passent l'une après l'autre. Lancées toutes
    // ensemble, elles attendaient chez Ollama et cette attente comptait dans
    // le délai de chaque requête (faux « serveur injoignable »). Une API en
    // ligne les prend toutes en même temps.
    let at_once = if cfg.translate_provider == TranslateProvider::Ollama && o.slots.is_none() {
        1
    } else {
        todo.len()
    };
    let fixed: Vec<Option<String>> = futures_util::stream::iter(tries)
        .buffered(at_once)
        .collect()
        .await;
    let mut n = 0;
    for (&k, fr) in todo.iter().zip(fixed) {
        let Some(fr) = fr else { continue };
        let before = &out[k];
        let en = en_of(before.i);
        if publishable(en, &fr, o) {
            out[k] = TranslatedLine {
                i: before.i,
                fr,
                untranslated: false,
            };
            n += 1;
        }
    }
    println!(
        "[commentaires] {n}/{} ligne(s) douteuse(s) reprise(s) par {}",
        todo.len(),
        rcfg.translate_model
    );
}

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Un lot dont le reste est sain (numéros respectés, lignes cohérentes) mais
/// où quelques lignes manquent ou sont refusées : on garde les lignes bonnes
/// et on ne redemande que les manquantes, au lieu de refaire traduire tout le
/// lot puis ses moitiés (deux à quatre fois le travail pour une seule ligne).
/// `None` : le cas ne s'applique pas (lot complet, décalé, douteux ou vide).
async fn translate_missing(
    system: &str,
    lines: &[TranslateLine],
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    r: &Attempt,
) -> Result<Option<Vec<TranslatedLine>>, ServiceError> {
    let n = lines.len();
    let healthy = r.extra == 0 && r.suspect < 2usize.max(n.div_ceil(4));
    if n < 2 || r.missing == 0 || r.got.is_empty() || !healthy {
        return Ok(None);
    }
    let todo: Vec<TranslateLine> = lines
        .iter()
        .filter(|l| !r.got.contains_key(&l.i))
        .cloned()
        .collect();
    // Contexte : ce qui se dit juste avant la première ligne manquante.
    let first = lines
        .iter()
        .position(|l| !r.got.contains_key(&l.i))
        .unwrap_or(0);
    let mut ctx: Vec<String> = context.to_vec();
    ctx.extend(lines[..first].iter().map(|l| l.en.clone()));
    let ctx = ctx[ctx.len().saturating_sub(CONTEXT_LINES)..].to_vec();
    count(o, |s| &s.targeted_retries);
    let mut redone: IndexMap<i64, TranslatedLine> = translate_chat(system, &todo, &ctx, cfg, o)
        .await?
        .into_iter()
        .map(|l| (l.i, l))
        .collect();
    Ok(Some(
        lines
            .iter()
            .map(|l| match r.got.get(&l.i) {
                Some(fr) => TranslatedLine {
                    i: l.i,
                    fr: fr.clone(),
                    untranslated: false,
                },
                None => redone.swap_remove(&l.i).unwrap_or(TranslatedLine {
                    i: l.i,
                    fr: l.en.clone(),
                    untranslated: true,
                }),
            })
            .collect(),
    ))
}

fn translate_chat<'a>(
    system: &'a str,
    lines: &'a [TranslateLine],
    context: &'a [String],
    cfg: &'a CommentaryConfig,
    o: &'a TranslateContext,
) -> BoxFut<'a, Result<Vec<TranslatedLine>, ServiceError>> {
    Box::pin(async move {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let mut best = chat_attempt(system, lines, context, cfg, o, 0.2).await?;
        if let Some(out) = translate_missing(system, lines, context, cfg, o, &best).await? {
            return Ok(out);
        }
        if doubtful(&best, lines.len()) {
            count(o, |s| &s.whole_retries);
            let again = chat_attempt(system, lines, context, cfg, o, 0.0).await?;
            if badness(&again) < badness(&best) {
                best = again;
            }
            if let Some(out) = translate_missing(system, lines, context, cfg, o, &best).await? {
                return Ok(out);
            }
        }
        if doubtful(&best, lines.len()) && lines.len() > 1 {
            count(o, |s| &s.splits);
            let mid = lines.len().div_ceil(2);
            let (head, tail) = lines.split_at(mid);
            let mut a = translate_chat(system, head, context, cfg, o).await?;
            let mut ctx: Vec<String> = context.to_vec();
            ctx.extend(head.iter().map(|l| l.en.clone()));
            let ctx = ctx[ctx.len().saturating_sub(CONTEXT_LINES)..].to_vec();
            let b = translate_chat(system, tail, &ctx, cfg, o).await?;
            a.extend(b);
            return Ok(a);
        }
        if lines.len() == 1 && !best.got.contains_key(&lines[0].i) {
            let l = &lines[0];
            let fr = match plain_attempt(l, context, cfg, o, 0.2).await? {
                Some(f) => Some(f),
                None => plain_attempt(l, context, cfg, o, 0.0).await?,
            };
            if let Some(fr) = fr.filter(|f| !f.is_empty()) {
                return Ok(vec![TranslatedLine {
                    i: l.i,
                    fr,
                    untranslated: false,
                }]);
            }
        }
        Ok(lines
            .iter()
            .map(|l| match best.got.get(&l.i).filter(|f| !f.is_empty()) {
                Some(fr) => TranslatedLine {
                    i: l.i,
                    fr: fr.clone(),
                    untranslated: false,
                },
                None => TranslatedLine {
                    i: l.i,
                    fr: l.en.clone(),
                    untranslated: true,
                },
            })
            .collect())
    })
}

// ---------------------------------------------------------------- modèle de traduction pur (MiLMMT)

/// Gabarit officiel de MiLMMT-46 : complétion brute, sans chat.
pub fn mt_prompt(en: &str) -> String {
    format!("Translate this from English to French:\nEnglish: {en}\nFrench:")
}

/// Hunyuan-MT (Tencent) : modèle de traduction pur, piloté comme MiLMMT
/// (phrase par phrase, complétion brute).
pub fn is_hunyuan_mt(model: &str) -> bool {
    jsre!(r"hunyuan-mt|hy-mt", "i").is_match(model)
}

/// Gabarit officiel de Hunyuan-MT (paires sans chinois), avec ses jetons de
/// conversation (`<|startoftext|>` … `<|extra_0|>`), en complétion brute.
pub fn hunyuan_mt_prompt(en: &str) -> String {
    format!(
        "<|startoftext|>Translate the following segment into French, without additional explanation.\n\n{en}<|extra_0|>"
    )
}

/// Hy-MT3 (Tencent, novembre 2026), successeur de Hunyuan-MT : même gabarit
/// de conversation (`<|startoftext|>` … `<|extra_0|>`, vérifié sur le
/// `chat_template.jinja` du modèle et le gabarit qu'Ollama tire du GGUF),
/// mais consigne et réglages d'inférence propres (fiche du modèle).
pub fn is_hy_mt3(model: &str) -> bool {
    jsre!(r"hy-?mt3", "i").is_match(model)
}

/// Hy-MT3 n'utilise pas le prompt système du mode chat. Combiner les
/// gabarits « Background Information » et « Terminology » de Tencent.
#[derive(Clone, Copy, Default)]
struct MtHints<'a> {
    seed: Option<u32>,
    game: Option<&'a str>,
    preceding: Option<&'a str>,
    retry: bool,
}

fn hy_mt3_prompt(en: &str, names: &[String], hints: MtHints<'_>) -> String {
    let mut body =
        String::from("<|startoftext|>[Background Information]\nLive NBA basketball commentary");
    if let Some(game) = hints.game {
        body.push_str(&format!(" ({game})"));
    }
    body.push_str(". Use concise, idiomatic spoken French as on French sports TV. Convey the basketball action, keep names, scores and stats exact. Do not invent details.\n");
    if let Some(prev) = hints.preceding {
        body.push_str(&format!(
            "Previous words for context only, do not translate or repeat: {prev}\n"
        ));
    }
    let terms = basketball_terms(en);
    if !names.is_empty() || !terms.is_empty() {
        body.push_str("Reference the following translations:\n");
        for n in names {
            body.push_str(&format!("{n} translates to {n}\n"));
        }
        for (src, fr) in terms {
            body.push_str(&format!("{src} translates to {fr}\n"));
        }
    }
    if hints.retry {
        body.push_str("Rephrase in natural French basketball language. Preserve each player's name and action. Keep the score in the same order and each number in digits with its original statistic or unit of time. Translate the source only.\n");
    }
    format!("{body}\nPlease translate the following text into French, taking the provided background information into consideration. Output only the translation.\n\n[Source Text]\n\n{en}<|extra_0|>")
}

/// Joueurs cités dans une phrase (orthographe de l'effectif), huit au plus.
fn names_for(en: &str, roster: Option<&RosterIndex>) -> Vec<String> {
    let Some(r) = roster else { return Vec::new() };
    let mut out = super::roster_names::roster_names_in(en, r);
    out.truncate(8);
    out
}

/// Racine Ollama (`…/v1` retiré).
pub fn ollama_base(url: &str) -> String {
    url.strip_suffix("/v1").unwrap_or(url).to_string()
}

/// Corps exact (JSON) de la requête de [`mt_complete`]. `names` : joueurs
/// cités dans la phrase (Hy-MT3 seulement, gabarit « Terminology »).
pub fn mt_body(en: &str, cfg: &CommentaryConfig, names: &[String]) -> String {
    mt_body_for(en, cfg, names, MtHints::default())
}

fn mt_body_for(en: &str, cfg: &CommentaryConfig, names: &[String], hints: MtHints<'_>) -> String {
    let source = english_commentary(en, names);
    let en = source.as_ref();
    let predict = (40 + js::utf16_len(en) * 2).min(512);
    let model = &cfg.translate_model;
    if is_hy_mt3(model) {
        // Réglages conseillés par Tencent pour les modèles 1.8B et 7B
        // (température 0,7, top_p 0,6, top_k 20, pénalité de répétition 1,05).
        let mut body = json!({
            "model": model,
            "prompt": hy_mt3_prompt(en, names, hints),
            "raw": true,
            "stream": false,
            "keep_alive": "10m",
            "options": {
                "temperature": 0.7, "top_p": 0.6, "top_k": 20, "repeat_penalty": 1.05,
                "num_predict": predict, "stop": ["\n", "<|eos|>"],
            },
        });
        if let Some(seed) = hints.seed {
            body["options"]["seed"] = json!(seed);
        }
        return body.to_string();
    }
    let hunyuan = is_hunyuan_mt(model);
    let prompt = if hunyuan {
        hunyuan_mt_prompt(en)
    } else {
        mt_prompt(en)
    };
    let stop = if hunyuan {
        json!(["\n", "<|eos|>"])
    } else {
        json!(["\n"])
    };
    json!({
        "model": model,
        "prompt": prompt,
        "raw": true,
        "stream": false,
        "keep_alive": "10m",
        "options": { "temperature": 0, "top_k": 1, "num_predict": predict, "stop": stop },
    })
    .to_string()
}

/// Même une phrase grammaticalement correcte peut être une sortie coupée
/// à la limite du modèle. Certains serveurs omettent ces champs.
fn incomplete_response(data: Option<&Value>) -> bool {
    let Some(data) = data else { return true };
    data.get("done").and_then(Value::as_bool) == Some(false)
        || data.get("done_reason").and_then(Value::as_str) == Some("length")
        || matches!(
            data.pointer("/choices/0/finish_reason")
                .and_then(Value::as_str),
            Some("length" | "content_filter")
        )
}

/// `mtComplete` : une traduction en complétion brute (`/api/generate`, `raw`), arrêt au saut de ligne.
async fn mt_complete(
    en: &str,
    cfg: &CommentaryConfig,
    o: &TranslateContext,
    hints: MtHints<'_>,
) -> Result<String, ServiceError> {
    let _slot = o.slot().await;
    let url = format!("{}/api/generate", ollama_base(&cfg.translate_url));
    let timeout = translate_timeout(o);
    let names = if is_hy_mt3(&cfg.translate_model) {
        names_for(en, o.roster.as_ref())
    } else {
        Vec::new()
    };
    let body = mt_body_for(en, cfg, &names, hints);
    let signal = o.signal.as_ref();
    let mut last = String::new();
    for _attempt in 0..2 {
        if is_aborted(signal) {
            return Err(ServiceError::new(
                "traduction interrompue",
                Service::Traduction,
            ));
        }
        count(o, |s| &s.requests);
        let started = std::time::Instant::now();
        let sent = send(
            post_json(&url, &body, &cfg.translate_api_key),
            timeout,
            signal,
        )
        .await;
        let res = match sent {
            Sent::Ok(r) => r,
            Sent::Failed(why) => {
                count(o, |s| &s.failed);
                if let Some(s) = &o.stats {
                    TranslateStats::add(&s.wall_ms, started.elapsed().as_millis() as u64);
                }
                last = format!(
                    "serveur de traduction injoignable ({}) : {why}",
                    cfg.translate_url
                );
                if is_aborted(signal) {
                    break;
                }
                sleep(ms(o.retry_delay, 3000), signal).await;
                continue;
            }
        };
        let status = res.status().as_u16();
        if res.status().is_success() {
            let data = body_text(res, signal).await.and_then(|t| js_parse(&t));
            // Bilan du travail (et banc d'essai) : débit du modèle, comme en mode chat.
            if let Some(s) = &o.stats {
                s.record_ollama(data.as_ref());
                TranslateStats::add(&s.wall_ms, started.elapsed().as_millis() as u64);
            }
            if incomplete_response(data.as_ref()) {
                return Ok(String::new());
            }
            return Ok(match js::prop(data.as_ref(), "response") {
                Some(Value::String(s)) => squash(&french_commentary(en, s)),
                _ => String::new(),
            });
        }
        let detail = detail_of(body_text(res, signal).await);
        last = if status == 404 && jsre!("model", "i").is_match(&detail) {
            missing_model(cfg)
        } else {
            with_detail(format!("serveur de traduction : HTTP {status}"), &detail)
        };
        if status < 500 {
            break;
        }
        sleep(ms(o.retry_delay, 3000), signal).await;
    }
    Err(ServiceError::new(
        if last.is_empty() {
            "traduction impossible".to_string()
        } else {
            last
        },
        Service::Traduction,
    ))
}

/// `groupSentences` : sous-titres consécutifs regroupés en phrases
/// (ponctuation finale, 4 lignes ou 300 caractères au plus).
pub fn group_sentences(lines: &[TranslateLine]) -> Vec<Vec<TranslateLine>> {
    group_runs(lines, &[])
}

pub(super) fn sentence_end(text: &str) -> bool {
    let text = js::trim(text);
    jsre!(r#"[.!?…]["»”')\]]*$"#).is_match(text)
        && !jsre!(r"\b(?:jr|sr|mr|mrs|ms|dr|st|vs)\.$", "i").is_match(text)
        && !jsre!(r"(?:^|\s)(?:\p{Lu}\.){1,3}$").is_match(text)
}

fn group_runs(lines: &[TranslateLine], breaks: &[i64]) -> Vec<Vec<TranslateLine>> {
    let mut groups = Vec::new();
    let mut cur: Vec<TranslateLine> = Vec::new();
    let mut len = 0;
    for (index, l) in lines.iter().enumerate() {
        if !cur.is_empty() && breaks.contains(&l.i) {
            groups.push(std::mem::take(&mut cur));
            len = 0;
        }
        cur.push(l.clone());
        len += js::utf16_len(&l.en) + 1;
        // À la limite des quatre lignes, laisser le modèle voir le nom
        // ou l'infinitif qui suit. Ne jamais ignorer une rupture de voix.
        let continuation = cur.len() == 4
            && jsre!(
                r"\b(?:to|the|into|for|a|an|of|by|with|his|her|their)\s*$",
                "i"
            )
            .is_match(&l.en)
            && lines.get(index + 1).is_some_and(|next| {
                !breaks.contains(&next.i)
                    && len + js::utf16_len(&next.en) <= 300
                    && next.en.trim_start().starts_with(char::is_lowercase)
            });
        if sentence_end(&l.en) || (cur.len() >= 4 && !continuation) || len >= 300 {
            groups.push(std::mem::take(&mut cur));
            len = 0;
        }
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    groups
}

/// `splitProportional` : répartit une traduction sur `weights.len()`
/// sous-titres au prorata des longueurs anglaises, entre deux mots (de
/// préférence après une ponctuation) ; `None` si trop peu de mots.
pub fn split_proportional(fr: &str, weights: &[f64]) -> Option<Vec<String>> {
    let n = weights.len();
    if n == 0 {
        return None;
    }
    if n == 1 {
        return Some(vec![fr.to_string()]);
    }
    let raw: Vec<&str> = jsre!(r"\s+").split(fr).filter(|w| !w.is_empty()).collect();
    if raw.len() < n * 2 {
        return None;
    }
    // Garder ensemble la ponctuation française séparée par une espace,
    // les unités et les deux moitiés d'un score ou d'un bilan aux tirs.
    // Si la phrase ne permet pas une coupe propre, reprendre ligne par ligne.
    let mut words: Vec<String> = Vec::new();
    for (i, &word) in raw.iter().enumerate() {
        let num = |k: usize| {
            raw.get(k)
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        };
        let separator = |s: &str| matches!(s, "sur" | "à" | "contre" | "-" | "–" | "/");
        // La ponctuation de « St. Louis » et « P.J. Washington » ne
        // termine pas une phrase. Même règle pour le suffixe « Jr. ».
        let name = i > 0
            && ((jsre!(r"^(?:(?:\p{Lu}\.){1,4}|(?:St|Ste|Dr|Mr|Mme|Mlle)\.)$")
                .is_match(raw[i - 1])
                && word.starts_with(char::is_uppercase))
                || (raw[i - 1].starts_with(char::is_uppercase)
                    && jsre!(r"^(?:Jr|Sr)\.[,;:]?$").is_match(word)));
        let glue = name
            || jsre!(r"^[?!…:;,.%»)\]]+$").is_match(word)
            || (i > 0
                && num(i - 1)
                && (jsre!(
                    r"^(?:secondes?|minutes?|points?|rebonds?|passes?|fautes?|tirs?|lancers?)\b",
                    "i"
                )
                .is_match(word)
                    || (separator(word) && num(i + 1))))
            || (i > 1 && num(i - 2) && separator(raw[i - 1]) && num(i));
        if let Some(last) = words.last_mut().filter(|_| glue) {
            last.push(' ');
            last.push_str(word);
        } else {
            words.push(word.to_owned());
        }
    }
    if words.len() < n {
        return None;
    }
    let total: f64 = weights.iter().map(|w| js::max(1.0, *w)).sum();
    if !total.is_finite() {
        return None;
    }
    let mut ends = Vec::with_capacity(words.len() + 1);
    ends.push(0.0);
    let mut pos = 0.0;
    for w in &words {
        pos += js::utf16_len(w) as f64 + 1.0;
        ends.push(pos);
    }
    let m = words.len();
    let mut penalty = vec![0.0; m];
    let counting = words
        .iter()
        .any(|w| w.eq_ignore_ascii_case("un") || w.eq_ignore_ascii_case("une"))
        && commentary_facts::counting(fr);
    for (i, pair) in words.windows(2).enumerate() {
        let w = &pair[0];
        if jsre!(r"[,;:.!?…]$").is_match(w) {
            penalty[i] = -12.0;
        } else if counting {
            continue;
        } else if jsre!(r"^(?:pour|à|de|du|des|au|aux|le|la|les|un|une|dans|sur|avec|vers|et|mais|en|son|sa|ses|leur|leurs|qui|que|ce|cet|cette|ces|numéro|«)$", "i").is_match(w)
            || (jsre!(r"^(?:(?:qu|d|l)['’])?\p{Lu}[\p{L}'’-]+$").is_match(w) && pair[1].starts_with(char::is_uppercase))
            || jsre!(r"(?:^| )(?:rebonds? (?:offensifs?|défensifs?)|lancers? francs?|passes? décisives?|fautes? (?:personnelles?|flagrantes?|techniques?|offensives?|défensives?)|temps morts?)\b", "i")
                .is_match(&format!("{} {}", w, pair[1]))
        {
            penalty[i] = 18.0;
        }
    }
    // Optimiser les coupes ensemble. Une première virgule un peu éloignée
    // peut permettre de garder la seconde et éviter une ligne « commet sa ».
    // prev[j] = meilleur coût pour les j premiers groupes de mots. On
    // privilégie la longueur de chaque réplique, puis la position cumulée.
    // group_runs borne la recherche à cinq lignes de commentaire.
    let mut prev = vec![f64::INFINITY; m + 1];
    prev[0] = 0.0;
    let mut cuts = Vec::with_capacity(n);
    let mut acc = 0.0;
    for (k, &w) in weights.iter().enumerate() {
        let target = js::max(1.0, w) / total * pos;
        acc += target;
        let mut costs = vec![f64::INFINITY; m + 1];
        let mut starts = vec![0; m + 1];
        let first = if k + 1 == n { m } else { k + 1 };
        for end in first..=(m - (n - k - 1)) {
            // Un mot isolé est normal sur un appel bref, moins sur une
            // longue réplique source. Un score groupé reste une unité.
            let short = w >= 8.0
                && !words[end - 1]
                    .split_whitespace()
                    .skip(1)
                    .any(|s| s.chars().any(char::is_alphanumeric));
            let count = if k == 0 { 1 } else { end };
            for start in k..count {
                let length = ends[end] - ends[start];
                let isolated = if short && start + 1 == end { 6.0 } else { 0.0 };
                let cost = prev[start] + (length - target).abs() + isolated;
                if cost < costs[end] {
                    costs[end] = cost;
                    starts[end] = start;
                }
            }
            costs[end] += 0.25 * (ends[end] - acc).abs() + penalty[end - 1];
        }
        cuts.push(starts);
        prev = costs;
    }
    let mut out = Vec::with_capacity(n);
    let mut end = m;
    for starts in cuts.iter().rev() {
        let start = starts[end];
        out.push(words[start..end].join(" "));
        end = start;
    }
    out.reverse();
    Some(out)
}

/// Deux lots peuvent rencontrer la même phrase dans le même contexte. Un seul
/// interroge le modèle. Une erreur ou une annulation laisse la cellule vide.
#[derive(Default)]
pub struct MtCache(Mutex<std::collections::HashMap<MtKey, MtEntry>>);

type MtKey = (String, Option<String>);
type MtEntry = Arc<tokio::sync::OnceCell<String>>;

async fn translate_cached(
    en: &str,
    preceding: Option<&str>,
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) -> Result<Option<String>, ServiceError> {
    let preceding =
        preceding.filter(|p| is_hy_mt3(&cfg.translate_model) && !p.is_empty() && *p != en);
    if let Some(fr) = preceding.and_then(|prev| shot_reaction(en, prev)) {
        if o.previous.is_none() {
            return Ok(Some(fr.to_owned()));
        }
    }
    let Some(cache) = o.mt_cache.as_ref().filter(|_| o.previous.is_none()) else {
        return mt_translate_one(en, preceding, cfg, o).await;
    };
    let cell = {
        let mut entries = cache.0.lock().unwrap_or_else(|e| e.into_inner());
        entries
            .entry((en.to_owned(), preceding.map(str::to_owned)))
            .or_default()
            .clone()
    };
    let mut reused = true;
    let result = cell
        .get_or_try_init(|| async {
            reused = false;
            match mt_translate_one(en, preceding, cfg, o).await {
                Ok(Some(fr)) => Ok(fr),
                other => Err(other),
            }
        })
        .await;
    match result {
        Ok(fr) => {
            if reused {
                count(o, |s| &s.mt_hits);
            }
            Ok(Some(fr.clone()))
        }
        Err(other) => other,
    }
}

/// Ne décider que pour une tentative isolée et explicite. « Makes the
/// first and misses the second » contient les deux résultats légitimes.
fn shot_reversed(en: &str, fr: &str) -> bool {
    if jsre!(r"\b(?:and|but|after|before|while|if|never|not|doesn.t|didn.t|then|up for|would|could)\b|[,;]")
        .is_match(en)
        || commentary_meaning::sentence_break(en)
        // « Il réussit le double pas » n'est pas une négation.
        || jsre!(r"\b(?:jamais|pas|sans|ni|mais|avant|après|aucune?)\b")
            .is_match(&jsre!(r"\bdouble[ -]pas\b").replace_all(fr, "lay-up"))
    {
        return false;
    }
    // « Puts up a three » décrit le départ du tir. Un éventuel résultat
    // arrive souvent dans la réplique suivante. Exiger une tentative
    // isolée et ne pas rejeter « pour tenter de marquer ».
    if jsre!(r"\b(?:puts up|attempts|tries|shoots) (?:a|the|another) (?:three(?:[ -]pointer)?|three[ -]point shot|jumper|lay[ -]?up|free throw)(?: (?:at the buzzer|from (?:deep|downtown|the corner)))?[!.…]*$")
        .is_match(en)
        && jsre!(r"\b(?:rate|manque|marque|réussit|inscrit|convertit|enfile|plante|rentre|marqué|raté|réussi|manqué|converti)(?:[^\p{L}]|$)").is_match(fr)
    {
        return true;
    }
    let miss = if let Some(c) = jsre!(r"\b(misses|missed|makes|made|hits|knocks down|drains|sinks)\s+(?:[\p{L}0-9’-]+\s+){0,6}(?:free throws?|shots?|jumpers?|lay[- ]?ups?|three(?:-pointers?)?|dunks?)\b").captures(en) {
        if jsre!(r"\bno\b").is_match(en) {
            return false;
        }
        matches!(&c[1], "missed" | "misses")
    } else if let Some(c) = jsre!(r"\b(?:free throws?|shot|jumper|lay[- ]?up|three(?:-pointer)?|dunk) (?:is|are|was|were) (no good|good)\b").captures(en) {
        &c[1] == "no good"
    } else {
        return false;
    };
    let scored =
        jsre!(r"\b(?:marque|réussit|convertit|inscrit|rentre|marqué|réussi|converti|est bon|sont bons)s?(?:[^\p{L}]|$)")
            .is_match(fr);
    let missed = jsre!(r"\b(?:rate|manque|loupe|raté|manqué|loupé|est trop court)s?(?:[^\p{L}]|$)")
        .is_match(fr);
    scored != missed && miss == scored
}

/// Une mauvaise traduction ne se détecte pas par le français seul.
fn literal_basket(en: &str, fr: &str) -> bool {
    let source = en.to_ascii_lowercase();
    let target = fr.to_lowercase();
    shot_reversed(&source, &target)
        || commentary_meaning::contradicted(&source, &target)
        || (super::basket_jargon::jersey_action(&source).is_some()
            && !jsre!(r"\b(?:meters?|metres?|feet|foot|yards?)\b").is_match(&source)
            && jsre!(r"\b[0-9]{1,2}\s*(?:m|mètres?|pieds?|yards?)\b").is_match(&target))
        || (jsre!(r"\bgoal[ -]?tend(?:ing|ed|s)?\b").is_match(&source)
            && !jsre!(r"\b(?:hockey|goalie|goalkeeper|soccer)\b").is_match(&source)
            && jsre!(r"\b(?:gardien(?:ne)?(?: de but)?|but refusé|hors-jeu)(?:[^\p{L}]|$)").is_match(&target))
        || (jsre!(r"\b(?:the book|score[ -]?book|at the table)\b").is_match(&source)
            && !jsre!(r"\bcards?\b").is_match(&source)
            && jsre!(r"\bcarton (?:jaune|rouge)\b").is_match(&target))
        || (jsre!(r"\b(?:down|into|through|in) the lane\b").is_match(&source)
            && jsre!(
                r"\b(?:la (?:voie|file|piste|route|raie|lane)|le couloir|le long de la ligne)\b"
            )
            .is_match(&target))
        || (source.contains("buy a bucket") && target.contains("achet"))
        || (jsre!(r"\bknocks down (a|the|another) (three|triple)\b").is_match(&source)
            && jsre!(r"(?:à terre|renverse|fait tomber|abat)\b").is_match(&target))
        || (source.contains("picks his pocket") && target.contains("poche"))
        || (jsre!(r"\bbuckets?\b").is_match(&source)
            && !jsre!(r"\bbuckets? of\b").is_match(&source)
            && jsre!(r"\bseaux?\b").is_match(&target))
        || (source.contains("the paint") && target.contains("peinture"))
        || (source.contains("turnover")
            && jsre!(r"\b(renversements?|chiffre d.affaires)\b").is_match(&target))
        || (super::basket_jargon::shot_clock_violation(&source)
            && !jsre!(r"\b(?:chrono\w*|horloge|temps|secondes?|24|14|délai|retard)\b").is_match(&target))
        || (jsre!(r"\bthree[- ]ball\b").is_match(&source) && target.contains("trois balles"))
        || (source.contains("off the glass") && target.contains("vitre"))
        || (source.contains("run")
            && commentary_facts::scoring_runs(&source).next().is_some()
            && jsre!(r"\b(?:victoires?|défaites?)\b").is_match(&target)
            && !jsre!(r"\b(?:wins?|losses|record)\b").is_match(&source))
        || (jsre!(r"\bfrom the (?:field|floor)\b").is_match(&source)
            && !jsre!(r"\b(?:from (?:three|3)|(?:three|3)[ -]point\w*|3pt|deep|downtown|arc|triple|threes|outside|beyond|free throws?)\b").is_match(&source)
            && jsre!(r"(?:^|\s)(?:à (?:trois|3) points|aux lancers francs|de loin|depuis l['’]extérieur)\b").is_match(&target))
        || (jsre!(r"\bfrom (?:three|3|deep|downtown)\b").is_match(&source)
            && !jsre!(r"\b(?:foul|line|stripe|free throws?)\b").is_match(&source)
            && target.contains("aux lancers francs"))
        || (source.contains("passing lane")
            && jsre!(r"\b(?:saute|bondit) (?:sur|dans) la ligne de passe\b").is_match(&target))
        || (source.contains("up a prayer") && target.contains("tiroir"))
        || (source.contains("splits the pair") && target.contains("égalise"))
        || (source.contains("a foul to give")
            && jsre!(r"\b(?:doit|doivent|faut|obligés? de)\b").is_match(&target)
            && !source.contains("have to")
            && !source.contains("must"))
        || (source.contains("straight up")
            && jsre!(r"\b(?:foul|block|whistle|call|contact)\b").is_match(&source)
            && target.contains("infériorité numérique"))
        || (source.contains("in stride")
            && jsre!(r"\bhits (?:him|her) in stride\b").is_match(&source)
            && jsre!(r"\b(?:frappe|heurte|percute)\b").is_match(&target))
        || (source.contains("single digits") && target.contains("une seule dizaine"))
        || (jsre!(r"\b(?:a travel on|(?:called|whistled) for (?:a travel|traveling))\b").is_match(&source)
            && jsre!(r"\b(?:déplacement|voyage)\b").is_match(&target))
        || (source.contains("was off") && target.contains("hors-jeu"))
        || (jsre!(r"\bat the (?:four|five)\b").is_match(&source)
            && jsre!(r"\b(?:arrière|ailier) (?:droit|gauche)\b").is_match(&target))
        || (jsre!(r"\bflagrant (?:one|1) on\b").is_match(&source)
            && !jsre!(r"\b(?:1\b|premier degré|(?:flagrante|type|niveau|catégorie) (?:un|une)\b)")
                .is_match(&target))
        || (jsre!(r"\bflagrant (?:two|2) on\b").is_match(&source)
            && !jsre!(r"\b(?:2|deux|deuxième)\b").is_match(&target))
        || (jsre!(r"\bboards\b").is_match(&source)
            && !source.contains("advertising boards")
            && target.contains("planches"))
        || (jsre!(r"\bblocks\b").is_match(&source)
            && !source.contains("blocks away")
            && !source.contains("blocks the")
            && jsre!(r"\bblocs\b").is_match(&target))
}

/// Deux essais, trois pour un signalement. Une erreur de sens reconnue
/// n'est jamais publiée comme traduction de secours.
async fn mt_translate_one(
    en: &str,
    preceding: Option<&str>,
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) -> Result<Option<String>, ServiceError> {
    let attempts = if o.previous.is_some() { 3 } else { 2 };
    for attempt in 0..attempts {
        if attempt > 0 {
            count(o, |s| &s.mt_retries);
        }
        let hints = MtHints {
            seed: o.mt_seed,
            game: o.match_label.as_deref(),
            preceding,
            retry: attempt > 0 || o.previous.is_some(),
        };
        let fr = mt_complete(en, cfg, o, hints).await?;
        if valid_translation(en, Some(&fr)) && publishable(en, &fr, o) {
            return Ok(Some(fr));
        }
    }
    Ok(None)
}

/// `translateBatchMt` : phrase par phrase (`cfg.parallel` à la fois), puis
/// répartition sur les sous-titres ; sinon chaque sous-titre seul ; en
/// dernier recours l'anglais, marqué.
pub async fn translate_batch_mt(
    lines: &[TranslateLine],
    context: &[String],
    cfg: &CommentaryConfig,
    o: &TranslateContext,
) -> Result<Vec<TranslatedLine>, ServiceError> {
    o.release_held();
    let groups = group_runs(lines, &o.mt_breaks);
    let next = AtomicUsize::new(0);
    let done: Mutex<std::collections::HashMap<i64, String>> = Mutex::new(Default::default());
    let (next_r, done_r, groups_r) = (&next, &done, &groups);
    let worker = move || async move {
        let (next, done, groups) = (next_r, done_r, groups_r);
        loop {
            let k = next.fetch_add(1, Ordering::SeqCst);
            let Some(g) = groups.get(k) else { break };
            let en = g
                .iter()
                .map(|l| js::trim(&l.en).to_string())
                .collect::<Vec<_>>()
                .join(" ");
            // Une seule ligne avant la phrase, jamais une autre réplique
            // à traduire. L'ordre d'achèvement des requêtes n'intervient pas.
            let preceding = if o.mt_breaks.contains(&g[0].i) {
                None
            } else if k == 0 {
                context.last().map(String::as_str)
            } else {
                groups[k - 1].last().map(|l| l.en.as_str())
            };
            let fr = translate_cached(&en, preceding, cfg, o).await?;
            let weights: Vec<f64> = g.iter().map(|l| js::utf16_len(&l.en) as f64).collect();
            let parts = fr.as_deref().and_then(|f| split_proportional(f, &weights));
            if let Some(parts) = parts {
                let mut d = done.lock().unwrap_or_else(|e| e.into_inner());
                for (l, p) in g.iter().zip(parts) {
                    d.insert(l.i, p);
                }
                continue;
            }
            // Une ligne seule a déjà épuisé ses essais dans mt_translate_one.
            if g.len() == 1 {
                continue;
            }
            let mut prev = preceding;
            for l in g {
                if let Some(one) = translate_cached(&l.en, prev, cfg, o).await? {
                    done.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(l.i, one);
                }
                prev = Some(&l.en);
            }
        }
        Ok::<(), ServiceError>(())
    };
    let n = cfg.parallel.min(groups.len());
    futures_util::future::try_join_all((0..n).map(|_| worker())).await?;
    let done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    Ok(lines
        .iter()
        .map(|l| match done.get(&l.i) {
            Some(fr) => TranslatedLine {
                i: l.i,
                fr: fr.clone(),
                untranslated: false,
            },
            None => TranslatedLine {
                i: l.i,
                fr: l.en.clone(),
                untranslated: true,
            },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mt_cache_partage_les_repetitions_et_ignore_les_retraductions() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = CommentaryConfig {
            translate_url: format!("http://{}", listener.local_addr().unwrap()),
            parallel: 2,
            ..commentary_config(&Settings::default())
        };
        let app = axum::Router::new().route(
            "/api/generate",
            axum::routing::post(|| async { axum::Json(json!({"response": "Il marque !"})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let stats = Arc::new(TranslateStats::default());
        let mut ctx = TranslateContext {
            mt_cache: Some(Arc::default()),
            stats: Some(stats.clone()),
            ..Default::default()
        };
        let lines = [1, 2].map(|i| TranslateLine {
            i,
            en: "He scores!".into(),
            strong: false,
        });
        let out = translate_batch_mt(&lines, &[], &cfg, &ctx).await.unwrap();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|l| l.fr == "Il marque !" && !l.untranslated));
        assert_eq!(stats.requests.load(Ordering::Relaxed), 1);
        assert_eq!(stats.mt_hits.load(Ordering::Relaxed), 1);
        ctx.previous = Some("Panier !".into());
        translate_batch_mt(&lines[..1], &[], &cfg, &ctx)
            .await
            .unwrap();
        assert_eq!(stats.requests.load(Ordering::Relaxed), 2);
        ctx.previous = Some("Il marque !".into());
        let rejected = translate_batch_mt(&lines[..1], &[], &cfg, &ctx)
            .await
            .unwrap();
        assert!(rejected[0].untranslated);
        assert_eq!(stats.requests.load(Ordering::Relaxed), 5);
        server.abort();
    }

    #[test]
    fn ne_pas_transformer_une_tentative_en_panier_ni_un_numero_en_distance() {
        for (en, fr) in [
            (
                "She puts up a three.",
                "Elle inscrit un panier à trois points.",
            ),
            ("He attempts another jumper.", "Il rate un autre tir."),
            (
                "Now 15 attacks the rim.",
                "Il attaque le panier de 15 mètres.",
            ),
        ] {
            assert!(literal_basket(en, fr), "{en}");
        }
        for (en, fr) in [
            ("She puts up a three.", "Elle tente un tir à trois points."),
            ("He shoots a layup.", "Il tente de marquer en double pas."),
            (
                "Curry puts up a three and hits it!",
                "Curry tire et marque à trois points !",
            ),
            ("Now 15 attacks the rim.", "Le numéro 15 attaque le cercle."),
        ] {
            assert!(!literal_basket(en, fr), "{en}");
        }
    }

    #[test]
    fn eviter_de_couper_juste_avant_un_infinitif() {
        let mut lines: Vec<_> = [
            "She wins the ball",
            "and runs the floor,",
            "scoring twice",
            "to",
            "bring them within two.",
            "Here we go!",
        ]
        .iter()
        .enumerate()
        .map(|(i, s)| TranslateLine {
            i: i as i64,
            en: (*s).into(),
            strong: false,
        })
        .collect();
        let sizes = |lines: &[TranslateLine], breaks: &[i64]| {
            group_runs(lines, breaks)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>()
        };
        assert_eq!(sizes(&lines, &[]), [5, 1]);
        assert_eq!(sizes(&lines, &[4]), [4, 1, 1]);
        lines[3].en = "and scores".into();
        assert_eq!(sizes(&lines, &[]), [4, 1, 1]);
        lines[3].en = "on the".into();
        lines[4].en = "rim ".repeat(80);
        assert_eq!(sizes(&lines, &[]), [4, 1, 1]);
    }

    #[test]
    fn pas_de_gardien_ni_de_carton_inventes_sur_le_parquet() {
        assert!(literal_basket(
            "The refs called a goaltend.",
            "Ils ont sifflé un arrêt du gardien."
        ));
        assert!(!literal_basket(
            "The refs called a goaltend.",
            "Ils ont sifflé un contre illégal."
        ));
        assert!(!literal_basket(
            "Goaltending in hockey.",
            "Les gardiens au hockey."
        ));
        assert!(literal_basket(
            "They're looking in the book.",
            "Ils prennent un carton jaune."
        ));
        assert!(!literal_basket(
            "A red card in the book.",
            "Un carton rouge dans le registre."
        ));
    }

    #[test]
    fn chrono_de_jeu_dans_les_trois_formats() {
        let line = TranslateLine {
            i: 1,
            en: "1:01 left in the first quarter.".into(),
            strong: false,
        };
        let cfg = commentary_config(&Settings::default());
        for request in [
            build_user_message(std::slice::from_ref(&line), &[], "gemma4", None, None),
            build_plain_message(&line.en, &[], "gemma4", None, None),
            mt_body(&line.en, &cfg, &[]),
        ] {
            assert!(request.contains("1 minute and 1 second left"));
            assert!(!request.contains("1:01"));
        }
        assert!(consistent_translation(
            &line.en,
            "Il reste 1 minute et 1 seconde.",
            None
        ));
        let input = "Ball to Denver. 752 to go.";
        assert!(facts_kept(
            input,
            "Ballon à Denver. Il reste 7 minutes et 52 secondes.",
            &[]
        ));
        assert!(!facts_kept(
            input,
            "Ballon à Denver. Il reste 752 points à marquer.",
            &[]
        ));
    }

    /// Préfixe stable d'un lot à l'autre (cache de prompt d'Ollama) : match et
    /// joueurs d'abord, puis ce qui change (jargon, contexte, lignes). Repose
    /// sur `preserve_order` de serde_json.
    #[test]
    fn prefixe_stable_du_message() {
        let roster = super::super::roster_names::roster_index(&["Nikola Jokic", "Jamal Murray"]);
        let lines = [TranslateLine {
            i: 7,
            en: "Pick-and-roll for Jokic".into(),
            strong: false,
        }];
        let m = build_user_message(
            &lines,
            &["Murray brings it up.".to_string()],
            "gemma4:12b",
            Some(&roster),
            Some("Nuggets @ Lakers"),
        );
        let pos = |k: &str| {
            m.find(&format!("\"{k}\":"))
                .unwrap_or_else(|| panic!("{k} : {m}"))
        };
        assert!(pos("match") < pos("joueurs"));
        assert!(pos("joueurs") < pos("context"));
        assert!(pos("context") < pos("lines"));
    }

    #[test]
    fn hunyuan_mt_pilote_comme_un_modele_de_traduction() {
        let m = "hf.co/mradermacher/Hunyuan-MT-7B-GGUF:Q8_0";
        assert!(is_hunyuan_mt(m));
        assert_eq!(engine_for(m, None), TranslateEngine::Mt);
        assert_eq!(engine_for("gemma4:e4b", None), TranslateEngine::Chat);
        let cfg = CommentaryConfig {
            translate_model: m.into(),
            ..commentary_config(&Settings::default())
        };
        let b: Value = serde_json::from_str(&mt_body("And he scores!", &cfg, &[])).unwrap();
        assert_eq!(
            b["prompt"],
            "<|startoftext|>Translate the following segment into French, without additional explanation.\n\nAnd he scores!<|extra_0|>"
        );
        assert_eq!(b["raw"], true);
        assert_eq!(b["options"]["stop"], json!(["\n", "<|eos|>"]));
        assert!(!is_hy_mt3(m));
    }

    /// Hy-MT3 reçoit le contexte basket même sans joueur ni terme reconnu.
    #[test]
    fn hy_mt3_gabarit_et_reglages() {
        for m in [DEFAULT_TRANSLATE_MODEL, HY_MT3_LIGHT_MODEL, "hy-mt3:7b"] {
            assert!(is_hy_mt3(m), "{m}");
            assert!(is_hunyuan_mt(m), "{m}");
            assert_eq!(engine_for(m, None), TranslateEngine::Mt, "{m}");
        }
        assert!(!is_hy_mt3(TRANSLATEGEMMA_MODEL));
        let cfg = CommentaryConfig {
            translate_model: DEFAULT_TRANSLATE_MODEL.into(),
            ..commentary_config(&Settings::default())
        };
        let b: Value = serde_json::from_str(&mt_body("And he scores!", &cfg, &[])).unwrap();
        let prompt = b["prompt"].as_str().unwrap();
        assert!(prompt.starts_with(
            "<|startoftext|>[Background Information]\nLive NBA basketball commentary"
        ));
        assert!(prompt.ends_with("[Source Text]\n\nAnd he scores!<|extra_0|>"));
        assert!(!prompt.contains("translates to"));
        assert_eq!(b["raw"], true);
        assert_eq!(
            (
                &b["options"]["temperature"],
                &b["options"]["top_p"],
                &b["options"]["top_k"],
                &b["options"]["repeat_penalty"]
            ),
            (&json!(0.7), &json!(0.6), &json!(20), &json!(1.05))
        );
        assert_eq!(b["options"]["stop"], json!(["\n", "<|eos|>"]));
        // Joueurs cités : gabarit « Terminology ».
        let roster = super::super::roster_names::roster_index(&["Draymond Green", "Derrick White"]);
        // En tête de phrase, l'action distingue le nom du mot courant.
        assert_eq!(
            names_for("Green finds White in the corner", Some(&roster)),
            ["Green", "White"]
        );
        let names = names_for("And Green finds White in the corner", Some(&roster));
        assert_eq!(names, ["Green", "White"]);
        let b: Value = serde_json::from_str(&mt_body(
            "And Green finds White in the corner",
            &cfg,
            &names,
        ))
        .unwrap();
        let prompt = b["prompt"].as_str().unwrap();
        assert!(prompt.contains("Green translates to Green\nWhite translates to White\n"));
        assert!(prompt.ends_with("[Source Text]\n\nAnd Green finds White in the corner<|extra_0|>"));
    }

    #[test]
    fn ne_pas_repartir_la_reponse_sur_les_deux_interlocuteurs() {
        let lines = [1, 2, 3].map(|i| TranslateLine {
            i,
            en: "and".into(),
            strong: false,
        });
        let groups = group_runs(&lines, &[2]);
        assert_eq!(groups[0], lines[..1]);
        assert_eq!(groups[1], lines[1..]);
    }

    #[test]
    fn le_lexique_du_match_complete_les_noms_sans_traduire_le_voyage_des_supporters() {
        let prompt = hy_mt3_prompt(
            "Green: ten boards, three blocks.",
            &["Green".into()],
            MtHints::default(),
        );
        assert!(prompt.contains("Green translates to Green"));
        assert!(prompt.contains("boards translates to rebonds"));
        assert!(prompt.contains("blocks translates to contres"));
        assert_eq!(
            basketball_terms("points in the paint"),
            [("points in the paint", "points dans la raquette".to_owned())]
        );
        assert!(basketball_terms("Fans traveling downtown to see the game").is_empty());
        assert!(literal_basket("another turnover", "un autre renversement"));
        assert!(literal_basket("shot clock turnover ", "Ballon perdu."));
        assert!(!literal_basket(
            "Shot clock violation.",
            "Violation des 24 secondes."
        ));
        assert!(!literal_basket(
            "No shot clock violation.",
            "Pas de violation."
        ));
        assert!(!literal_basket(
            "another turnover",
            "une autre perte de balle"
        ));
        assert!(!literal_basket("a bucket of water", "un seau d’eau"));
        let stats = basketball_terms("Three assists and two free-throws");
        assert_eq!(stats[0], ("assists", "passes décisives".to_owned()));
        assert_eq!(stats[1], ("free-throws", "lancers francs".to_owned()));
        assert!(!literal_basket("billboards", "planches"));
        assert!(!literal_basket("two blocks away", "deux blocs plus loin"));
        assert!(!valid_translation("three blocks", Some("trois blocs")));
        assert!(faithful("three blocks", "trois contres", None));
        assert!(!valid_translation(
            "They have a foul to give.",
            Some("Ils doivent commettre une faute.")
        ));
        assert!(valid_translation(
            "They have a foul to give.",
            Some("Ils peuvent encore faire une faute sans donner de lancers francs.")
        ));
        assert!(!valid_translation(
            "Castle hits him in stride.",
            Some("Castle le frappe dans sa course.")
        ));
        let plain = build_plain_message("Ten boards", &[], "gemma", None, None);
        assert!(plain.contains("« boards » se traduit par « rebonds »"));
    }

    #[test]
    fn les_reponses_incompletes_sont_signalees() {
        assert!(incomplete_response(Some(&json!({"done_reason":"length"}))));
        assert!(incomplete_response(Some(
            &json!({"choices":[{"finish_reason":"length"}]})
        )));
        assert!(!incomplete_response(Some(
            &json!({"done":true,"done_reason":"stop"})
        )));
        assert!(!incomplete_response(Some(
            &json!({"choices":[{"message":{"content":"Oui."}}]})
        )));
    }

    #[test]
    fn sens_des_statistiques_et_de_l_arbitrage() {
        for (en, bad, good) in [
            (
                "Fox misses a free throw.",
                "Fox réussit un lancer franc.",
                "Fox rate un lancer franc.",
            ),
            (
                "Tatum makes a three.",
                "Tatum manque un tir à trois points.",
                "Tatum marque à trois points.",
            ),
            ("He makes the shot.", "C'est raté !", "C'est marqué !"),
            (
                "He misses his jumper.",
                "Il a marqué.",
                "Il a manqué son tir.",
            ),
            (
                "A twelve to two run.",
                "12 victoires et 2 défaites.",
                "Une série de 12-2.",
            ),
            (
                "A 9-0 run.",
                "9 victoires et 0 défaite.",
                "Une série de 9-0.",
            ),
            (
                "40 percent from the field.",
                "40 % à trois points.",
                "40 % aux tirs.",
            ),
            (
                "A travel on Tatum.",
                "Un voyage de Tatum.",
                "Marcher de Tatum.",
            ),
            (
                "Flagrant one on Green.",
                "Faute flagrante sur Green.",
                "Faute flagrante de type 1 de Green.",
            ),
            (
                "Flagrant 2 on Brown.",
                "Faute flagrante de type 1 de Brown.",
                "Faute flagrante de type 2 de Brown.",
            ),
            (
                "He splits the pair.",
                "Il égalise les deux séries.",
                "Il met un lancer sur deux.",
            ),
            (
                "It was off Brown.",
                "C’était un hors-jeu de Brown.",
                "Brown a touché le ballon en dernier.",
            ),
        ] {
            assert!(!valid_translation(en, Some(bad)), "{en} → {bad}");
            assert!(valid_translation(en, Some(good)), "{en} → {good}");
        }
        assert!(valid_translation(
            "A 9-0 record.",
            Some("9 victoires et 0 défaite.")
        ));
        assert!(valid_translation(
            "40 percent from the field, 31 from deep.",
            Some("40 % au tir, 31 à trois points.")
        ));
    }

    #[test]
    fn tirs_et_bilans_aux_tirs_contradictoires() {
        for (en, good, bad) in [
            (
                "Brunson hits a three!",
                "Brunson marque à trois points !",
                "Brunson rate son tir à trois points !",
            ),
            (
                "Both free throws are good.",
                "Les deux lancers sont réussis.",
                "Il rate ses deux lancers.",
            ),
            (
                "T.J. McConnell makes the two-point shot.",
                "T.J. McConnell réussit son tir à deux points.",
                "T.J. McConnell rate son tir à deux points.",
            ),
            (
                "He misses both free throws.",
                "Il manque ses deux lancers.",
                "Il réussit ses deux lancers.",
            ),
            (
                "He missed his last seven shots.",
                "Il a raté ses sept derniers tirs.",
                "Il a réussi ses sept derniers tirs.",
            ),
            (
                "The three is no good.",
                "Le tir à trois points est raté.",
                "Le tir à trois points est réussi.",
            ),
            (
                "They are 3 of 17 from the floor.",
                "Ils sont à 3 sur 17 aux tirs.",
                "Ils sont à 3 sur 17 à trois points.",
            ),
            (
                "39.5 percent from three.",
                "39,5 % à trois points.",
                "39,5 % aux lancers francs.",
            ),
            (
                "He's called for a travel.",
                "Un marcher est sifflé.",
                "Il est rappelé pour un voyage.",
            ),
            (
                "He misses the layup.",
                "Il ne réussit pas son double pas.",
                "Il réussit son double-pas.",
            ),
        ] {
            assert!(valid_translation(en, Some(good)), "{en} → {good}");
            assert!(!valid_translation(en, Some(bad)), "{en} → {bad}");
        }
    }

    #[test]
    fn les_actions_a_plusieurs_tirs_ne_sont_pas_des_inversions() {
        for (en, fr) in [
            (
                "He makes the first free throw and misses the second.",
                "Il met le premier et rate le second.",
            ),
            (
                "If he misses this free throw.",
                "S'il ne convertit pas ce lancer franc.",
            ),
            ("He misses his shot.", "Il ne marque pas."),
            ("He makes a pass.", "Il réussit sa passe."),
            (
                "He makes up for his missed shot.",
                "Il se rattrape après son tir raté.",
            ),
        ] {
            assert!(
                !shot_reversed(&en.to_lowercase(), &fr.to_lowercase()),
                "{en}"
            );
        }
    }

    #[test]
    fn les_coupures_respectent_les_scores_les_noms_et_la_ponctuation() {
        assert!(!sentence_end("Michael Porter Jr."));
        assert!(sentence_end("Porter Jr. for three!"));
        for (text, together) in [
            (
                "Le ballon revient à Jaylen Brown pour le tir !",
                "Jaylen Brown",
            ),
            ("Boston gagne 112 à 104 à Denver.", "112 à 104"),
            ("Brown est à 2 sur 3 derrière la ligne.", "2 sur 3"),
            ("Curry affiche 48,5 % de réussite.", "48,5 %"),
            ("Il reste exactement 8 secondes à jouer.", "8 secondes"),
            ("Le ballon ressort ! Brown marque !", "marque !"),
            ("En direct du lycée de St. Louis.", "St. Louis."),
            ("On attend qu’Ellie Johnson se démarque.", "Ellie Johnson"),
            ("Le ballon revient à P.J. Washington !", "P.J. Washington"),
            ("Ballon pour Porter Jr. à trois points.", "Porter Jr."),
        ] {
            for weights in [[1., 1.], [1., 10.], [10., 1.]] {
                let parts = split_proportional(text, &weights).unwrap();
                assert_eq!(parts.join(" "), text);
                assert!(parts.iter().any(|p| p.contains(together)), "{parts:?}");
                assert!(parts.iter().all(|p| p.chars().any(char::is_alphanumeric)));
            }
        }
        assert_eq!(split_proportional("102 à 101 !", &[1., 1.]), None);
        assert_eq!(split_proportional("Essai", &[]), None);
    }

    #[test]
    fn le_decompte_suit_les_temps_et_les_articles_restent_avec_leur_nom() {
        let parts = split_proportional("Un deux trois quatre cinq six", &[3., 25.]).unwrap();
        assert_eq!(parts, ["Un", "deux trois quatre cinq six"]);
        assert!(commentary_facts::counting(
            "Cinq, quatre, trois, deux, un !"
        ));
        assert!(commentary_facts::counting("3 2 une…"));
        assert!(!commentary_facts::counting("Un deux contre un"));
        let parts = split_proportional("Un tir à trois points", &[3., 25.]).unwrap();
        assert!(parts[0].starts_with("Un tir"));
    }

    #[test]
    fn les_quatre_lignes_gardent_les_propositions_de_la_phrase() {
        let phrase = "Alice Thompson, numéro vingt, commet sa première faute personnelle, et la première de la soirée pour les Sharks.";
        let parts = split_proportional(phrase, &[25., 13., 26., 42.]).unwrap();
        assert_eq!(
            parts,
            [
                "Alice Thompson,",
                "numéro vingt,",
                "commet sa première faute personnelle,",
                "et la première de la soirée pour les Sharks.",
            ]
        );
        assert_eq!(parts.join(" "), phrase);

        let text = "Harrison répond toutefois sur le rebond offensif : Alexis Carlstrom marque à trois points elle aussi, portant l'avance des Hornets à neuf points à nouveau.";
        let reply = split_proportional(text, &[32., 26., 41., 42.]).unwrap();
        assert_eq!(reply[1], "sur le rebond offensif :");
        assert!(reply[2].starts_with("Alexis Carlstrom marque"));
        assert_eq!(reply.join(" "), text);
        let text = "Le joueur aura cependant vite la réponse, alors qu'Ellie Johnson transforme un tir à trois points.";
        let reply = split_proportional(text, &[47., 43.]).unwrap();
        assert!(
            reply.iter().any(|line| line.contains("Ellie Johnson")),
            "{reply:?}"
        );
        assert_eq!(
            split_proportional("Un deux trois quatre", &[1., f64::INFINITY]),
            None
        );
    }

    #[test]
    fn debit_minimax_reparti_sur_la_minute() {
        let t0 = std::time::Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut p = Pace::default();
        assert_eq!(p.take(at(0), 2), None);
        assert_eq!(p.take(at(10), 2), None);
        assert_eq!(p.take(at(20), 2), Some(Duration::from_secs(40)));
        assert_eq!(p.take(at(60), 2), None);
        assert_eq!(p.take(at(61), 2), Some(Duration::from_secs(9)));
    }

    #[test]
    fn code_minimax_lu_dans_les_deux_formats() {
        let code = |v: Value| minimax_code(Some(&v));
        assert_eq!(
            code(json!({"base_resp": {"status_code": 1002}})),
            Some(1002)
        );
        assert_eq!(code(json!({"base_resp": {"status_code": 0}})), None);
        assert_eq!(
            code(json!({"error": {"message": "Token Plan rate limit reached. (2062)"}})),
            Some(2062)
        );
        assert_eq!(code(json!({"error": {"message": "refus"}})), None);
        assert_eq!(minimax_code(None), None);
    }

    #[test]
    fn quota_epuise_reconnu() {
        for m in [
            "API MiniMax : quota ou crédit épuisé (HTTP 429)",
            "API MiniMax : quota du forfait atteint (code 2056)",
            "MiniMax : Token Plan usage limit reached: Upgrade your Token Plan (code 2056)",
            "API MiniMax : crédit épuisé",
        ] {
            assert!(is_quota_error(m), "{m}");
        }
        for m in [
            "serveur de traduction injoignable (http://x) : ECONNREFUSED",
            "MiniMax : HTTP 500 erreur",
        ] {
            assert!(!is_quota_error(m), "{m}");
        }
    }

    #[test]
    fn contresens_releves_sur_des_actions_de_jeu() {
        for (en, bad, good) in [
            (
                "He is looking for a path down the lane.",
                "Il cherche un chemin le long de la voie.",
                "Il cherche une ouverture pour pénétrer dans la raquette.",
            ),
            (
                "Murray drives down the lane, kicks it out to Brown.",
                "Murray fonce le long de la ligne et lance le ballon vers Brown.",
                "Murray pénètre dans la raquette et ressort pour Brown.",
            ),
            (
                "Tatum gets into the lane and finishes off the glass.",
                "Tatum entre dans la raie et termine avec la planche.",
                "Tatum pénètre et marque avec la planche.",
            ),
            (
                "White knocks down the three!",
                "White met les trois à terre !",
                "White marque à trois points !",
            ),
            (
                "He can't buy a bucket tonight.",
                "Il ne peut pas acheter un panier ce soir.",
                "Il n'arrive plus à mettre un panier ce soir.",
            ),
        ] {
            assert!(!valid_translation(en, Some(bad)), "{bad}");
            assert!(valid_translation(en, Some(good)), "{good}");
        }
        let r = super::super::roster_names::roster_index(&["Jaylen Brown", "Christian Braun"]);
        assert!(!names_kept(
            "Brown finds Braun.",
            "Braun est servi.",
            Some(&r)
        ));
    }

    #[test]
    fn defauts_de_traduction_reels() {
        // Lignes réelles produites par MiniMax-M3.1-Flash (Nuggets @ Suns).
        let bad = [
            (
                "But he certainly drew a lot of fouls.",
                "Mais il a certainement江区 beaucoup de fautes.",
            ),
            (
                "and Jamaree Bouyea misses",
                "et Jamaree Bouyea、成功 Rates son premier tir",
            ),
            (
                "to go for the tough shot in the float.",
                "en=float. Et si ça passe, il la dégage.",
            ),
            (
                "gets it at the elbow",
                "Braun récupère le ballon au niveau de l/elbow.",
            ),
            (
                "the challenge becomes really transitive",
                "devient vraimentTransitif et je sais",
            ),
            (
                "Suns have to make the right passes",
                "Les Suns devront|||||||||||||faire les bonnes passes.",
            ),
            ("That's amazing there.", "C’est&lt;Customer amazing là."),
            (
                "not over extend the defense",
                "Ne pas trop.extend la défense sur Jones",
            ),
            (
                "Christian Braun with a nice stat line",
                "Christian Braun rentre avec une belleStatistique.",
            ),
        ];
        for (en, fr) in bad {
            assert!(translation_defect(en, fr).is_some(), "{fr}");
            assert!(!valid_translation(en, Some(fr)), "{fr}");
        }
        let good = [
            ("DeMar DeRozan.", "Voici le vétéran DeMar DeRozan."),
            (
                "Tickets on Suns.com/kicks",
                "Billets sur Suns.com/kicks aujourd’hui.",
            ),
            (
                "Marvin Bagley III",
                "c'est la troisième de Marvin Bagley III.",
            ),
            ("LeBron and McCollum", "LeBron et McCollum, 2,10 m, 100 kg."),
            (
                "pick-and-roll",
                "Un pick-and-roll, puis un lay-up en step-back.",
            ),
        ];
        for (en, fr) in good {
            assert_eq!(translation_defect(en, fr), None, "{fr}");
        }
    }

    #[test]
    fn anglais_reste() {
        assert_eq!(
            english_leftovers("Et on appreciate clairement sa capacité à aider."),
            vec!["appreciate"]
        );
        assert_eq!(
            english_leftovers("Et ne pas trying to overdo it."),
            vec!["trying", "to", "overdo", "it"]
        );
        assert_eq!(
            english_leftovers("il joue beautifully du basket"),
            vec!["beautifully"]
        );
        assert_eq!(
            english_leftovers("Et c’est un joueur qui knows a little something about"),
            vec!["knows", "little", "something", "about"]
        );
        // Français, anglicismes d'usage, noms propres, citations : rien.
        for fr in [
            "Le timing est très bon, il shoote en step-back.",
            "À The Valley, Golden State mène, money time.",
            "notre premier « green light special » de la soirée.",
            "Il est en feu ce soir, c’est son pressing qui fait mal.",
            "Tu as vu ce dunk ? Il a fait un and-one.",
        ] {
            assert!(
                english_leftovers(fr).is_empty(),
                "{fr} : {:?}",
                english_leftovers(fr)
            );
        }
    }

    #[test]
    fn jargon_et_noms() {
        // Le jargon gardé en anglais n'est pas de l'anglais resté.
        for fr in [
            "Le pick and roll entre les deux, puis un catch and shoot.",
            "Super close-out, il le force au step-back.",
            "Et un give and go, and one !",
        ] {
            assert!(
                english_leftovers(fr).is_empty(),
                "{fr} : {:?}",
                english_leftovers(fr)
            );
        }
        // Il est rappelé au traducteur avec les lignes qui l'emploient.
        let lines = [TranslateLine {
            i: 1,
            en: "Great closeout, then the pick and roll.".into(),
            strong: false,
        }];
        let m = build_user_message(&lines, &[], "gemma", None, None);
        assert!(
            m.contains(r#""jargon":["pick-and-roll","close-out"]"#),
            "{m}"
        );
        let m = build_user_message(
            &[TranslateLine {
                i: 1,
                en: "He scores.".into(),
                strong: false,
            }],
            &[],
            "gemma",
            None,
            None,
        );
        assert!(!m.contains("jargon"));
        // Ligne faite seulement de noms : la recopier est une bonne traduction.
        let names = "LeBron James, Anthony Davis, Austin Reaves.";
        assert!(valid_translation(names, Some(names)));
        // Nom à majuscules internes : pas un « mot collé ».
        assert_eq!(
            translation_defect("Van Vleet for three", "VanVleet à trois points"),
            None
        );
        assert!(translation_defect("a nice stat line", "une belleStatistique").is_some());
        // Un joueur dont le nom est un mot anglais ne doit pas être traduit.
        let r = super::super::roster_names::roster_index(&["Draymond Green", "Jalen Brunson"]);
        assert!(!consistent_translation(
            "Pass to Green.",
            "Passe pour Vert.",
            Some(&r)
        ));
        assert!(consistent_translation(
            "Pass to Green.",
            "Passe pour Green.",
            Some(&r)
        ));
        assert!(!names_kept("Brunson drives.", "Il pénètre.", Some(&r)));
        assert!(names_kept("Brunson drives.", "Brunson pénètre.", Some(&r)));
        assert!(!faithful("Brunson drives.", "Il pénètre.", Some(&r)));
    }

    #[test]
    fn libelle_des_moteurs() {
        let mut c = CommentaryConfig {
            transcribe_mode: ServiceMode::Embedded,
            translate_mode: ServiceMode::Remote,
            transcribe_url: String::new(),
            transcribe_model: WHISPER_LARGE_MODEL.into(),
            translate_url: "https://api.minimax.io/v1".into(),
            translate_model: "MiniMax-M2".into(),
            translate_engine: TranslateEngine::Chat,
            translate_provider: TranslateProvider::Minimax,
            translate_api_key: String::new(),
            batch: 1,
            parallel: 1,
            chunk_sec: 120,
            disabled_reason: None,
            repair_model: None,
        };
        assert_eq!(
            c.engines_label(),
            format!("transcription : Whisper embarqué ({WHISPER_LARGE_MODEL}) ; traduction : MiniMax (MiniMax-M2)")
        );
        c.transcribe_model = "deepdml/faster-whisper-large-v3-turbo-ct2".into();
        c.translate_mode = ServiceMode::Embedded;
        c.translate_provider = TranslateProvider::Ollama;
        c.translate_model = "qwen".into();
        assert_eq!(
            c.engines_label(),
            "transcription : Whisper embarqué (deepdml/faster-whisper-large-v3-turbo-ct2) ; traduction : Ollama embarqué (qwen)"
        );
    }

    #[test]
    fn reponses_du_llm() {
        let want: IndexMap<i64, String> = [
            (1, "Il tire à trois points.".to_string()),
            (2, "Dedans !".to_string()),
        ]
        .into_iter()
        .collect();
        let j = r#"{"t":[{"i":1,"fr":"Il tire à trois points."},{"i":2,"fr":"Dedans !"}]}"#;
        assert_eq!(parse_translation(j), want);
        assert_eq!(
            parse_translation(&format!("Voici la traduction :\n{j}\nBonne lecture.")),
            want
        );
        assert_eq!(parse_translation(&format!("```json\n{j}\n```")), want);
        assert_eq!(
            parse_translation(&format!("<think>hmm {{\"t\":[]}}</think>\n{j}")),
            want
        );
        assert_eq!(
            parse_translation(
                r#"[{"id":1,"fr":"Il tire à trois points."},{"id":2,"text":"Dedans !"}]"#
            ),
            want
        );
        assert!(parse_translation("pas de JSON ici").is_empty());
        assert_eq!(
            parse_plain_translation("<think>…</think>\nFrançais : \"Il déclenche de loin.\""),
            "Il déclenche de loin."
        );
        assert_eq!(
            parse_plain_translation("```\n« Dedans ! »\n```"),
            "Dedans !"
        );
        assert_eq!(
            parse_plain_translation(r#"{"fr":"Temps mort Portland."}"#),
            "Temps mort Portland."
        );
        assert_eq!(parse_plain_translation("Désolé, je ne peux pas."), "");
        assert_eq!(
            parse_plain_translation("I'm sorry, I can't help with that."),
            ""
        );
        assert_eq!(
            parse_plain_translation("Désolés pour lui, il rate."),
            "Désolés pour lui, il rate."
        );
    }

    #[test]
    fn controles() {
        assert!(valid_translation("Bang!", Some("Dedans !")));
        assert!(!valid_translation("Bang!", Some("...")));
        assert!(!valid_translation("Bang!", Some(&"Dedans ! ".repeat(10))));
        assert!(!valid_translation(
            "He pulls up from deep.",
            Some("He pulls up from deep.")
        ));
        assert!(valid_translation("Santos.", Some("Santos.")));
        assert_eq!(
            anchors("Brunson got a three, Knicks up 19-16."),
            Anchors {
                numbers: vec!["19".into(), "16".into()],
                names: vec!["knick".into()]
            }
        );
        assert_eq!(
            anchors("The Celtics. He passes to Tatum").names,
            ["celti", "tatum"]
        );
        assert!(consistent_translation(
            "Heading to the NBA Finals.",
            "En route vers les finales NBA.",
            None
        ));
        assert!(!consistent_translation(
            "Knicks up 19-16.",
            "Les Knicks mènent 19 à 6.",
            None
        ));
        assert_eq!(
            whisper_prompt("Los Angeles Lakers", "Portland Trail Blazers", &["LeBron James", "Deni Avdija"]),
            "NBA basketball game commentary: Portland Trail Blazers at Los Angeles Lakers. LeBron James, Deni Avdija."
        );
        let parts = split_proportional(
            "Curry remonte le ballon, cherche l’écran et déclenche.",
            &[20.0, 21.0],
        )
        .unwrap();
        assert!(parts[0].ends_with(','));
        assert_eq!(split_proportional("Oui !", &[10.0, 10.0]), None);
        assert!(plain_translate_prompt().contains("« board » = rebond"));
        assert!(!plain_translate_prompt().contains("{\"t\""));
    }
}
