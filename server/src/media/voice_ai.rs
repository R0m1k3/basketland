//! Voix de synthèse du doublage (Reverb-TTS), embarquées dans le conteneur.
//!
//! Le worker Python `scripts/voice_worker.py` (environnement `/opt/voice`) est
//! lancé au premier besoin d'un doublage et arrêté à sa fin (la carte
//! graphique est partagée avec Whisper : jamais en même temps). Une requête
//! JSON par ligne sur stdin, une réponse par ligne sur stdout (même cadre que
//! Whisper, voir [`super::proc::JsonWorker`]) :
//!
//! | requête | réponse |
//! |---|---|
//! | `voice` : clé, fichier, début, fin, texte exact, langue | `{ok, duration}` : voix clonée sur [début, fin] |
//! | `preset` : clé, genre | `{ok, name}` : voix de la bibliothèque |
//! | `synth` : clé, texte, langue, fichier .wav | `{ok, duration, sample_rate}` |
//! | `drop` : clé | `{ok}` |
//!
//! Une clé inconnue au `synth` répond `unknown voice` : l'appelant renvoie
//! alors `voice` ou `preset` (worker redémarré, cache vidé).

use super::abort::{wait_aborted, AbortSignal};
use super::local_ai::{cuda_device, data_dir, models_dir, whisper_library_path};
use super::proc::{spawn_error_text, JsonWorker, WorkerSpec};
use crate::jsval::js_string;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::time::Duration;

fn env_or(name: &str, def: impl FnOnce() -> String) -> String {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(def)
}

/// Python de l'environnement des voix et script du worker.
pub fn voice_paths() -> (String, String) {
    (
        env_or("VOICE_PYTHON", || "/opt/voice/bin/python".into()),
        env_or("VOICE_WORKER", || {
            std::env::current_dir()
                .unwrap_or_default()
                .join("scripts")
                .join("voice_worker.py")
                .to_string_lossy()
                .into_owned()
        }),
    )
}

/// Les voix sont-elles installées (Python des voix et script présents) ?
pub fn voice_available() -> bool {
    let (python, worker) = voice_paths();
    std::path::Path::new(&python).exists() && std::path::Path::new(&worker).exists()
}

/// Dossier où le worker garde les voix clonées (`<données>/dub/voices`).
pub fn voice_cache_dir() -> PathBuf {
    data_dir().join("dub").join("voices")
}

/// Carte du worker : `cuda` (par défaut) ou `cpu` (`VOICE_DEVICE=cpu`).
fn voice_device() -> String {
    match env_or("VOICE_DEVICE", || "cuda".into()).as_str() {
        "cpu" => "cpu".into(),
        _ => "cuda".into(),
    }
}

/// Délai de chargement du modèle (premier lancement : téléchargement).
fn load_timeout() -> Duration {
    let n = std::env::var("VOICE_LOAD_TIMEOUT_MS")
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    Duration::from_millis(if n.is_finite() && n > 0.0 {
        n as u64
    } else {
        30 * 60_000
    })
}

/// Délai d'une requête du worker (`VOICE_REQUEST_TIMEOUT_MS`, 5 min).
fn request_timeout() -> Duration {
    let n = std::env::var("VOICE_REQUEST_TIMEOUT_MS")
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    Duration::from_millis(if n.is_finite() && n > 0.0 {
        n as u64
    } else {
        5 * 60_000
    })
}

fn ready_error(e: Option<&Value>) -> String {
    match e {
        None | Some(Value::Null) => "voix : échec du chargement".into(),
        Some(v) => js_string(v),
    }
}

fn exit_message(why: &str, tail: &str) -> String {
    format!(
        "le moteur de voix s'est arrêté ({why}){}",
        if tail.is_empty() {
            String::new()
        } else {
            format!(" : {tail}")
        }
    )
}

/// Échec d'une synthèse.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceError {
    /// Le worker ne connaît pas cette clé : renvoyer `voice` / `preset`.
    UnknownVoice,
    /// Autre échec (message du worker, processus mort, délai).
    Failed(String),
}

impl VoiceError {
    pub fn message(&self) -> String {
        match self {
            VoiceError::UnknownVoice => "voix inconnue".into(),
            VoiceError::Failed(m) => m.clone(),
        }
    }
}

/// Session du moteur de voix (un processus).
#[derive(Clone)]
pub struct VoiceSession {
    worker: JsonWorker,
    pub sample_rate: u32,
    pub(crate) batch_size: usize,
}

impl VoiceSession {
    /// Lance le worker et attend que le modèle soit prêt. `signal` : arrêt
    /// pendant le chargement (ou le téléchargement) du modèle.
    pub async fn open(signal: Option<&AbortSignal>) -> Result<VoiceSession, String> {
        Self::open_worker(signal, false).await
    }

    async fn open_worker(
        signal: Option<&AbortSignal>,
        preview: bool,
    ) -> Result<VoiceSession, String> {
        let (python, worker) = voice_paths();
        let models = models_dir();
        let root = models.join("voice");
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let cache = voice_cache_dir();
        std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let mut env = vec![
            (
                "HF_HOME".to_string(),
                models.join("hf").to_string_lossy().into_owned(),
            ),
            ("PYTHONUNBUFFERED".to_string(), "1".to_string()),
        ];
        let lib = whisper_library_path(&python);
        if !lib.is_empty() {
            let prev = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
            let v = [lib.as_str(), prev.as_str()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(":");
            env.push(("LD_LIBRARY_PATH".into(), v));
        }
        // Même carte que Whisper (jamais en même temps qu'une transcription).
        let card = if preview {
            None
        } else {
            cuda_device("WHISPER_CUDA_DEVICE")
        };
        if preview {
            // L'essai d'un nom ou d'un brouillon reste en dehors de la file GPU des matchs.
            env.push(("CUDA_VISIBLE_DEVICES".into(), String::new()));
            env.push(("OMP_NUM_THREADS".into(), "2".into()));
        } else if let Some(d) = &card {
            env.push(("CUDA_VISIBLE_DEVICES".into(), d.clone()));
        }
        let args = vec![
            worker,
            "--device".into(),
            if preview {
                "cpu".into()
            } else {
                voice_device()
            },
            "--download-root".into(),
            root.to_string_lossy().into_owned(),
            "--cache-dir".into(),
            cache.to_string_lossy().into_owned(),
        ];
        let spec = WorkerSpec {
            program: python.clone(),
            args,
            env,
            on_stderr: Box::new(|s: &str| {
                for line in s.split('\n') {
                    let l = line.trim();
                    if !l.is_empty() {
                        println!("[voix] {l}");
                    }
                }
            }),
            on_stderr_end: Box::new(|| {}),
            ready_error,
            exit_message,
        };
        let (worker, ready) = JsonWorker::spawn(spec).map_err(|e| {
            format!(
                "le moteur de voix ne démarre pas : {}",
                spawn_error_text(&python, &e)
            )
        })?;
        let mut s = VoiceSession {
            worker,
            sample_rate: 24_000,
            batch_size: 0,
        };
        let loaded = tokio::select! {
            r = tokio::time::timeout(load_timeout(), ready) => r,
            _ = wait_aborted(signal) => {
                s.close().await;
                return Err("chargement des voix interrompu".into());
            }
        };
        let r = match loaded {
            Ok(Ok(Ok(msg))) => Ok(msg),
            Ok(Ok(Err(e))) => Err(e),
            Ok(Err(_)) => Err(s
                .worker
                .exit_error()
                .unwrap_or_else(|| "le moteur de voix s'est arrêté".into())),
            Err(_) => Err("moteur de voix pas prêt après le délai de chargement".into()),
        };
        match r {
            Ok(msg) => {
                if let Some(sr) = msg.get("sample_rate").and_then(Value::as_u64) {
                    s.sample_rate = sr as u32;
                }
                if let Some(size) = msg.get("batch_size").and_then(Value::as_u64) {
                    s.batch_size = size.min(8) as usize;
                }
                let device = msg.get("device").map(js_string).unwrap_or_default();
                println!(
                    "[doublage] moteur de voix prêt ({device}{})",
                    card.map(|d| format!(", carte {d}")).unwrap_or_default()
                );
                Ok(s)
            }
            Err(e) => {
                s.close().await;
                Err(e)
            }
        }
    }

    /// Envoie une requête et attend la réponse (`ok:true`), sinon l'erreur.
    async fn call(
        &self,
        fields: Value,
        signal: Option<&AbortSignal>,
    ) -> Result<Map<String, Value>, VoiceError> {
        if self.worker.is_closed() {
            return Err(VoiceError::Failed("session des voix fermée".into()));
        }
        if signal.is_some_and(AbortSignal::is_aborted) {
            return Err(VoiceError::Failed("synthèse interrompue".into()));
        }
        let Value::Object(fields) = fields else {
            return Err(VoiceError::Failed("requête invalide".into()));
        };
        let reply = tokio::select! {
            r = self.worker.reply(fields, "session des voix fermée") => r,
            _ = wait_aborted(signal) => {
                self.worker.spawn_close(Duration::from_secs(5));
                return Err(VoiceError::Failed("synthèse interrompue".into()));
            }
            _ = tokio::time::sleep(request_timeout()) => {
                self.worker.spawn_close(Duration::from_secs(5));
                return Err(VoiceError::Failed("le moteur de voix ne répond plus : session arrêtée".into()));
            }
        };
        match reply {
            Ok(msg) if msg.get("ok").is_some_and(|v| crate::js::truthy(Some(v))) => Ok(msg),
            Ok(msg) => {
                let e = msg.get("error").map(js_string).unwrap_or_default();
                if e.contains("unknown voice") {
                    Err(VoiceError::UnknownVoice)
                } else if e.is_empty() {
                    Err(VoiceError::Failed("synthèse impossible".into()))
                } else {
                    Err(VoiceError::Failed(e))
                }
            }
            Err(e) => Err(VoiceError::Failed(e)),
        }
    }

    /// Clone la voix `key` sur [`start`, `end`] du fichier (texte exact de l'extrait).
    pub async fn voice(
        &self,
        key: &str,
        file: &str,
        start: f64,
        end: f64,
        text: &str,
        signal: Option<&AbortSignal>,
    ) -> Result<f64, VoiceError> {
        let m = self
            .call(
                json!({ "op": "voice", "key": key, "file": file, "start": start, "end": end, "text": text, "language": "en" }),
                signal,
            )
            .await?;
        Ok(m.get("duration")
            .and_then(Value::as_f64)
            .unwrap_or(end - start))
    }

    /// Voix de la bibliothèque (`male` / `female`) sous la clé `key` ; rend son nom.
    pub async fn preset(
        &self,
        key: &str,
        gender: &str,
        signal: Option<&AbortSignal>,
    ) -> Result<String, VoiceError> {
        let m = self
            .call(
                json!({ "op": "preset", "key": key, "gender": gender }),
                signal,
            )
            .await?;
        Ok(m.get("name").map(js_string).unwrap_or_default())
    }

    /// Dit `text` avec la voix `key` dans le WAV `out`. Renvoie la durée
    /// en secondes et indique si une seconde prise a été retenue.
    pub async fn synth(
        &self,
        key: &str,
        text: &str,
        out: &str,
        slot: f64,
        emphasis: i64,
        signal: Option<&AbortSignal>,
    ) -> Result<(f64, bool), VoiceError> {
        let m = self
            .call(
                json!({ "op": "synth", "key": key, "text": text, "language": "fr", "out": out,
                        "slot": slot, "emphasis": emphasis }),
                signal,
            )
            .await?;
        let d = m.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        if !d.is_finite()
            || d <= 0.0
            || m.get("truncated").and_then(Value::as_bool) == Some(true)
            || m.get("sample_rate")
                .is_some_and(|sr| sr.as_u64() != Some(self.sample_rate as u64))
        {
            return Err(VoiceError::Failed(
                "prise vocale invalide ou incomplète".into(),
            ));
        }
        Ok((
            d,
            m.get("retaken")
                .and_then(Value::as_bool)
                .unwrap_or_default(),
        ))
    }

    /// Le worker écrit un WAV par ligne, dans l'ordre des répliques.
    pub(crate) async fn synth_batch(
        &self,
        lines: &[Value],
        signal: Option<&AbortSignal>,
    ) -> Result<(Vec<f64>, u64), VoiceError> {
        let msg = self
            .call(json!({ "op": "synth_batch", "lines": lines }), signal)
            .await?;
        let durations: Vec<f64> =
            serde_json::from_value(msg.get("durations").cloned().unwrap_or_default())
                .map_err(|e| VoiceError::Failed(e.to_string()))?;
        let retakes = msg
            .get("retakes")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        if durations.len() != lines.len()
            || durations.iter().any(|d| !d.is_finite() || *d <= 0.0)
            || retakes > lines.len() as u64
            || msg.get("truncated").and_then(Value::as_bool) == Some(true)
        {
            return Err(VoiceError::Failed("durées de synthèse invalides".into()));
        }
        Ok((durations, retakes))
    }

    /// Oublie une voix.
    pub async fn drop_voice(&self, key: &str) {
        let _ = self.call(json!({ "op": "drop", "key": key }), None).await;
    }

    /// Ferme la session : stdin fermé, processus arrêté (5 s de grâce) ; la
    /// carte graphique est rendue.
    pub async fn close(&self) {
        self.worker.close(Duration::from_secs(5)).await;
    }

    pub fn pid(&self) -> Option<u32> {
        self.worker.pid()
    }
}

/// Une seule phrase, avec une voix fournie par le modèle, sans prélèvement
/// sur un match ni modification des pistes. En cas d'annulation, le dernier
/// JsonWorker arrête le processus et TempDir supprime aussi le fichier .part.
pub(crate) async fn pronunciation_preview(
    text: &str,
    gender: &str,
    slot: f64,
    emphasis: i64,
) -> Result<(Vec<u8>, f64), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("essai.wav");
    let file = path.to_str().ok_or("répertoire temporaire illisible")?;
    let session = VoiceSession::open_worker(None, true).await?;
    let take = async {
        session.preset("essai", gender, None).await?;
        session
            .synth("essai", text, file, slot, emphasis, None)
            .await
    }
    .await;
    session.close().await;
    let (duration, _) = take.map_err(|e| e.message())?;
    if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 2_000_000 {
        return Err("essai vocal trop long".into());
    }
    let wav = std::fs::read(path).map_err(|e| e.to_string())?;
    if wav.len() <= 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("fichier de l’essai vocal invalide".into());
    }
    Ok((wav, duration))
}
