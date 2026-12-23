//! Exécution d'un travail de traduction (`runCommentary` de `commentary.ts`) :
//! tronçon par tronçon, en commençant à la position du spectateur, chaque
//! tronçon publié dès qu'il est traduit. Tronçons audio, transcriptions et
//! traductions déjà présents dans le dossier de travail sont réutilisés ; les
//! tronçons déjà publiés en base ne sont pas refaits.

use super::plan::{audio_sources, chunk_cues, chunk_name, covered_from, next_chunk, ChunkCue};
use super::workdir::{path_str, pause, read_json, work_dir, write_json};
use super::{
    env_num_or, ok_id_of, BoxFut, ChunkPlan, Commentary, CommentaryControl, CommentaryError,
    CommentaryOutcome, CommentaryPhase, CommentaryProgress, FailureKind, Job, ProgressFn,
    StreamInfo,
};
use crate::commentary_db::{self as cdb, CommentaryTrackMeta, CueInput, PublishedChunk};
use crate::js;
use crate::js::jsre;
use crate::media::abort::AbortSignal;
use crate::media::audio::{extract_audio_chunk, ExtractOptions, SourceHeaders};
use crate::media::audio_energy::{audio_envelope, with_energy, Envelope};
use crate::media::commentary_ai::{
    transcribe_audio, translate_batch, whisper_prompt, CommentaryConfig, Service, ServiceMode,
    TranscribeOptions, TranslateContext, TranslateEngine, TranslateLine, TranslateProvider,
    TranslateStats, TranslatedLine,
};
use crate::media::commentary_cues::{parse_verbose_json, Transcript};
use crate::media::local_ai::{OllamaSession, WhisperSession};
use crate::media::roster_names::{fix_roster_names, roster_index, RosterIndex};
use crate::media::voices::{with_voices, VoiceRegistry};
use futures_util::future::{FutureExt, Shared};
use serde_json::{json, Map, Value};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

// ---------------------------------------------------------------- dépendances

/// Flux ok.ru du replay (`resolveStream(okId, force)`). Sans `force`, le flux
/// déjà résolu par le lecteur est réutilisé.
pub type ResolveStreamFn =
    Arc<dyn Fn(String, bool) -> BoxFut<Result<StreamInfo, String>> + Send + Sync>;

/// Extraction d'un tronçon audio dans le flux (`extract`).
#[derive(Clone)]
pub struct ExtractRequest {
    pub source_url: String,
    pub start: f64,
    pub length: f64,
    pub out_file: String,
    pub options: ExtractOptions,
}

pub type ExtractFn = Arc<dyn Fn(ExtractRequest) -> BoxFut<Result<(), String>> + Send + Sync>;
/// Effectif complet et entraîneurs d'une équipe (abréviation ESPN).
pub type TeamPeopleFn = Arc<dyn Fn(String) -> BoxFut<Result<Vec<String>, String>> + Send + Sync>;
/// Transcription par un serveur externe (`transcribe(file, cfg, { prompt, signal })`).
pub type TranscribeFn = Arc<
    dyn Fn(
            String,
            CommentaryConfig,
            TranscribeOptions,
        ) -> BoxFut<Result<Transcript, CommentaryError>>
        + Send
        + Sync,
>;
/// Traduction d'un lot (`translate(lines, context, cfg, o)`).
pub type TranslateFn = Arc<
    dyn Fn(
            Vec<TranslateLine>,
            Vec<String>,
            CommentaryConfig,
            TranslateContext,
        ) -> BoxFut<Result<Vec<TranslatedLine>, CommentaryError>>
        + Send
        + Sync,
>;
/// Ouverture de la session de transcription (`openTranscriber`).
pub type OpenTranscriberFn = Arc<
    dyn Fn(CommentaryConfig, AbortSignal) -> BoxFut<Result<Transcriber, CommentaryError>>
        + Send
        + Sync,
>;
/// Ouverture du traducteur (`openTranslator`), avec progression (Mo).
pub type OpenTranslatorFn = Arc<
    dyn Fn(
            CommentaryConfig,
            AbortSignal,
            Arc<dyn Fn(f64, f64) + Send + Sync>,
        ) -> BoxFut<Result<TranslatorSession, CommentaryError>>
        + Send
        + Sync,
>;
/// Enveloppe d'intensité de la voix d'un tronçon (`envelope`) ; `None` : sans relief.
pub type EnvelopeFn = Arc<dyn Fn(String, AbortSignal) -> BoxFut<Option<Envelope>> + Send + Sync>;

/// Session de transcription (`Transcriber`).
#[derive(Clone)]
pub struct Transcriber {
    /// `(fichier, prompt, signal, hotwords)` ; `hotwords` : effectif du match
    /// (Whisper embarqué seulement ; ignoré par un serveur externe).
    pub transcribe: SessionTranscribeFn,
    pub close: CloseFn,
    /// Modèle réellement chargé, s'il diffère de celui de la configuration
    /// (Parakeet indisponible : repli sur Whisper turbo) ; `None` : celui de
    /// la configuration.
    pub model: Option<String>,
}

/// `transcribe(fichier, prompt, signal, hotwords)` d'une session.
pub type SessionTranscribeFn = Arc<
    dyn Fn(
            String,
            Option<String>,
            AbortSignal,
            Option<String>,
        ) -> BoxFut<Result<Transcript, CommentaryError>>
        + Send
        + Sync,
>;
/// Fermeture d'une session (modèle déchargé).
pub type CloseFn = Arc<dyn Fn() -> BoxFut<()> + Send + Sync>;

/// Traducteur ouvert (`{ close() }`).
#[derive(Clone)]
pub struct TranslatorSession {
    pub close: CloseFn,
}

/// Dépendances externes d'un travail (`CommentaryDeps`), remplaçables dans
/// les tests. `open_transcriber`/`open_translator` absents : `transcribe`/`translate`
/// appelés directement ; `envelope` absente : sous-titres sans relief.
#[derive(Clone)]
pub struct CommentaryDeps {
    pub resolve_stream: ResolveStreamFn,
    pub extract: ExtractFn,
    /// Son seul par le manifeste DASH d'ok.ru (`source_url` = manifeste),
    /// essayé avant les sources HLS ; absent : HLS seulement.
    pub extract_dash: Option<ExtractFn>,
    /// Effectifs et entraîneurs (ESPN) ajoutés à la feuille de stats ; absent :
    /// feuille de stats et noms des Paramètres seulement.
    pub team_people: Option<TeamPeopleFn>,
    pub transcribe: TranscribeFn,
    pub translate: TranslateFn,
    pub open_transcriber: Option<OpenTranscriberFn>,
    pub open_translator: Option<OpenTranslatorFn>,
    pub envelope: Option<EnvelopeFn>,
}

fn noop_close() -> CloseFn {
    Arc::new(|| Box::pin(async {}))
}

/// `remoteTranscriber` : serveur externe, rien à ouvrir ni fermer.
fn remote_transcriber(cfg: CommentaryConfig, transcribe: TranscribeFn) -> Transcriber {
    Transcriber {
        transcribe: Arc::new(move |file, prompt, signal, _hotwords| {
            transcribe(
                file,
                cfg.clone(),
                TranscribeOptions {
                    prompt,
                    signal: Some(signal),
                    ..Default::default()
                },
            )
        }),
        close: noop_close(),
        model: None,
    }
}

fn default_transcribe() -> TranscribeFn {
    Arc::new(|file, cfg, o| {
        Box::pin(async move {
            transcribe_audio(&file, &cfg, &o)
                .await
                .map_err(CommentaryError::from)
        })
    })
}

impl CommentaryDeps {
    /// Dépendances réelles (`defaultDeps`) : flux résolus par le proxy vidéo,
    /// ffmpeg, Whisper et Ollama embarqués ou serveurs externes. Démarrage
    /// d'un service embarqué ou téléchargement d'un modèle en échec : panne
    /// de SERVICE (nouvel essai rapide), pas un défaut du match.
    pub fn defaults(video: crate::video::Video) -> CommentaryDeps {
        CommentaryDeps {
            resolve_stream: Arc::new(move |ok_id, force| {
                let v = video.clone();
                Box::pin(async move {
                    v.resolve_ok_stream(&ok_id, force)
                        .await
                        .map(|s| StreamInfo::from(&*s))
                        .map_err(|e| e.msg)
                })
            }),
            extract: Arc::new(|r| {
                Box::pin(async move {
                    // Segments HLS sur plusieurs connexions : ok.ru bride chacune.
                    if crate::media::hls_fetch::parallel_fetch_enabled() {
                        let t0 = std::time::Instant::now();
                        match crate::media::audio::extract_hls_chunk_parallel(
                            &r.source_url,
                            r.start,
                            r.length,
                            &r.out_file,
                            &r.options,
                        )
                        .await
                        {
                            Ok(how) => {
                                println!(
                                    "[commentaires] audio {}–{} s : {how} ; prêt en {:.1} s",
                                    r.start.round(),
                                    (r.start + r.length).round(),
                                    t0.elapsed().as_secs_f64()
                                );
                                return Ok(());
                            }
                            Err(e) => {
                                if crate::media::abort::is_aborted(r.options.signal.as_ref()) {
                                    return Err(e);
                                }
                                // MP4 progressif (vidéo récente, sans HLS ni DASH) :
                                // trames audio seules, d'après l'index du fichier.
                                if e.starts_with("pas une playlist") {
                                    let t1 = std::time::Instant::now();
                                    match crate::media::audio::extract_mp4_audio_chunk(
                                        &r.source_url,
                                        r.start,
                                        r.length,
                                        &r.out_file,
                                        &r.options,
                                    )
                                    .await
                                    {
                                        Ok(how) => {
                                            println!(
                                                "[commentaires] son du MP4 {}–{} s : {how} ; prêt en {:.1} s",
                                                r.start.round(),
                                                (r.start + r.length).round(),
                                                t1.elapsed().as_secs_f64()
                                            );
                                            return Ok(());
                                        }
                                        Err(e2) => {
                                            if crate::media::abort::is_aborted(
                                                r.options.signal.as_ref(),
                                            ) {
                                                return Err(e2);
                                            }
                                            eprintln!(
                                                "[commentaires] son du MP4 impossible ({}) : lecture par ffmpeg",
                                                short(&e2)
                                            );
                                        }
                                    }
                                } else {
                                    eprintln!(
                                        "[commentaires] téléchargement parallèle impossible ({}) : lecture par ffmpeg",
                                        short(&e)
                                    );
                                }
                            }
                        }
                    }
                    extract_audio_chunk(&r.source_url, r.start, r.length, &r.out_file, &r.options)
                        .await
                })
            }),
            extract_dash: crate::media::hls_fetch::parallel_fetch_enabled().then(|| {
                let f: ExtractFn = Arc::new(|r| {
                    Box::pin(async move {
                        let t0 = std::time::Instant::now();
                        let how = crate::media::audio::extract_dash_audio_chunk(
                            &r.source_url,
                            r.start,
                            r.length,
                            &r.out_file,
                            &r.options,
                        )
                        .await?;
                        println!(
                            "[commentaires] son seul {}–{} s : {how} ; prêt en {:.1} s",
                            r.start.round(),
                            (r.start + r.length).round(),
                            t0.elapsed().as_secs_f64()
                        );
                        Ok(())
                    })
                });
                f
            }),
            team_people: Some(Arc::new(|abbr| {
                Box::pin(async move { crate::espn::fetch_team_people(&abbr).await })
            })),
            envelope: Some(Arc::new(|file, signal| {
                Box::pin(async move { audio_envelope(&file, Some(&signal), None).await })
            })),
            transcribe: default_transcribe(),
            translate: Arc::new(|lines, context, cfg, o| {
                Box::pin(async move {
                    translate_batch(&lines, &context, &cfg, &o)
                        .await
                        .map_err(CommentaryError::from)
                })
            }),
            open_transcriber: Some(Arc::new(|cfg, signal| {
                Box::pin(async move {
                    if cfg.transcribe_mode != ServiceMode::Embedded {
                        return Ok(remote_transcriber(cfg, default_transcribe()));
                    }
                    // Parakeet qui ne se charge pas : Whisper turbo à la place.
                    let s = WhisperSession::open_with_fallback(
                        &cfg.transcribe_model,
                        None,
                        Some(&signal),
                    )
                    .await
                    .map_err(|e| CommentaryError::service(e, Service::Transcription))?;
                    let model = (s.model() != cfg.transcribe_model).then(|| s.model().to_string());
                    let s2 = s.clone();
                    let limit =
                        crate::media::local_ai::whisper_request_timeout(f64::from(cfg.chunk_sec));
                    Ok(Transcriber {
                        transcribe: Arc::new(move |file, prompt, signal, hotwords| {
                            let s = s.clone();
                            Box::pin(async move {
                                s.transcribe_within(
                                    &file,
                                    prompt.as_deref(),
                                    Some(&signal),
                                    hotwords.as_deref(),
                                    Some(limit),
                                )
                                .await
                                .map_err(|e| {
                                    // Whisper figé ou tué : panne du service,
                                    // réessayée vite et sans compter dans les
                                    // échecs du match.
                                    if e.service {
                                        CommentaryError::service(e.message, Service::Transcription)
                                    } else {
                                        CommentaryError::Other(e.message)
                                    }
                                })
                            })
                        }),
                        close: Arc::new(move || {
                            let s = s2.clone();
                            Box::pin(async move { s.close().await })
                        }),
                        model,
                    })
                })
            })),
            open_translator: Some(Arc::new(|cfg, signal, on_progress| {
                Box::pin(async move {
                    if cfg.translate_mode != ServiceMode::Embedded {
                        return Ok(TranslatorSession {
                            close: noop_close(),
                        });
                    }
                    let s = OllamaSession::open_for_translation(&cfg, &signal)
                        .await
                        .map_err(|e| CommentaryError::service(e, Service::Traduction))?;
                    if let Err(e) = s
                        .ensure_model(&cfg.translate_model, Some(&*on_progress), Some(&signal))
                        .await
                    {
                        s.close().await;
                        return Err(CommentaryError::service(e, Service::Traduction));
                    }
                    // Modèle chargé en mémoire GPU dès maintenant, pendant que Whisper travaille.
                    s.warm(&cfg.translate_model, Some(&signal)).await;
                    s.log_gpu_usage(&cfg.translate_model).await;
                    let s = Arc::new(s);
                    Ok(TranslatorSession {
                        close: Arc::new(move || {
                            let s = s.clone();
                            Box::pin(async move { s.close().await })
                        }),
                    })
                })
            })),
        }
    }
}

// ---------------------------------------------------------------- outils

/// `short` : message d'erreur sur une ligne, 160 caractères au plus.
pub(crate) fn short(e: &str) -> String {
    js::slice_utf16(&jsre!(r"\s+").replace_all(e, " "), 160)
}

/// Fin d'une traduction lancée en tâche (une panique devient une erreur).
fn join_translation(
    result: Result<Result<(), CommentaryError>, tokio::task::JoinError>,
) -> Result<(), CommentaryError> {
    match result {
        Ok(r) => r,
        Err(e) => Err(CommentaryError::Other(format!(
            "traduction interrompue : {e}"
        ))),
    }
}

/// `COMMENTARY_TRANSLATE_AHEAD` (1 à 8) : tronçons traduits en même temps
/// avec le recouvrement. Un traducteur en ligne (MiniMax-M3 : une à quatre
/// minutes par tronçon) est bien plus lent que la transcription (une seconde
/// sur GPU) : un seul tronçon à la fois laissait la transcription attendre
/// (3 par défaut). Avec l'Ollama embarqué, les lots de tous les tronçons se
/// partagent ses places ([`lot_slots`]) : au-delà de 2, chaque tronçon
/// attendait les autres et sortait plus tard (2 par défaut). Chaque tronçon
/// est publié dès qu'il est traduit.
fn translate_ahead_for(cfg: &CommentaryConfig) -> usize {
    let def = if cfg.translate_provider == TranslateProvider::Ollama
        && cfg.translate_mode == ServiceMode::Embedded
    {
        2
    } else {
        3
    };
    std::env::var("COMMENTARY_TRANSLATE_AHEAD")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .map_or(def, |n| n.min(8))
}

/// `COMMENTARY_OVERLAP` (activé par défaut ; `0` le coupe) : le tronçon suivant
/// est transcrit pendant que le courant se traduit, au lieu d'attendre la fin
/// de sa traduction (le GPU de la transcription restait sinon inoccupé
/// pendant chaque lot envoyé au traducteur).
fn overlap_enabled() -> bool {
    std::env::var("COMMENTARY_OVERLAP").ok().as_deref() != Some("0")
}

/// Deux cartes explicitement séparées. Lecture unique par traduction, après
/// chargement des modèles, sans déduire la mémoire libre du nom de la carte.
fn room_for_dub(report: &str, whisper: u32, ollama: u32) -> bool {
    if whisper == ollama {
        return false;
    }
    let mut have_ollama = false;
    let mut have_room = false;
    for line in report.lines() {
        let mut cols = line.split(',').map(|s| s.trim().parse::<u32>().ok());
        if let (Some(Some(id)), Some(Some(total)), Some(Some(free))) =
            (cols.next(), cols.next(), cols.next())
        {
            have_ollama |= id == ollama;
            have_room |= id == whisper && total >= 11 * 1024 && free >= 8 * 1024;
        }
    }
    have_ollama && have_room
}

async fn check_dub_memory() -> bool {
    use crate::media::local_ai::cuda_device;
    let card = |var| cuda_device(var).and_then(|s| s.parse::<u32>().ok());
    let (Some(w), Some(o)) = (card("WHISPER_CUDA_DEVICE"), card("OLLAMA_CUDA_DEVICE")) else {
        return false;
    };
    if w == o || std::env::var("DUB_OVERLAP").as_deref() == Ok("0") {
        return false;
    }
    let mut cmd = tokio::process::Command::new("nvidia-smi");
    cmd.kill_on_drop(true).args([
        "--query-gpu=index,memory.total,memory.free",
        "--format=csv,noheader,nounits",
    ]);
    let limit = std::time::Duration::from_secs(2);
    match tokio::time::timeout(limit, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            room_for_dub(&String::from_utf8_lossy(&out.stdout), w, o)
        }
        _ => false,
    }
}

/// `maxLeadSec` : `COMMENTARY_MAX_LEAD_SEC`, avance maximale sur la lecture
/// (0 par défaut : aucune, la traduction va au bout du match d'une traite,
/// pour que les sous-titres soient complets au plus tôt).
fn max_lead_sec() -> f64 {
    match std::env::var("COMMENTARY_MAX_LEAD_SEC") {
        Ok(raw) if !raw.is_empty() => {
            let n = crate::api::js_number(&raw);
            if n.is_finite() && n >= 0.0 {
                n
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn chunk_audio(dir: &Path, p: &ChunkPlan) -> PathBuf {
    dir.join(format!("{}.ogg", chunk_name(p)))
}

/// Réglages de la transcription qui changent son résultat : une transcription
/// gardée n'est reprise que s'ils n'ont pas changé (sinon elle est refaite).
/// Le moteur d'abord (`parakeet` ou `whisper`, d'après le modèle qui a
/// réellement transcrit). Whisper `v3` : limite OpenMP respectée sur le
/// processeur ; Parakeet `v1` : précision (`PARAKEET_QUANTIZATION`) ; tous deux,
/// détection de la parole réglée pour le commentaire sportif. `|voix` : avec
/// les empreintes de voix des commentateurs (une transcription plus
/// ancienne, sans elles, est refaite).
pub fn asr_settings(model: &str) -> String {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let engine = if crate::media::commentary_ai::is_parakeet_model(model) {
        format!("parakeet|v1|quant={}", env("PARAKEET_QUANTIZATION"))
    } else {
        format!(
            "whisper|v3|beam={}|compute={}",
            crate::media::local_ai::whisper_beam_size(),
            env("WHISPER_COMPUTE_TYPE")
        )
    };
    format!(
        "{engine}|vad={},{},{}{}",
        env("WHISPER_VAD_THRESHOLD"),
        env("WHISPER_VAD_MIN_SILENCE_MS"),
        env("WHISPER_VAD_PAD_MS"),
        if crate::media::local_ai::voices_enabled() {
            if env("COMMENTARY_SEGMENTATION").trim() == "0" {
                "|voix"
            } else {
                "|voix-seg2"
            }
        } else {
            ""
        },
    )
}

fn chunk_json(dir: &Path, p: &ChunkPlan) -> PathBuf {
    dir.join(format!("{}.json", chunk_name(p)))
}

const ABORTED: &str = "travail interrompu";

/// Échec d'une étape : flux vidéo inaccessible (échec « reseau ») ou autre.
enum RunFail {
    Stream(String),
    Err(CommentaryError),
}

impl From<CommentaryError> for RunFail {
    fn from(e: CommentaryError) -> Self {
        RunFail::Err(e)
    }
}

fn io_err(e: std::io::Error) -> RunFail {
    RunFail::Err(CommentaryError::Other(e.to_string()))
}

fn db_err(e: String) -> CommentaryError {
    CommentaryError::Other(e)
}

/// Ligne en cache d'une traduction déjà faite (valable si l'anglais n'a pas changé).
#[derive(Debug, Clone, PartialEq)]
struct CacheLine {
    en: String,
    fr: String,
    untranslated: bool,
}

/// `translation.json` du dossier de travail.
#[derive(Debug, Clone, PartialEq)]
struct TranslationCache {
    model: String,
    /// seq → traduction (ordre des clés numériques de JavaScript).
    lines: BTreeMap<i64, CacheLine>,
}

impl TranslationCache {
    fn read(file: &Path, model: &str) -> TranslationCache {
        let empty = || TranslationCache {
            model: model.to_string(),
            lines: BTreeMap::new(),
        };
        let Some(v) = read_json(file).filter(|v| !v.is_null()) else {
            return empty();
        };
        let mut c = TranslationCache {
            model: js::str_or_empty(v.get("model")),
            lines: BTreeMap::new(),
        };
        if let Some(Value::Object(lines)) = v.get("lines") {
            for (k, l) in lines {
                let Ok(seq) = k.parse::<i64>() else { continue };
                c.lines.insert(
                    seq,
                    CacheLine {
                        en: js::str_or_empty(l.get("en")),
                        fr: js::str_or_empty(l.get("fr")),
                        untranslated: js::truthy(l.get("untranslated")),
                    },
                );
            }
        }
        if c.model != model {
            return empty();
        }
        c
    }

    fn to_json(&self) -> Value {
        let mut lines = Map::new();
        for (k, l) in &self.lines {
            lines.insert(
                k.to_string(),
                json!({ "en": l.en, "fr": l.fr, "untranslated": l.untranslated }),
            );
        }
        json!({ "model": self.model, "lines": lines })
    }
}

type MtShared = Shared<BoxFut<Result<Option<TranslatorSession>, CommentaryError>>>;

/// Rappel d'avancement d'un travail : (phase, fait, total).
type Report = Arc<dyn Fn(CommentaryPhase, f64, f64) + Send + Sync>;

/// État d'un travail, partagé avec les extractions anticipées.
struct RunCtx {
    svc: Commentary,
    deps: CommentaryDeps,
    cfg: CommentaryConfig,
    match_id: i64,
    ok_id: String,
    dir: PathBuf,
    signal: AbortSignal,
    total: usize,
    headers: SourceHeaders,
    stream: Mutex<StreamInfo>,
    done: Arc<Mutex<HashSet<usize>>>,
    report: Report,
    prompt: Option<String>,
    hotwords: Option<String>,
    track: CommentaryTrackMeta,
    started: Instant,
    first_publish: std::sync::OnceLock<f64>,
    cache: Mutex<TranslationCache>,
    cache_file: PathBuf,
    batches: AtomicUsize,
    leftover_ctx: TranslateContext,
    roster: RosterIndex,
    asr: Mutex<Option<Transcriber>>,
    mt: Mutex<Option<MtShared>>,
    /// Échecs du son seul (DASH) dans ce travail : au deuxième, on ne le retente plus.
    dash_failures: AtomicUsize,
    /// Lots en cours de traduction, tous tronçons confondus ([`lot_slots`]).
    lot_slots: Arc<tokio::sync::Semaphore>,
    /// Voix des commentateurs entendues dans le match (`voices.json`).
    voices: Mutex<VoiceRegistry>,
    voices_file: PathBuf,
}

/// Lots traduits en même temps sur l'ensemble des tronçons en cours. Ollama
/// ne sert que `OLLAMA_NUM_PARALLEL` (= `cfg.parallel`) requêtes à la fois et
/// met les autres en attente chez lui : avec trois tronçons d'avance, six lots
/// partaient pour deux places, et l'attente comptait dans le délai de la
/// requête (`TRANSLATE_TIMEOUT_MS`), au risque d'un faux « serveur
/// injoignable » qui arrête le travail. L'attente se fait donc ici, dans
/// l'ordre d'arrivée (les tronçons les plus anciens d'abord, publiés plus
/// tôt). Une API en ligne garde ses `parallel` lots par tronçon.
fn lot_slots(cfg: &CommentaryConfig) -> usize {
    let per_chunk = cfg.parallel.max(1);
    if cfg.translate_provider == TranslateProvider::Ollama {
        per_chunk
    } else {
        per_chunk * translate_ahead_for(cfg)
    }
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn mt_break(prev: &ChunkCue, cue: &ChunkCue) -> bool {
    if prev.speaker != cue.speaker || cue.seq != prev.seq + 1 {
        return true;
    }
    let gap = cue.start - prev.speech_end;
    // Un commentateur peut laisser l'action se dérouler au milieu
    // d'un groupe nominal. Avec « into the … paint », traduire « the »
    // avant de connaître le nom fait souvent choisir le mauvais genre.
    // Exiger une vraie continuation, sans changer les instants de lecture.
    gap > 0.8
        && !(gap <= 2.0
            && jsre!(r"\b(?:the|an?|his|her|their)\s*$", "i").is_match(&prev.text)
            && jsre!(r"^\s*[a-z]").is_match(&cue.text))
}

/// Une limite de lot ne doit pas séparer inutilement les deux moitiés
/// d'une phrase. Le moteur MT réunit au plus cinq sous-titres.
fn translation_lots(
    cues: &[ChunkCue],
    batch: usize,
    engine: TranslateEngine,
) -> Vec<std::ops::Range<usize>> {
    let mut lots = Vec::new();
    let mut from = 0;
    while from < cues.len() {
        let limit = from.saturating_add(batch.max(1)).min(cues.len());
        let end = if engine == TranslateEngine::Mt && limit < cues.len() {
            ((from + 1).max(limit.saturating_sub(4))..=limit)
                .rev()
                .find(|&i| {
                    mt_break(&cues[i - 1], &cues[i])
                        || crate::media::commentary_ai::sentence_end(&cues[i - 1].text)
                })
                .unwrap_or(limit)
        } else {
            limit
        };
        lots.push(from..end);
        from = end;
    }
    lots
}

impl RunCtx {
    fn check_aborted(&self) -> Result<(), CommentaryError> {
        if self.signal.is_aborted() {
            Err(CommentaryError::Other(ABORTED.into()))
        } else {
            Ok(())
        }
    }

    fn done_len(&self) -> f64 {
        locked(&self.done).len() as f64
    }

    /// `openMt` : traducteur démarré EN PARALLÈLE (Ollama et chargement du
    /// modèle), attendu au moment de traduire.
    fn open_mt(&self) -> MtShared {
        let mut g = locked(&self.mt);
        if let Some(m) = g.as_ref() {
            return m.clone();
        }
        let fut: BoxFut<Result<Option<TranslatorSession>, CommentaryError>> =
            match &self.deps.open_translator {
                Some(open) => {
                    let report = self.report.clone();
                    let f = open(
                        self.cfg.clone(),
                        self.signal.clone(),
                        Arc::new(move |d, t| report(CommentaryPhase::Preparation, d, t)),
                    );
                    let h = tokio::spawn(f);
                    Box::pin(async move {
                        match h.await {
                            Ok(r) => r.map(Some),
                            Err(e) => Err(CommentaryError::Other(e.to_string())),
                        }
                    })
                }
                None => Box::pin(async { Ok(None) }),
            };
        let shared = fut.shared();
        *g = Some(shared.clone());
        shared
    }

    async fn close_mt(&self) {
        let p = locked(&self.mt).take();
        if let Some(p) = p {
            if let Ok(Some(s)) = p.await {
                (s.close)().await;
            }
        }
    }

    async fn close_asr(&self) {
        let s = locked(&self.asr).take();
        if let Some(s) = s {
            (s.close)().await;
        }
    }

    /// Extrait l'audio d'un tronçon : toutes les sources du flux (téléchargement
    /// parallèle des segments, sinon ffmpeg sur le tronçon), puis une re-résolution.
    async fn extract(self: Arc<Self>, plan: ChunkPlan, out: PathBuf) -> Result<(), RunFail> {
        let mut last_err = String::new();
        let out_s = path_str(&out);
        // URL signée expirée pendant un long travail : on re-résout une fois.
        for round in 0..2 {
            if round == 1 {
                match (self.deps.resolve_stream)(self.ok_id.clone(), true).await {
                    Ok(s) => *locked(&self.stream) = s,
                    Err(e) => {
                        last_err = format!("résolution du flux : {}", short(&e));
                        break;
                    }
                }
            }
            // Son seul (DASH) : 7 fois moins de données que la vidéo HLS.
            let dash = locked(&self.stream)
                .dash_url
                .clone()
                .filter(|_| self.dash_failures.load(Ordering::SeqCst) < 2);
            if let (Some(ed), Some(mpd)) = (&self.deps.extract_dash, dash) {
                self.check_aborted()?;
                let req = ExtractRequest {
                    source_url: mpd,
                    start: plan.start,
                    length: plan.length,
                    out_file: out_s.clone(),
                    options: ExtractOptions {
                        headers: self.headers.clone(),
                        signal: Some(self.signal.clone()),
                        timeout: None,
                    },
                };
                match ed(req).await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        self.check_aborted()?;
                        self.dash_failures.fetch_add(1, Ordering::SeqCst);
                        eprintln!(
                            "[commentaires] son seul (DASH) indisponible ({}) : flux vidéo HLS",
                            short(&e)
                        );
                        last_err = short(&e);
                    }
                }
            }
            let sources = audio_sources(&locked(&self.stream));
            if sources.is_empty() {
                last_err = "aucune source audio (ni HLS ni MP4)".into();
                continue;
            }
            for url in sources.into_iter().take(3).map(|s| s.url) {
                self.check_aborted()?;
                let req = ExtractRequest {
                    source_url: url,
                    start: plan.start,
                    length: plan.length,
                    out_file: out_s.clone(),
                    options: ExtractOptions {
                        headers: self.headers.clone(),
                        signal: Some(self.signal.clone()),
                        timeout: None,
                    },
                };
                match (self.deps.extract)(req).await {
                    Ok(()) => return Ok(()),
                    Err(e) => last_err = short(&e),
                }
            }
        }
        Err(RunFail::Stream(format!(
            "tronçon {}/{} : {last_err}",
            plan.index + 1,
            self.total
        )))
    }

    /// Un ancien fichier sans segmentation ne doit pas bloquer le
    /// préchargement de l'audio quand on relance un match.
    fn cached_transcript(&self, path: &Path) -> Option<Value> {
        let v = read_json(path)?;
        // Accepter aussi le modèle de repli de la session en cours.
        let opened = locked(&self.asr).as_ref().and_then(|a| a.model.clone());
        let model = v.get("model").and_then(Value::as_str).unwrap_or_default();
        let valid = (model == self.cfg.transcribe_model || Some(model) == opened.as_deref())
            && v.get("asr").and_then(Value::as_str) == Some(asr_settings(model).as_str())
            && js::truthy(v.get("transcript"));
        valid.then_some(v)
    }

    /// Transcription d'un tronçon : cache, sinon extraction (si besoin) puis Whisper.
    async fn transcribe_chunk(
        self: &Arc<Self>,
        plan: &ChunkPlan,
        prefetched: &mut HashMap<usize, tokio::task::JoinHandle<Result<(), RunFail>>>,
    ) -> Result<Transcript, RunFail> {
        let cache_json = chunk_json(&self.dir, plan);
        if let Some(v) = self.cached_transcript(&cache_json) {
            return Ok(parse_verbose_json(&v["transcript"]));
        }
        let audio = chunk_audio(&self.dir, plan);
        // Sur un premier tronçon, le chargement du modèle peut masquer
        // l'attente du flux. Aucun des deux ne démarre sur un cache valide.
        let prepare_audio = async {
            if let Some(pending) = prefetched.remove(&plan.index) {
                let _ = pending.await; // un échec est retenté ci-dessous
            }
            if !audio.exists() {
                (self.report)(
                    CommentaryPhase::Extraction,
                    self.done_len(),
                    self.total as f64,
                );
                self.clone().extract(*plan, audio.clone()).await?;
            }
            self.check_aborted()?;
            Ok::<(), RunFail>(())
        };
        let prepare_asr = async {
            let asr = locked(&self.asr).clone();
            let asr = match asr {
                Some(a) => a,
                None => {
                    (self.report)(CommentaryPhase::Preparation, 0.0, 0.0);
                    let a = match &self.deps.open_transcriber {
                        Some(open) => open(self.cfg.clone(), self.signal.clone()).await?,
                        None => remote_transcriber(self.cfg.clone(), self.deps.transcribe.clone()),
                    };
                    *locked(&self.asr) = Some(a.clone());
                    a
                }
            };
            Ok::<_, RunFail>(asr)
        };
        let asr = if overlap_enabled() && self.cfg.transcribe_mode == ServiceMode::Embedded {
            let (audio_ready, asr) = tokio::join!(prepare_audio, prepare_asr);
            audio_ready?;
            asr?
        } else {
            prepare_audio.await?;
            prepare_asr.await?
        };
        (self.report)(
            CommentaryPhase::Transcription,
            self.done_len(),
            self.total as f64,
        );
        let audio_s = path_str(&audio);
        let t0 = std::time::Instant::now();
        let recognize = (asr.transcribe)(
            audio_s.clone(),
            self.prompt.clone(),
            self.signal.clone(),
            self.hotwords.clone(),
        );
        let energy = async {
            match &self.deps.envelope {
                Some(f) => f(audio_s, self.signal.clone()).await,
                None => None,
            }
        };
        let (mut transcript, env) = if overlap_enabled() {
            let (transcript, env) = tokio::join!(recognize, energy);
            (transcript?, env)
        } else {
            (recognize.await?, energy.await)
        };
        println!(
            "[commentaires] match {} tronçon {}/{} : transcrit en {:.1} s",
            self.match_id,
            plan.index + 1,
            self.total,
            t0.elapsed().as_secs_f64()
        );
        self.check_aborted()?;
        if let Some(env) = env {
            transcript = with_energy(&transcript, &env);
        }
        // Modèle qui a réellement transcrit (repli éventuel sur Whisper turbo).
        let model = asr.model.as_deref().unwrap_or(&self.cfg.transcribe_model);
        write_json(
            &cache_json,
            &json!({ "model": model, "asr": asr_settings(model), "transcript": transcript.to_json() }),
        )
        .map_err(io_err)?;
        let _ = std::fs::remove_file(&audio); // transcrit : l'audio du tronçon ne sert plus
        Ok(transcript)
    }

    /// Chaque mot du tronçon annoté du commentateur qui le dit (n° de voix,
    /// le même sur tout le match) ; registre gardé sur disque.
    fn label_voices(&self, plan: &ChunkPlan, t: Transcript) -> Transcript {
        if t.voices.is_empty() {
            return t;
        }
        let mut reg = locked(&self.voices);
        let before = reg.len();
        let labels = reg.label_chunk(plan.index, &t.voices);
        if let Err(e) = write_json(&self.voices_file, &reg.to_json()) {
            eprintln!("[commentaires] voix des commentateurs non gardées : {e}");
        }
        if reg.len() > before {
            println!(
                "[commentaires] match {} tronçon {}/{} : {} voix de commentateur(s) reconnue(s) jusqu'ici",
                self.match_id,
                plan.index + 1,
                self.total,
                reg.len()
            );
        }
        with_voices(&t, &labels)
    }

    /// `needsTranslation` : ligne pas en cache, changée, ou restée en anglais.
    fn needs_translation(&self, c: &ChunkCue) -> bool {
        match locked(&self.cache).lines.get(&c.seq) {
            None => true,
            Some(t) => t.en != c.text || t.untranslated,
        }
    }

    /// Traduit et publie les sous-titres d'un tronçon.
    async fn translate_and_publish(
        &self,
        plan: &ChunkPlan,
        cues: Vec<ChunkCue>,
    ) -> Result<(), CommentaryError> {
        let t0 = std::time::Instant::now();
        let n = cues.len();
        let r = self.translate_and_publish_inner(plan, cues).await;
        if r.is_ok() {
            println!(
                "[commentaires] match {} tronçon {}/{} : {n} ligne(s) traduite(s) en {:.1} s",
                self.match_id,
                plan.index + 1,
                self.total,
                t0.elapsed().as_secs_f64()
            );
        }
        r
    }

    async fn translate_and_publish_inner(
        &self,
        plan: &ChunkPlan,
        cues: Vec<ChunkCue>,
    ) -> Result<(), CommentaryError> {
        let todo_all = cues.iter().filter(|c| self.needs_translation(c)).count();
        if todo_all > 0 {
            self.open_mt().await?;
        }
        if !cues.is_empty() {
            (self.report)(
                CommentaryPhase::Traduction,
                self.done_len(),
                self.total as f64,
            );
        }
        // Contexte du premier lot : les sous-titres déjà publiés juste avant ce tronçon.
        let context_lines = self.cfg.context_lines();
        let before = if context_lines > 0 && todo_all > 0 {
            let first = &cues[0];
            self.svc.context_before(
                self.match_id,
                &self.cfg,
                first.start,
                first.speaker.map(i64::from),
            )?
        } else {
            Vec::new()
        };
        let lots = translation_lots(&cues, self.cfg.batch, self.cfg.translate_engine);
        let next_batch = Mutex::new(0usize);
        // Lots indépendants : `cfg.parallel` lots partent en même temps.
        let worker = || async {
            loop {
                let range = {
                    let mut n = locked(&next_batch);
                    if *n >= lots.len() {
                        break;
                    }
                    let range = lots[*n].clone();
                    *n += 1;
                    range
                };
                self.check_aborted()?;
                let k = range.start;
                let lot = &cues[range];
                self.batches.fetch_add(1, Ordering::SeqCst);
                let todo: Vec<&ChunkCue> =
                    lot.iter().filter(|c| self.needs_translation(c)).collect();
                if todo.is_empty() {
                    continue;
                }
                let mut context = Vec::new();
                if context_lines > 0 {
                    let prior = before.len().saturating_sub(context_lines.saturating_sub(k));
                    context.extend_from_slice(&before[prior..]);
                    let from = k.saturating_sub(context_lines);
                    context.extend(cues[from..k].iter().map(|c| c.text.clone()));
                }
                let lines = todo
                    .iter()
                    .map(|c| TranslateLine {
                        i: c.seq,
                        en: c.text.clone(),
                        strong: c.emphasis.is_some_and(|e| e >= 2),
                    })
                    .collect();
                let permit = self
                    .lot_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|e| CommentaryError::Other(e.to_string()))?;
                self.check_aborted()?;
                // La place du lot : rendue par la traduction avant ses reprises
                // et ses phrases à part, qui en prennent chacune une (R18).
                let mut lot_ctx = self.leftover_ctx.clone();
                if self.cfg.translate_engine == TranslateEngine::Mt {
                    let mut prev = k.checked_sub(1).map(|p| &cues[p]);
                    for &cue in &todo {
                        if prev.is_some_and(|p| mt_break(p, cue))
                            || (prev.is_none() && cue.seq != lot[0].seq)
                        {
                            lot_ctx.mt_breaks.push(cue.seq);
                        }
                        prev = Some(cue);
                    }
                }
                let held = Arc::new(Mutex::new(Some(permit)));
                lot_ctx.held = Some(held.clone());
                let res = (self.deps.translate)(lines, context, self.cfg.clone(), lot_ctx).await?;
                // La place reste tenue jusqu'ici, sauf si la traduction l'a rendue.
                drop(held);
                let written = {
                    // Écrit sous le verrou : deux lots (ou deux tronçons) qui
                    // finissent ensemble ne s'écrasent pas avec un état plus ancien.
                    let mut cache = locked(&self.cache);
                    for r in res {
                        if let Some(c) = todo.iter().find(|x| x.seq == r.i) {
                            cache.lines.insert(
                                c.seq,
                                CacheLine {
                                    en: c.text.clone(),
                                    fr: r.fr,
                                    untranslated: r.untranslated,
                                },
                            );
                        }
                    }
                    write_json(&self.cache_file, &cache.to_json())
                };
                written.map_err(|e| CommentaryError::Other(e.to_string()))?;
            }
            Ok::<(), CommentaryError>(())
        };
        let n = self.cfg.parallel.min(lots.len());
        futures_util::future::try_join_all((0..n).map(|_| worker())).await?;
        let rows: Vec<CueInput> = {
            let cache = locked(&self.cache);
            cues.iter()
                .map(|c| {
                    let t = cache.lines.get(&c.seq);
                    let translated = t.filter(|t| t.en == c.text && !t.untranslated);
                    CueInput {
                        seq: c.seq,
                        start_ts: c.start,
                        end_ts: c.end,
                        speech_end_ts: c.speech_end,
                        text_en: c.text.clone(),
                        text_fr: translated.map_or_else(|| c.text.clone(), |t| t.fr.clone()),
                        untranslated: translated.is_none(),
                        emphasis: c.emphasis.map_or(0.0, f64::from),
                        speaker: c.speaker,
                    }
                })
                .collect()
        };
        let chunk = PublishedChunk {
            idx: plan.index,
            keep_from: plan.keep_from,
            keep_to: plan.keep_to,
        };
        self.svc
            .db()
            .with(|c| cdb::publish_commentary_chunk(c, self.match_id, &self.track, chunk, &rows))
            .map_err(db_err)?;
        locked(&self.done).insert(plan.index);
        let first = self.first_publish.set(self.started.elapsed().as_secs_f64());
        if first.is_ok()
            && overlap_enabled()
            && self.cfg.transcribe_mode == ServiceMode::Embedded
            && self.cfg.transcribe_model == crate::media::commentary_ai::DEFAULT_TRANSCRIBE_MODEL
            && check_dub_memory().await
        {
            let mut st = self.svc.st();
            if let Some(r) = st
                .running
                .as_mut()
                .filter(|r| r.job.match_id == self.match_id)
            {
                r.dub_parallel = true;
            }
        }
        (self.report)(
            CommentaryPhase::Traduction,
            self.done_len(),
            self.total as f64,
        );
        Ok(())
    }
}

/// Durée de vie des effectifs ESPN gardés en cache (12 h).
const TEAM_PEOPLE_MAX_AGE_MS: i64 = 12 * 3_600_000;

impl Commentary {
    fn context_before(
        &self,
        match_id: i64,
        cfg: &CommentaryConfig,
        start: f64,
        speaker: Option<i64>,
    ) -> Result<Vec<String>, CommentaryError> {
        self.db()
            .with(|db| {
                if cfg.translate_engine == TranslateEngine::Chat {
                    return cdb::commentary_cues_before(
                        db,
                        match_id,
                        start,
                        cfg.context_lines(),
                        None,
                    );
                }
                let previous = cdb::previous_cue(db, match_id, start)?;
                Ok(previous
                    .filter(|p| {
                        p.speaker == speaker
                            && p.speech_end_ts.is_some_and(|end| start - end <= 0.8)
                    })
                    .map(|p| vec![p.text_en])
                    .unwrap_or_default())
            })
            .map_err(db_err)
    }

    /// Noms du match : feuille de stats, effectifs complets et entraîneurs des
    /// deux équipes (ESPN, gardés 12 h ; une panne n'empêche rien), puis les
    /// « noms à respecter » des Paramètres (commentateurs, surnoms…).
    async fn match_people(
        &self,
        match_id: i64,
        m: &super::MatchRow,
        deps: &CommentaryDeps,
    ) -> Vec<String> {
        let mut out = self.roster_names(match_id);
        let add = |names: Vec<String>, out: &mut Vec<String>| {
            for n in names {
                if !n.is_empty() && !out.contains(&n) {
                    out.push(n);
                }
            }
        };
        if let Some(fetch) = &deps.team_people {
            let team = |abbr: String| async move {
                let key = format!("espn-roster:{}", abbr.to_uppercase());
                let cached = self
                    .db()
                    .with(|c| crate::db::kv_get(c, &key, Some(TEAM_PEOPLE_MAX_AGE_MS)))
                    .ok()
                    .flatten()
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok());
                match cached {
                    Some(n) => n,
                    None => match fetch(abbr.clone()).await {
                        Ok(n) => {
                            let _ = self.db().with(|c| crate::db::kv_set(c, &key, &json!(n)));
                            n
                        }
                        Err(e) => {
                            eprintln!(
                                "[commentaires] effectif {abbr} indisponible (ESPN) : {}",
                                short(&e)
                            );
                            Vec::new()
                        }
                    },
                }
            };
            let (home, away) = tokio::join!(team(m.home_abbr.clone()), team(m.away_abbr.clone()));
            add(home, &mut out);
            add(away, &mut out);
        }
        add(crate::settings::extra_names(&self.settings()), &mut out);
        out
    }

    /// Effectif du match (feuille de stats), sans doublon ni nom vide.
    fn roster_names(&self, match_id: i64) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self
            .db()
            .with(|c| crate::db::player_stats(c, match_id))
            .unwrap_or_default()
        {
            if let Value::String(n) = &p.player_name {
                if !n.is_empty() && !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }

    /// `networkOutcome` : flux vidéo inaccessible (aucun son extrait).
    fn network_outcome(&self, detail: &str, match_id: i64) -> CommentaryOutcome {
        let rec = self.record(match_id);
        let prev = match &rec {
            Some(r) if super::quick_retry(r.kind) => r.net_failures.unwrap_or(0.0),
            _ => 0.0,
        };
        let wait = js::round(super::network_backoff_ms_f(prev + 1.0) / 60_000.0);
        CommentaryOutcome::failed(
            FailureKind::Reseau,
            format!(
                "Flux vidéo inaccessible : l'audio n'a pas pu être extrait ({detail}). Problème réseau, pas de contenu : nouvel essai automatique dans ~{} min.",
                crate::jsval::js_number_string(wait)
            ),
        )
    }

    /// `translateLeftovers` : rattrapage des sous-titres publiés restés en
    /// anglais, ligne par ligne (avec les lignes qui précèdent pour le sens),
    /// y compris celles ratées pendant ce travail : une ligne seule, avec son
    /// contexte, passe souvent là où son lot avait échoué. Une fois au bout, le
    /// rattrapage est noté pour la piste. Rend le nombre de lignes traduites.
    async fn translate_leftovers(
        &self,
        match_id: i64,
        cfg: &CommentaryConfig,
        deps: &CommentaryDeps,
        o: &TranslateContext,
        on_progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<usize, CommentaryError> {
        let rows: Vec<_> = self
            .db()
            .with(|c| cdb::untranslated_commentary_cues(c, match_id))
            .map_err(db_err)?;
        let mut fixed = 0;
        for (k, c) in rows.iter().enumerate() {
            if crate::media::abort::is_aborted(o.signal.as_ref()) {
                return Err(CommentaryError::Other(ABORTED.into()));
            }
            on_progress(k as f64);
            let context = if cfg.context_lines() == 0 {
                Vec::new()
            } else {
                self.context_before(match_id, cfg, c.start_ts, c.speaker)?
            };
            // « Retraduire ce passage » : la ligne garde son ancienne
            // traduction, donnée au modèle comme celle à ne pas refaire, et
            // remise en place si rien de mieux ne sort.
            let previous = Some(js::trim(&c.text_fr).to_string())
                .filter(|fr| !fr.is_empty() && fr != js::trim(&c.text_en));
            let mut line_ctx = o.clone();
            line_ctx.previous = previous.clone();
            let res = (deps.translate)(
                vec![TranslateLine {
                    i: c.seq,
                    en: c.text_en.clone(),
                    strong: c.emphasis >= 2,
                }],
                context,
                cfg.clone(),
                line_ctx,
            )
            .await;
            let res = match res {
                Ok(r) => r,
                Err(e) => {
                    // Service en panne : les lignes signalées restantes
                    // retrouvent leur traduction au lieu de disparaître.
                    for c in &rows[k..] {
                        let fr = js::trim(&c.text_fr);
                        if !fr.is_empty() && fr != js::trim(&c.text_en) {
                            let _ = self.db().with(|db| {
                                cdb::set_commentary_cue_translation(db, match_id, c.seq, fr)
                            });
                        }
                    }
                    return Err(e);
                }
            };
            let new_fr = res
                .first()
                .filter(|r| r.i == c.seq && !r.untranslated && !js::trim(&r.fr).is_empty())
                .map(|r| r.fr.clone());
            if new_fr.is_some() {
                fixed += 1;
            }
            if let Some(fr) = new_fr.or(previous) {
                self.db()
                    .with(|db| cdb::set_commentary_cue_translation(db, match_id, c.seq, &fr))
                    .map_err(db_err)?;
            }
        }
        if let Some(t) = self.track(match_id).filter(|t| t.complete != 0) {
            let v = json!({ "okId": t.ok_id, "model": t.translate_model });
            if let Err(e) = self
                .db()
                .with(|db| crate::db::kv_set(db, &format!("commentary-leftovers:{match_id}"), &v))
            {
                eprintln!("[commentaires] rattrapage non noté : {e}");
            }
        }
        if !rows.is_empty() {
            println!(
                "[commentaires] match {match_id} : {fixed}/{} ligne(s) restée(s) en anglais traduite(s)",
                rows.len()
            );
        }
        Ok(fixed)
    }

    /// `runCommentary` : un travail complet (voir le module). `ctl` : pilotage
    /// par la file ([`CommentaryControl::run_to_end`] : jusqu'au bout).
    pub async fn run_commentary(
        &self,
        job: &Job,
        progress: ProgressFn,
        signal: AbortSignal,
        deps: &CommentaryDeps,
        ctl: &CommentaryControl,
    ) -> Result<CommentaryOutcome, CommentaryError> {
        let t0 = Instant::now();
        let cfg = self.config();
        if let Some(r) = &cfg.disabled_reason {
            return Ok(CommentaryOutcome::failed(
                FailureKind::Erreur,
                format!("Traduction des commentaires inactive : {r}"),
            ));
        }
        let Some(m) = self
            .get_match(job.match_id)
            .filter(|m| ok_id_of(m).is_some())
        else {
            return Err(CommentaryError::Other("pas de replay".into()));
        };
        let ok_id = ok_id_of(&m).unwrap_or_default().to_string();
        // Noms du match (feuille de stats, effectifs et entraîneurs, noms des
        // Paramètres) : corrigent les noms écorchés par la transcription.
        let roster_list = self.match_people(job.match_id, &m, deps).await;
        let roster = roster_index(&roster_list);
        let lot_slots = Arc::new(tokio::sync::Semaphore::new(lot_slots(&cfg)));
        let leftover_ctx = TranslateContext {
            mt_cache: Some(Arc::default()),
            slots: Some(lot_slots.clone()),
            match_label: Some(format!("{} @ {}", m.away_name, m.home_name)),
            roster: Some(roster.clone()),
            signal: Some(signal.clone()),
            stats: Some(Arc::new(TranslateStats::default())),
            ..Default::default()
        };
        let stats = leftover_ctx.stats.clone();

        // Piste déjà complète pour ce replay, sans relance forcée : seulement le
        // rattrapage des lignes restées en anglais (ni flux vidéo, ni Whisper).
        let prev_track = self.track(job.match_id);
        if !job.force
            && prev_track
                .as_ref()
                .is_some_and(|t| t.complete == 1 && t.ok_id == ok_id && t.cues > 0)
        {
            let total = self
                .db()
                .with(|c| cdb::untranslated_commentary_cues(c, job.match_id))
                .map_err(db_err)?
                .len() as f64;
            let mut mt: Option<TranslatorSession> = None;
            let res = async {
                if total > 0.0 {
                    if let Some(open) = &deps.open_translator {
                        let p = progress.clone();
                        mt = Some(
                            open(
                                cfg.clone(),
                                signal.clone(),
                                Arc::new(move |d, t| {
                                    p(CommentaryProgress {
                                        phase: CommentaryPhase::Preparation,
                                        done: d,
                                        total: t,
                                        available_until: None,
                                    })
                                }),
                            )
                            .await?,
                        );
                    }
                }
                let p = progress.clone();
                let fixed = self
                    .translate_leftovers(job.match_id, &cfg, deps, &leftover_ctx, &move |d| {
                        p(CommentaryProgress {
                            phase: CommentaryPhase::Traduction,
                            done: d,
                            total,
                            available_until: None,
                        })
                    })
                    .await?;
                Ok(CommentaryOutcome::ok(format!(
                    "rattrapage : {fixed}/{} ligne(s) restée(s) en anglais traduite(s)",
                    crate::jsval::js_number_string(total)
                )))
            }
            .await;
            if let Some(mt) = mt {
                (mt.close)().await;
            }
            return res;
        }

        let dir = work_dir(&ok_id);
        std::fs::create_dir_all(&dir).map_err(|e| CommentaryError::Other(e.to_string()))?;

        let stream = match (deps.resolve_stream)(ok_id.clone(), false).await {
            Ok(s) => s,
            // Vidéo supprimée : rien à retenter toutes les 15 min ; la synchro
            // des vidéos en trouvera peut-être une autre.
            Err(e) if e.starts_with(crate::okru::DELETED_MSG) => {
                return Ok(CommentaryOutcome::failed(
                    FailureKind::Contenu,
                    format!(
                        "{e} : traduction impossible tant qu'une autre vidéo n'est pas trouvée."
                    ),
                ));
            }
            Err(e) => {
                return Ok(self
                    .network_outcome(&format!("résolution du flux : {}", short(&e)), job.match_id))
            }
        };
        let duration = crate::ingest_db::video_duration(&m)
            .or(stream.duration)
            .unwrap_or(0.0);
        if duration == 0.0 || duration.is_nan() {
            return Err(CommentaryError::Other("durée de la vidéo inconnue".into()));
        }
        // Une piste commencée garde son découpage ; une nouvelle prend le réglage actuel.
        let chunk_sec = match &prev_track {
            Some(p)
                if p.complete == 0
                    && p.ok_id == ok_id
                    && p.transcribe_model == cfg.transcribe_model
                    && p.translate_model == cfg.translate_model
                    && p.chunk_sec.is_some_and(|c| c != 0.0 && !c.is_nan()) =>
            {
                p.chunk_sec.unwrap_or_default()
            }
            _ => f64::from(cfg.chunk_sec),
        };
        let plans = Arc::new(super::plan_chunks(duration, chunk_sec, None));
        let total = plans.len();
        // Prompt Whisper (équipes + effectifs) seulement sur demande.
        let prompt = (std::env::var("WHISPER_PROMPT").ok().as_deref() == Some("1"))
            .then(|| whisper_prompt(&m.home_name, &m.away_name, &roster_list));
        // L'effectif est aussi donné à Whisper (« hotwords »).
        let hotwords = (std::env::var("WHISPER_HOTWORDS").ok().as_deref() != Some("0")
            && !roster_list.is_empty())
        .then(|| roster_list.join(", "));
        let track = CommentaryTrackMeta {
            ok_id: ok_id.clone(),
            transcribe_model: cfg.transcribe_model.clone(),
            translate_model: cfg.translate_model.clone(),
            chunk_sec: Some(chunk_sec),
            chunks_total: Some(total as f64),
        };
        // Relance explicite d'une piste complète : on repart de zéro ; sinon reprise.
        let fresh = job.force && self.track(job.match_id).is_some_and(|t| t.complete == 1);
        let done = self
            .db()
            .with(|c| cdb::open_commentary_track(c, job.match_id, &track, fresh))
            .map_err(db_err)?;
        let done_at_start = done.len();
        let done = Arc::new(Mutex::new(done));

        let cache_file = dir.join("translation.json");
        // Voix des commentateurs : reprises avec la piste, oubliées à une relance explicite.
        let voices_file = dir.join("voices.json");
        let voices = if fresh {
            VoiceRegistry::default()
        } else {
            read_json(&voices_file)
                .map(|v| VoiceRegistry::from_json(&v))
                .unwrap_or_default()
        };
        // Relance explicite : tout est retraduit (seule la transcription est reprise).
        let cache = if fresh {
            TranslationCache::read(Path::new(""), &cfg.translate_model)
        } else {
            TranslationCache::read(&cache_file, &cfg.translate_model)
        };

        let report: Report = {
            let (plans, done, target, progress) = (
                plans.clone(),
                done.clone(),
                ctl.target.clone(),
                progress.clone(),
            );
            Arc::new(move |phase, d, tot| {
                let snapshot = locked(&done).clone();
                let until = covered_from(&plans, &snapshot, target(), duration);
                progress(CommentaryProgress {
                    phase,
                    done: d,
                    total: tot,
                    available_until: (until > 0.0).then_some(until),
                })
            })
        };

        let ctx = Arc::new(RunCtx {
            svc: self.clone(),
            deps: deps.clone(),
            cfg: cfg.clone(),
            match_id: job.match_id,
            ok_id: ok_id.clone(),
            dir: dir.clone(),
            signal: signal.clone(),
            total,
            headers: SourceHeaders {
                user_agent: Some(crate::http::BROWSER_UA.into()),
                referer: Some(crate::okru::OK_REFERER.into()),
            },
            stream: Mutex::new(stream),
            done: done.clone(),
            report: report.clone(),
            prompt,
            hotwords,
            track,
            started: t0,
            first_publish: std::sync::OnceLock::new(),
            cache: Mutex::new(cache),
            cache_file,
            batches: AtomicUsize::new(0),
            leftover_ctx: leftover_ctx.clone(),
            roster,
            asr: Mutex::new(None),
            mt: Mutex::new(None),
            dash_failures: AtomicUsize::new(0),
            lot_slots,
            voices: Mutex::new(voices),
            voices_file,
        });
        // Extraction anticipée du tronçon suivant pendant que le GPU traite le courant.
        let mut prefetched: HashMap<usize, tokio::task::JoinHandle<Result<(), RunFail>>> =
            HashMap::new();

        // Traductions en cours (les plus anciennes devant), pendant que les
        // tronçons suivants se transcrivent : jusqu'à `translate_ahead_for` à la fois.
        type Inflight = std::collections::VecDeque<(
            usize,
            tokio::task::JoinHandle<Result<(), CommentaryError>>,
        )>;
        let mut inflight: Inflight = Inflight::new();
        let ahead = translate_ahead_for(&ctx.cfg);
        // Tronçons faits, plus ceux en cours de traduction (jamais choisis deux fois).
        let taken = |inflight: &Inflight| {
            let mut d = locked(&done).clone();
            for (i, _) in inflight {
                d.insert(*i);
            }
            d
        };
        let outcome: Result<bool, RunFail> = async {
            let mut paused = false;
            loop {
                ctx.check_aborted()?;
                let plan = next_chunk(&plans, &taken(&inflight), (ctl.target)()).copied();
                let Some(plan) = plan else { break };
                if !(ctl.keep_going)() {
                    paused = true;
                    break;
                }
                // Assez d'avance sur la lecture : on attend que le spectateur avance.
                let target = (ctl.target)();
                let lead = max_lead_sec();
                if lead > 0.0
                    && ctl.playing.as_ref().is_some_and(|p| p())
                    && covered_from(&plans, &taken(&inflight), target, duration) - target >= lead
                {
                    pause(env_num_or("COMMENTARY_LEAD_POLL_MS", 5_000.0), &signal).await;
                    continue;
                }
                drop(ctx.open_mt());
                // Pendant ce tronçon, l'audio du suivant probable se télécharge.
                let mut with_current = taken(&inflight);
                with_current.insert(plan.index);
                if let Some(next) = next_chunk(&plans, &with_current, (ctl.target)()).copied() {
                    if let Entry::Vacant(slot) = prefetched.entry(next.index) {
                        let file = chunk_audio(&dir, &next);
                        let cache = chunk_json(&dir, &next);
                        if !file.exists() && ctx.cached_transcript(&cache).is_none() {
                            slot.insert(tokio::spawn(ctx.clone().extract(next, file)));
                        }
                    }
                }
                let transcript = ctx.transcribe_chunk(&plan, &mut prefetched).await?;
                let transcript = ctx.label_voices(&plan, transcript);
                let cues: Vec<ChunkCue> = chunk_cues(&plan, &transcript, ctx.prompt.as_deref())
                    .into_iter()
                    .map(|c| ChunkCue {
                        text: fix_roster_names(&c.text, &ctx.roster),
                        ..c
                    })
                    .collect();
                // Conserver les handles pour l'annulation, mais libérer la
                // première place disponible, même si le premier lot est lent.
                while !inflight.is_empty()
                    && (inflight.len() >= ahead || inflight.iter().any(|(_, h)| h.is_finished()))
                {
                    let pending = inflight.iter_mut().map(|(_, h)| h);
                    let (result, pos, _) = futures_util::future::select_all(pending).await;
                    inflight.remove(pos);
                    join_translation(result)?;
                }
                if overlap_enabled() {
                    let c = ctx.clone();
                    inflight.push_back((
                        plan.index,
                        tokio::spawn(async move { c.translate_and_publish(&plan, cues).await }),
                    ));
                } else {
                    ctx.translate_and_publish(&plan, cues).await?;
                }
            }
            while let Some((_, h)) = inflight.pop_front() {
                join_translation(h.await)?;
            }
            // Piste complète : seconde passe sur les lignes restées en anglais
            // (ratées pendant ce travail ou un précédent), une à une, pendant
            // que le traducteur est chargé.
            if !paused {
                let left = self
                    .db()
                    .with(|c| cdb::untranslated_commentary_cues(c, job.match_id))
                    .map_err(db_err)?
                    .len();
                if left > 0 {
                    ctx.open_mt().await?;
                }
                let r = report.clone();
                self.translate_leftovers(job.match_id, &cfg, deps, &leftover_ctx, &move |d| {
                    r(CommentaryPhase::Traduction, d, left as f64)
                })
                .await?;
            }
            Ok(paused)
        }
        .await;
        // Arrêt sur erreur ou interruption : les traductions en cours ne survivent pas au travail.
        for (_, h) in inflight.drain(..) {
            h.abort();
            let _ = h.await;
        }
        for (_, h) in prefetched.drain() {
            let _ = h.await;
        }
        if overlap_enabled() {
            tokio::join!(ctx.close_asr(), ctx.close_mt());
        } else {
            ctx.close_asr().await;
            ctx.close_mt().await;
        }
        // Bilan du travail, même interrompu ou en échec : c'est lui qui dit
        // où part le temps (débit du modèle, reprises, prompt réévalué).
        let done_now = locked(&done).len().saturating_sub(done_at_start);
        if let Some(sum) = stats.as_ref().and_then(|s| s.summary()) {
            let secs = t0.elapsed().as_secs_f64().max(1.0);
            println!(
                "[commentaires] match {} : bilan — {done_now} tronçon(s) en {:.0} s, soit {:.1} fois la vitesse de lecture ; traduction : {sum}",
                job.match_id,
                secs,
                done_now as f64 * chunk_sec / secs,
            );
        }
        // Bilan gardé par match (dernier travail qui a traduit au moins un
        // tronçon), avec les réglages en vigueur : c'est ce que montre
        // « Vitesse de traduction » dans les Paramètres.
        if let Some(st) = stats
            .as_ref()
            .filter(|s| done_now > 0 && s.summary().is_some())
        {
            let secs = t0.elapsed().as_secs_f64().max(1.0);
            let tuning = crate::media::commentary_ai::translate_tuning();
            let local = cfg.translate_provider == TranslateProvider::Ollama;
            let v = json!({
                "label": leftover_ctx.match_label,
                "translateModel": cfg.translate_model,
                "transcribeModel": cfg.transcribe_model,
                "parallel": cfg.parallel,
                "prompt": if tuning.short_prompt { "court" } else { "complet" },
                "compact": local && tuning.compact,
                "numCtx": local.then(|| crate::media::local_ai::translation_context(&cfg)),
                "gpu": if cfg.translate_mode == ServiceMode::Embedded {
                    crate::media::local_ai::last_gpu_usage()
                } else {
                    None
                },
                "firstChunkSeconds": ctx.first_publish.get(),
                "chunks": done_now,
                "chunksTotal": total,
                "seconds": secs.round(),
                "speed": (done_now as f64 * chunk_sec / secs * 10.0).round() / 10.0,
                "finished": matches!(outcome, Ok(false)),
                "stats": st.to_json(),
            });
            if let Err(e) = self
                .db()
                .with(|c| crate::db::kv_set(c, &cdb::translation_run_key(job.match_id), &v))
            {
                eprintln!("[commentaires] bilan non gardé : {e}");
            }
        }
        let paused = match outcome {
            Ok(p) => p,
            Err(RunFail::Stream(msg)) => return Ok(self.network_outcome(&msg, job.match_id)),
            Err(RunFail::Err(e)) => return Err(e),
        };

        let minutes = js::max(1.0, js::round(t0.elapsed().as_millis() as f64 / 60_000.0));
        if paused {
            return Ok(CommentaryOutcome::paused(format!(
                "en pause ({}/{total} tronçons traduits) : plus personne ne regarde, ou hors de la fenêtre de pré-traduction",
                locked(&done).len()
            )));
        }
        let t = self.track(job.match_id);
        let Some(t) = t.filter(|t| t.cues != 0) else {
            return Ok(CommentaryOutcome::failed(
                FailureKind::Contenu,
                "Aucune parole détectée dans le replay (transcription vide après filtrage)",
            ));
        };
        // Son effacé du dossier de travail ; les transcriptions (petits .json)
        // restent : une traduction relancée (« Relancer la traduction », après
        // un changement de modèle…) ne refait pas la transcription.
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                let kept = name.ends_with(".json") && e.path().is_file();
                if !kept {
                    let p = e.path();
                    let _ = std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p));
                }
            }
        }
        Ok(CommentaryOutcome::ok(format!(
            "{} sous-titres traduits{} ; {total} tronçon(s), {} lot(s) ; {} + {} ; {} min",
            t.cues,
            if t.untranslated != 0 {
                format!(" ({} sans traduction, non affichés)", t.untranslated)
            } else {
                String::new()
            },
            ctx.batches.load(Ordering::SeqCst),
            cfg.transcribe_model,
            cfg.translate_model,
            crate::jsval::js_number_string(minutes)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::commentary_ai::{
        DEFAULT_TRANSCRIBE_MODEL, PARAKEET_MODEL, WHISPER_LARGE_MODEL,
    };

    #[test]
    fn pause_entre_determinant_et_nom_sans_changement_de_voix() {
        let first = ChunkCue {
            seq: 12,
            start: 17.0,
            end: 18.4,
            speech_end: 18.1,
            speaker: Some(0),
            text: "She goes to the".into(),
            emphasis: None,
        };
        let mut next = ChunkCue {
            seq: 13,
            start: 19.5,
            end: 21.3,
            speech_end: 21.2,
            speaker: Some(0),
            text: "free throw line.".into(),
            emphasis: None,
        };
        assert!(!mt_break(&first, &next));
        next.speaker = Some(1);
        assert!(mt_break(&first, &next));
        next.speaker = first.speaker;
        next.seq += 1;
        assert!(mt_break(&first, &next));
        next.seq -= 1;
        next.text = "Now a timeout!".into();
        assert!(mt_break(&first, &next));
        next.text = "free throw line.".into();
        next.start = 20.5;
        assert!(mt_break(&first, &next));
        next.start = 19.5;
        assert!(mt_break(
            &ChunkCue {
                text: "Now they lead.".into(),
                ..first
            },
            &next
        ));
    }

    #[test]
    fn les_lots_mt_respectent_la_phrase_sans_perdre_de_ligne() {
        let mut cues: Vec<_> = [
            "Time out.",
            "Back to",
            "Porter Jr.",
            "for three!",
            "No good!",
        ]
        .iter()
        .enumerate()
        .map(|(i, text)| ChunkCue {
            seq: i as i64,
            start: i as f64,
            end: i as f64 + 1.0,
            speech_end: i as f64 + 0.9,
            speaker: Some(0),
            text: text.to_string(),
            emphasis: None,
        })
        .collect();
        assert_eq!(
            translation_lots(&cues, 3, TranslateEngine::Mt),
            [0..1, 1..4, 4..5]
        );
        assert_eq!(
            translation_lots(&cues, 3, TranslateEngine::Chat),
            [0..3, 3..5]
        );
        cues[3].speaker = Some(1);
        assert_eq!(
            translation_lots(&cues, 3, TranslateEngine::Mt),
            [0..3, 3..5]
        );
        for size in 0..=6 {
            let lots = translation_lots(&cues, size, TranslateEngine::Mt);
            assert!(lots.iter().all(|l| !l.is_empty() && l.len() <= size.max(1)));
            assert!(lots.into_iter().flatten().eq(0..cues.len()));
        }
    }

    #[test]
    fn doublage_exige_deux_cartes_et_de_la_marge() {
        let gpu = "0, 16311, 6623\n1, 12288, 10106\n";
        assert!(room_for_dub(gpu, 1, 0));
        assert!(!room_for_dub(gpu, 1, 1));
        assert!(!room_for_dub(gpu, 1, 2));
        assert!(!room_for_dub(gpu, 0, 1));
        assert!(!room_for_dub("0,16000,9000\n1,10240,9900", 1, 0));
        assert!(!room_for_dub("0,16000,9000\n1,12288,N/A", 1, 0));
    }

    /// L'empreinte d'une transcription gardée porte le moteur : passer de
    /// Whisper à Parakeet (ou l'inverse) refait la transcription, et la
    /// précision de Parakeet compte comme le faisceau de Whisper.
    #[test]
    fn empreinte_de_transcription_avec_le_moteur() {
        let _g = crate::media::ENV_LOCK.blocking_lock();
        let saved = crate::media::set_env(&[
            ("PARAKEET_QUANTIZATION", None),
            ("WHISPER_BEAM_SIZE", None),
            ("WHISPER_COMPUTE_TYPE", None),
            ("WHISPER_VAD_THRESHOLD", None),
            ("WHISPER_VAD_MIN_SILENCE_MS", None),
            ("WHISPER_VAD_PAD_MS", None),
            ("COMMENTARY_VOICES", None),
            ("COMMENTARY_SEGMENTATION", None),
        ]);
        let p = asr_settings(PARAKEET_MODEL);
        let w = asr_settings(DEFAULT_TRANSCRIBE_MODEL);
        assert_eq!(p, "parakeet|v1|quant=|vad=,,|voix-seg2");
        assert_eq!(w, "whisper|v3|beam=5|compute=|vad=,,|voix-seg2");
        assert_eq!(asr_settings(WHISPER_LARGE_MODEL), w);
        std::env::set_var("PARAKEET_QUANTIZATION", "fp16");
        assert_ne!(asr_settings(PARAKEET_MODEL), p);
        assert_eq!(asr_settings(DEFAULT_TRANSCRIBE_MODEL), w);
        crate::media::restore_env(saved);
    }
}
