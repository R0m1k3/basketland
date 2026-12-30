//! Comportement des fondations médias (étape 6a), cas portés des tests
//! vitest : clients de transcription, de traduction et de voix face à de faux
//! serveurs locaux, processus Whisper / voix / Ollama remplacés par de faux
//! processus au même protocole (`tests/helpers/*.py`), extraction audio par
//! le vrai ffmpeg.

use basketland_server::media::abort::AbortSignal;
use basketland_server::media::audio::{extract_audio_chunk, ExtractOptions};
use basketland_server::media::audio_energy::audio_envelope;
use basketland_server::media::commentary_ai::{
    self as ai, CommentaryConfig, ServiceMode, TranslateContext, TranslateEngine, TranslateLine,
    TranslateProvider, TranslatedLine,
};
use basketland_server::media::local_ai::{OllamaSession, WhisperSession};
use basketland_server::settings::{keys, Settings};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------- outils

static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const ENV_KEYS: &[&str] = &[
    "OLLAMA_CUDA_DEVICE",
    "WHISPER_CUDA_DEVICE",
    "OLLAMA_CONTEXT_LENGTH",
    "WHISPER_BEAM_SIZE",
    "TRANSCRIBE_URL",
    "TRANSLATE_URL",
    "TRANSCRIBE_MODEL",
    "TRANSLATE_MODEL",
    "TRANSLATE_BATCH",
    "TRANSLATE_PARALLEL",
    "TRANSLATE_ENGINE",
    "TRANSLATE_API_KEY",
    "TRANSLATE_JSON_SCHEMA",
    "TRANSLATE_PROMPT_FILE",
    "COMMENTARY_DISABLED",
    "OPENAI_API_KEY",
    "COMMENTARY_FETCH_CONNECTIONS",
    "COMMENTARY_FETCH_PARALLEL",
    "COMMENTARY_FETCH_SEGMENTS",
    "COMMENTARY_PARALLEL_FETCH",
    "MINIMAX_API_KEY",
    "MINIMAX_API_URL",
    "MINIMAX_TRANSLATE",
    "MINIMAX_TRANSLATE_MODEL",
    "MINIMAX_RETRY_MS",
    "MINIMAX_RPM",
    "WHISPER_PYTHON",
    "WHISPER_WORKER",
    "WHISPER_REQUEST_TIMEOUT_MS",
    "WHISPER_LOAD_TIMEOUT_MS",
    "OLLAMA_BIN",
    "OLLAMA_PORT",
    "MODELS_DIR",
    "FAKE_LOG",
    "FAKE_PARAKEET_FAIL",
    "TRANSCRIBE_API_KEY",
    "BACKGROUND_NICE",
];

/// Environnement propre le temps d'un test (variables lues à chaque appel, comme `process.env`).
struct EnvGuard(#[allow(dead_code)] tokio::sync::MutexGuard<'static, ()>);

async fn clean_env() -> EnvGuard {
    let g = ENV.lock().await;
    for k in ENV_KEYS {
        std::env::remove_var(k);
    }
    EnvGuard(g)
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for k in ENV_KEYS {
            std::env::remove_var(k);
        }
    }
}

fn set(k: &str, v: impl AsRef<std::ffi::OsStr>) {
    std::env::set_var(k, v);
}

fn helper(name: &str) -> String {
    format!("{}/tests/helpers/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn python() -> Option<String> {
    let ok = Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("python3 absent : test du protocole des processus Python sauté");
    }
    ok.then(|| "python3".to_string())
}

fn pid_alive(pid: u32) -> bool {
    // SAFETY: signal 0, simple test d'existence.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

async fn wait_dead(pid: u32) {
    for _ in 0..100 {
        if !pid_alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("processus {pid} toujours vivant");
}

type Handler = Arc<dyn Fn(&str, &Value) -> (u16, String) + Send + Sync>;

/// Lot demandé : identifiants des lignes, température.
type Asked = (Vec<i64>, f64);

#[derive(Clone, Debug)]
struct Req {
    path: String,
    headers: axum::http::HeaderMap,
    body: String,
}

/// Faux serveur local : `handler(chemin, corps JSON)` rend (statut, corps).
async fn serve(handler: Handler) -> (String, Arc<Mutex<Vec<Req>>>) {
    let log: Arc<Mutex<Vec<Req>>> = Arc::default();
    let l2 = log.clone();
    let app = axum::Router::new().fallback(
        move |uri: axum::http::Uri, headers: axum::http::HeaderMap, body: axum::body::Bytes| {
            let (l2, handler) = (l2.clone(), handler.clone());
            async move {
                let text = String::from_utf8_lossy(&body).into_owned();
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let (status, out) = handler(uri.path(), &v);
                l2.lock().unwrap().push(Req {
                    path: uri.path().into(),
                    headers,
                    body: text,
                });
                (axum::http::StatusCode::from_u16(status).unwrap(), out)
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), log)
}

fn chat_res(content: &str) -> (u16, String) {
    (
        200,
        json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] })
            .to_string(),
    )
}

/// Lignes du lot demandées dans le message utilisateur.
fn requested_lines(body: &Value) -> Vec<(i64, String)> {
    let user = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    let start = user.find("\n{").unwrap() + 1;
    let end = user[start..]
        .find("}\n")
        .map_or(user.len(), |e| start + e + 1);
    let j: Value = serde_json::from_str(&user[start..end]).unwrap();
    j["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["i"].as_i64().unwrap(),
                l["en"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn is_plain(body: &Value) -> bool {
    body["messages"][0]["content"].as_str() == Some(ai::plain_translate_prompt())
}

fn remote_cfg(base: &str) -> CommentaryConfig {
    set("TRANSCRIBE_URL", format!("{base}/v1/"));
    set("TRANSLATE_URL", format!("{base}/v1"));
    set("TRANSLATE_MODEL", "mistral-nemo:12b");
    ai::commentary_config(&Settings::default())
}

fn lines(v: &[(i64, &str)]) -> Vec<TranslateLine> {
    v.iter()
        .map(|(i, en)| TranslateLine {
            i: *i,
            en: en.to_string(),
            strong: false,
        })
        .collect()
}

fn ok_line(i: i64, fr: &str) -> TranslatedLine {
    TranslatedLine {
        i,
        fr: fr.into(),
        untranslated: false,
    }
}

fn ctx() -> TranslateContext {
    TranslateContext {
        retry_delay: Some(Duration::ZERO),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- configuration

#[tokio::test]
async fn configuration_des_services() {
    let _g = clean_env().await;
    let s = Settings::default();
    set("WHISPER_PYTHON", "/nexiste/pas/python");
    set("OLLAMA_BIN", "/nexiste/pas/ollama");
    assert!(ai::commentary_config(&s)
        .disabled_reason
        .unwrap()
        .contains("TRANSCRIBE_URL, TRANSLATE_URL"));
    set("TRANSCRIBE_URL", "http://x:8000/v1");
    assert_eq!(
        ai::commentary_config(&s).disabled_reason.as_deref(),
        Some("serveur de traduction non configuré (TRANSLATE_URL)")
    );
    set("TRANSLATE_URL", "http://x:11434/v1");
    assert_eq!(ai::commentary_config(&s).disabled_reason, None);
    set("COMMENTARY_DISABLED", "1");
    assert!(ai::commentary_config(&s)
        .disabled_reason
        .unwrap()
        .contains("COMMENTARY_DISABLED=1"));
    std::env::remove_var("COMMENTARY_DISABLED");
    std::env::remove_var("TRANSCRIBE_URL");
    std::env::remove_var("TRANSLATE_URL");
    // Binaires présents : mode embarqué, Ollama sur 127.0.0.1 ; une URL externe prend le pas.
    set("WHISPER_PYTHON", "/bin/sh");
    set("WHISPER_WORKER", helper("fake_whisper_worker.py"));
    set("OLLAMA_BIN", helper("fake_ollama.py"));
    // Whisper large-v3 complet choisi dans les Paramètres.
    let large = Settings::from_pairs(Some(("transcribe_engine", "whisper-large")));
    assert_eq!(
        ai::commentary_config(&large).transcribe_model,
        ai::WHISPER_LARGE_MODEL
    );
    // Parakeet par défaut ; Whisper turbo au choix ; TRANSCRIBE_MODEL l'emporte.
    assert_eq!(
        ai::commentary_config(&s).transcribe_model,
        ai::PARAKEET_MODEL
    );
    let turbo = Settings::from_pairs(Some(("transcribe_engine", "whisper")));
    assert_eq!(
        ai::commentary_config(&turbo).transcribe_model,
        ai::DEFAULT_TRANSCRIBE_MODEL
    );
    set("TRANSCRIBE_MODEL", "distil-large-v3");
    assert_eq!(
        ai::commentary_config(&s).transcribe_model,
        "distil-large-v3"
    );
    std::env::remove_var("TRANSCRIBE_MODEL");
    // Modèle de traduction par défaut : Hy-MT3 7B, moteur `mt`.
    let c = ai::commentary_config(&s);
    assert_eq!(
        (c.translate_model.as_str(), c.translate_engine),
        (ai::DEFAULT_TRANSLATE_MODEL, TranslateEngine::Mt)
    );
    let c = ai::commentary_config(&s);
    assert_eq!(
        (
            c.transcribe_mode,
            c.translate_mode,
            c.translate_url.as_str(),
            c.disabled_reason
        ),
        (
            ServiceMode::Embedded,
            ServiceMode::Embedded,
            "http://127.0.0.1:11434/v1",
            None
        )
    );
    set("TRANSLATE_URL", "http://gpu.local:11434/v1");
    let c = ai::commentary_config(&s);
    assert_eq!(
        (
            c.transcribe_mode,
            c.translate_mode,
            c.translate_url.as_str()
        ),
        (
            ServiceMode::Embedded,
            ServiceMode::Remote,
            "http://gpu.local:11434/v1"
        )
    );
    // Réglages vides : le moteur est le local, même avec une clé OpenAI et
    // MINIMAX_TRANSLATE=1 (et une clé MiniMax) dans l'environnement.
    set("OPENAI_API_KEY", "sk-env-0123456789abcd");
    set("MINIMAX_TRANSLATE", "1");
    set("MINIMAX_API_KEY", "mm-env-0123456789abcdef");
    let empty = Settings::from_pairs(Vec::<(&str, &str)>::new());
    let c = ai::commentary_config(&empty);
    assert_eq!(c.translate_provider, TranslateProvider::Ollama);
    assert_eq!(c.translate_model, ai::DEFAULT_TRANSLATE_MODEL);
    assert_eq!(c.translate_api_key, "");
    assert_eq!(
        basketland_server::settings::translate_settings_view(&empty)["engine"],
        "local"
    );
    // Un ancien moteur « openai » vaut « local ».
    let old = Settings::from_pairs([("translate_engine", "openai")]);
    assert_eq!(
        ai::commentary_config(&old).translate_provider,
        TranslateProvider::Ollama
    );
    // La clé OpenAI de la page, ancienne, ne fait plus rien.
    let legacy = Settings::from_pairs([("openai_api_key", "sk-test-0123456789abcd")]);
    assert_eq!(
        ai::commentary_config(&legacy).translate_provider,
        TranslateProvider::Ollama
    );
    // MiniMax : seulement choisi (moteur, ou case de la page), avec sa clé.
    let chosen = Settings::from_pairs([
        ("translate_engine", "minimax"),
        (keys::MINIMAX_API_KEY, "mm-key"),
    ]);
    assert_eq!(
        ai::commentary_config(&chosen).translate_provider,
        TranslateProvider::Minimax
    );
    std::env::remove_var("OPENAI_API_KEY");
    std::env::remove_var("MINIMAX_TRANSLATE");
    std::env::remove_var("MINIMAX_API_KEY");
    let s = Settings::from_pairs([
        (keys::MINIMAX_TRANSLATE, "1"),
        (keys::MINIMAX_API_KEY, "mm-key"),
    ]);
    let c = ai::commentary_config(&s);
    assert_eq!(
        (
            c.translate_provider,
            c.translate_url.as_str(),
            c.translate_api_key.as_str()
        ),
        (
            TranslateProvider::Minimax,
            "https://api.minimax.io/v1",
            "mm-key"
        )
    );
    // « Moteur de traduction » : l'embarqué l'emporte sur la case MiniMax,
    // avec le modèle choisi (prioritaire sur TRANSLATE_MODEL).
    set("TRANSLATE_MODEL", "gemma4:e4b");
    let s = Settings::from_pairs([
        (keys::MINIMAX_TRANSLATE, "1"),
        (keys::MINIMAX_API_KEY, "mm-key"),
        ("translate_engine", "local"),
        ("translate_local_model", ai::HY_MT3_LIGHT_MODEL),
    ]);
    let c = ai::commentary_config(&s);
    assert_eq!(c.translate_provider, TranslateProvider::Ollama);
    assert_eq!(c.translate_model, ai::HY_MT3_LIGHT_MODEL);
    assert_eq!(c.translate_engine, ai::TranslateEngine::Mt);
    // Hunyuan-MT 7B (2025), retiré du menu : le réglage enregistré est ignoré
    // (ici TRANSLATE_MODEL, sinon le défaut).
    let s = Settings::from_pairs([
        ("translate_engine", "local"),
        (
            "translate_local_model",
            "hf.co/mradermacher/Hunyuan-MT-7B-GGUF:Q8_0",
        ),
    ]);
    assert_eq!(ai::commentary_config(&s).translate_model, "gemma4:e4b");
    std::env::remove_var("TRANSLATE_MODEL");
    assert_eq!(
        ai::commentary_config(&s).translate_model,
        ai::DEFAULT_TRANSLATE_MODEL
    );
    set("TRANSLATE_MODEL", "gemma4:e4b");
    let s = Settings::from_pairs([
        (keys::MINIMAX_API_KEY, "mm-key"),
        ("translate_engine", "minimax"),
    ]);
    assert_eq!(
        ai::commentary_config(&s).translate_provider,
        TranslateProvider::Minimax
    );
    let s = Settings::from_pairs([("translate_engine", "local")]);
    assert_eq!(ai::commentary_config(&s).translate_model, "gemma4:e4b");
    std::env::remove_var("TRANSLATE_MODEL");
    // Variables seules (MINIMAX_TRANSLATE, MINIMAX_API_KEY) : jamais MiniMax,
    // il faut le choisir dans les Paramètres.
    set("MINIMAX_TRANSLATE", "1");
    set("MINIMAX_API_KEY", "mm-env");
    assert_eq!(
        ai::commentary_config(&Settings::default()).translate_provider,
        TranslateProvider::Ollama
    );
    assert_eq!(
        ai::commentary_config(&Settings::unreadable()).translate_provider,
        TranslateProvider::Ollama
    );
}

#[tokio::test]
async fn prompt_systeme_remplacable_par_un_fichier() {
    let _g = clean_env().await;
    assert_eq!(ai::translate_system_prompt(), ai::TRANSLATE_SYSTEM_PROMPT);
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("prompt.txt");
    std::fs::write(&f, "  Traduis, point.\n").unwrap();
    set("TRANSLATE_PROMPT_FILE", &f);
    assert_eq!(ai::translate_system_prompt(), "Traduis, point.");
    set("TRANSLATE_PROMPT_FILE", "/nexiste/pas");
    assert_eq!(ai::translate_system_prompt(), ai::TRANSLATE_SYSTEM_PROMPT);
}

// ---------------------------------------------------------------- transcription

#[tokio::test]
async fn transcription_et_erreurs_du_serveur() {
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chunk-000.ogg");
    std::fs::write(&file, [1u8; 2048]).unwrap();
    let file = file.to_string_lossy().into_owned();
    let (base, log) = serve(Arc::new(|_, _| (200, json!({ "text": " Timeout.", "segments": [{ "id": 0, "start": 1, "end": 1.8, "text": " Timeout.", "avg_logprob": -0.3, "compression_ratio": 0.9, "no_speech_prob": 0.1 }] }).to_string()))).await;
    let cfg = remote_cfg(&base);
    assert_eq!(cfg.transcribe_url, format!("{base}/v1"));
    let t = ai::transcribe_audio(&file, &cfg, &Default::default())
        .await
        .unwrap();
    assert!(t.words.is_empty());
    assert_eq!(t.segments.len(), 1);
    assert_eq!(log.lock().unwrap()[0].path, "/v1/audio/transcriptions");

    // 4xx : pas de nouvel essai.
    let (base, log) = serve(Arc::new(|_, _| {
        (404, r#"{"detail":"Model not found"}"#.into())
    }))
    .await;
    let cfg = remote_cfg(&base);
    let e = ai::transcribe_audio(&file, &cfg, &Default::default())
        .await
        .unwrap_err();
    assert_eq!(
        e.message(),
        r#"serveur de transcription : HTTP 404 — {"detail":"Model not found"}"#
    );
    assert!(matches!(e, ai::AiError::Service(_)));
    assert_eq!(log.lock().unwrap().len(), 1);

    // 5xx : un nouvel essai, puis ServiceError.
    let (base, log) = serve(Arc::new(|_, _| (503, "  occupé \n ".into()))).await;
    let cfg = remote_cfg(&base);
    let o = ai::TranscribeOptions {
        retry_delay: Some(Duration::ZERO),
        ..Default::default()
    };
    let e = ai::transcribe_audio(&file, &cfg, &o).await.unwrap_err();
    assert_eq!(
        e.message(),
        "serveur de transcription : HTTP 503 —  occupé "
    );
    assert_eq!(log.lock().unwrap().len(), 2);

    // Réponses inattendues.
    let (base, _) = serve(Arc::new(|_, _| (200, "[1]".into()))).await;
    let e = ai::transcribe_audio(&file, &remote_cfg(&base), &o)
        .await
        .unwrap_err();
    assert_eq!(
        e.message(),
        "réponse de transcription inattendue (ni segments ni texte)"
    );
    let (base, _) = serve(Arc::new(|_, _| (200, "pas du JSON".into()))).await;
    let e = ai::transcribe_audio(&file, &remote_cfg(&base), &o)
        .await
        .unwrap_err();
    assert!(e
        .message()
        .starts_with("réponse de transcription illisible"));

    // Serveur injoignable : ECONNREFUSED après un nouvel essai.
    let port = {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let cfg = remote_cfg(&format!("http://127.0.0.1:{port}"));
    let e = ai::transcribe_audio(&file, &cfg, &o).await.unwrap_err();
    assert_eq!(
        e.message(),
        format!("serveur de transcription injoignable (http://127.0.0.1:{port}/v1) : ECONNREFUSED")
    );
    // Fichier absent : erreur ordinaire, pas une panne du service.
    let e = ai::transcribe_audio("/nexiste/pas.ogg", &cfg, &o)
        .await
        .unwrap_err();
    assert_eq!(
        e,
        ai::AiError::Other("ENOENT: no such file or directory, open '/nexiste/pas.ogg'".into())
    );
}

// ---------------------------------------------------------------- traduction par lots

const FR: [(i64, &str); 3] = [
    (1, "Il déclenche de loin."),
    (2, "Dedans !"),
    (3, "Temps mort Portland."),
];

fn fr_of(i: i64) -> &'static str {
    FR.iter().find(|(k, _)| *k == i).map_or("", |(_, v)| v)
}

const LINES: [(i64, &str); 3] = [
    (1, "He pulls up from deep."),
    (2, "Bang!"),
    (3, "Timeout Portland."),
];

#[tokio::test]
async fn lot_valide_une_seule_requete() {
    let _g = clean_env().await;
    let (base, log) = serve(Arc::new(|_, b| {
        let t: Vec<Value> = requested_lines(b)
            .iter()
            .map(|(i, _)| json!({ "i": i, "fr": fr_of(*i) }))
            .collect();
        chat_res(&json!({ "t": t }).to_string())
    }))
    .await;
    let cfg = remote_cfg(&base);
    let out = ai::translate_batch(
        &lines(&LINES),
        &["Jokic with the ball.".into()],
        &cfg,
        &ctx(),
    )
    .await
    .unwrap();
    assert_eq!(
        out,
        LINES
            .iter()
            .map(|(i, _)| ok_line(*i, fr_of(*i)))
            .collect::<Vec<_>>()
    );
    let reqs = log.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    let body: Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert_eq!(
        (
            body["model"].as_str(),
            body["temperature"].as_f64(),
            body["response_format"]["type"].as_str()
        ),
        (Some("mistral-nemo:12b"), Some(0.2), Some("json_object"))
    );
    assert_eq!(
        body["messages"][0]["content"].as_str(),
        Some(ai::TRANSLATE_SYSTEM_PROMPT)
    );
    assert!(body["messages"][1]["content"]
        .as_str()
        .unwrap()
        .contains(r#""context":["Jokic with the ball."]"#));
}

#[tokio::test]
async fn ollama_embarque_api_native() {
    let _g = clean_env().await;
    let (base, log) = serve(Arc::new(|_, b| {
        let t: Vec<Value> = requested_lines(b)
            .iter()
            .map(|(i, _)| json!({ "i": i, "fr": fr_of(*i) }))
            .collect();
        (
            200,
            json!({ "message": { "role": "assistant", "content": json!({ "t": t }).to_string() } })
                .to_string(),
        )
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_mode = ServiceMode::Embedded;
    cfg.translate_model = "gemma4:e4b".into();
    let out = ai::translate_batch(&lines(&LINES), &[], &cfg, &ctx())
        .await
        .unwrap();
    assert!(out.iter().all(|l| !l.untranslated));
    cfg.translate_model = "gemma4:12b".into();
    ai::translate_batch(&lines(&LINES), &[], &cfg, &ctx())
        .await
        .unwrap();
    let reqs = log.lock().unwrap().clone();
    assert_eq!(reqs[0].path, "/api/chat");
    let b0: Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert_eq!(
        b0["options"],
        json!({ "temperature": 0.2, "top_p": 0.9, "num_ctx": 8192, "num_predict": 1200 })
    );
    assert_eq!(b0["format"]["required"], json!(["t"]));
    // Gemma 4 réfléchit par défaut sous Ollama : coupé (lent, réponse tronquée).
    assert_eq!(b0["think"], json!(false));
    let b1: Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert!(b1.get("format").is_none());
}

#[tokio::test]
async fn lot_decale_nouvel_essai_puis_moities() {
    let _g = clean_env().await;
    const OK: [(i64, &str); 4] = [
        (1, "Brunson marque à trois points."),
        (2, "Tatum au cercle."),
        (3, "Les Knicks mènent 19-16."),
        (4, "Temps mort Boston."),
    ];
    let ok_of = |i: i64| OK.iter().find(|(k, _)| *k == i).unwrap().1;
    let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let a2 = asked.clone();
    let (base, _) = serve(Arc::new(move |_, b| {
        let req = requested_lines(b);
        a2.lock().unwrap().push((req.iter().map(|l| l.0).collect(), b["temperature"].as_f64().unwrap()));
        let t: Vec<Value> = if req.len() == 4 {
            req.iter().enumerate().map(|(k, (i, _))| json!({ "i": i, "fr": if k == 0 { "Et voilà." } else { ok_of(req[k - 1].0) } })).collect()
        } else {
            req.iter().map(|(i, _)| json!({ "i": i, "fr": ok_of(*i) })).collect()
        };
        chat_res(&json!({ "t": t }).to_string())
    }))
    .await;
    let cfg = remote_cfg(&base);
    let input = lines(&[
        (1, "Brunson got a three."),
        (2, "Tatum to the rim."),
        (3, "Knicks up 19-16."),
        (4, "Timeout Boston."),
    ]);
    let out = ai::translate_batch(&input, &[], &cfg, &ctx())
        .await
        .unwrap();
    assert_eq!(
        out,
        OK.iter().map(|(i, f)| ok_line(*i, f)).collect::<Vec<_>>()
    );
    assert_eq!(
        *asked.lock().unwrap(),
        vec![
            (vec![1, 2, 3, 4], 0.2),
            (vec![1, 2, 3, 4], 0.0),
            (vec![1, 2], 0.2),
            (vec![3, 4], 0.2)
        ]
    );
}

#[tokio::test]
async fn ligne_manquante_redemandee_seule() {
    let _g = clean_env().await;
    const OK: [(i64, &str); 4] = [
        (1, "Brunson marque à trois points."),
        (2, "Tatum au cercle."),
        (3, "Les Knicks mènent 19-16."),
        (4, "Temps mort Boston."),
    ];
    let ok_of = |i: i64| OK.iter().find(|(k, _)| *k == i).unwrap().1;
    type AskedCtx = (Vec<i64>, Vec<String>);
    let asked: Arc<Mutex<Vec<AskedCtx>>> = Arc::default();
    let a2 = asked.clone();
    let (base, _) = serve(Arc::new(move |_, b| {
        let req = requested_lines(b);
        let user = b["messages"][1]["content"].as_str().unwrap_or_default();
        let payload: Value =
            serde_json::from_str(&user[user.find('{').unwrap()..]).unwrap_or_default();
        let context = payload["context"]
            .as_array()
            .map(|c| {
                c.iter()
                    .map(|x| x.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        a2.lock()
            .unwrap()
            .push((req.iter().map(|l| l.0).collect(), context));
        // Le lot entier revient sans la ligne 3 ; demandée seule, elle passe.
        let t: Vec<Value> = req
            .iter()
            .filter(|(i, _)| req.len() == 1 || *i != 3)
            .map(|(i, _)| json!({ "i": i, "fr": ok_of(*i) }))
            .collect();
        chat_res(&json!({ "t": t }).to_string())
    }))
    .await;
    let cfg = remote_cfg(&base);
    let input = lines(&[
        (1, "Brunson got a three."),
        (2, "Tatum to the rim."),
        (3, "Knicks up 19-16."),
        (4, "Timeout Boston."),
    ]);
    let stats = Arc::new(ai::TranslateStats::default());
    let o = TranslateContext {
        stats: Some(stats.clone()),
        ..ctx()
    };
    let out = ai::translate_batch(&input, &["Here we go.".into()], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(
        out,
        OK.iter().map(|(i, f)| ok_line(*i, f)).collect::<Vec<_>>()
    );
    // Deux requêtes : le lot, puis la seule ligne manquante avec, pour
    // contexte, ce qui se dit juste avant elle.
    assert_eq!(
        *asked.lock().unwrap(),
        vec![
            (vec![1, 2, 3, 4], vec!["Here we go.".to_string()]),
            (
                vec![3],
                vec![
                    "Here we go.".to_string(),
                    "Brunson got a three.".to_string(),
                    "Tatum to the rim.".to_string()
                ]
            ),
        ]
    );
    let n = |c: &std::sync::atomic::AtomicU64| c.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        (
            n(&stats.requests),
            n(&stats.targeted_retries),
            n(&stats.whole_retries),
            n(&stats.splits)
        ),
        (2, 1, 0, 0)
    );
    assert!(stats.summary().unwrap().starts_with("2 requête(s)"));
    assert_eq!(ai::TranslateStats::default().summary(), None);
}

#[tokio::test]
async fn une_reparation_chat_inexacte_ou_indisponible_ne_valide_pas_un_faux_score() {
    let _g = clean_env().await;
    for mode in ["échec", "inexact", "réussi"] {
        let (base, log) = serve(Arc::new(move |_, b| {
            if is_plain(b) {
                let user = b["messages"][1]["content"].as_str().unwrap();
                assert!(user.contains("It's over."), "{user}");
                return match mode {
                    "échec" => (400, "indisponible".to_string()),
                    "inexact" => chat_res("Boston s’impose 102 à 104."),
                    _ => chat_res("Boston s’impose 104 à 102."),
                };
            }
            chat_res(
                &json!({"t":[
                    {"i":1,"fr":"C’est fini."},
                    {"i":2,"fr":"Boston gagne 114 à 102."}
                ]})
                .to_string(),
            )
        }))
        .await;
        let mut cfg = remote_cfg(&base);
        cfg.repair_model = Some("secours".into());
        let src = lines(&[(1, "It's over."), (2, "Boston wins 104 to 102.")]);
        let out = ai::translate_batch(&src, &[], &cfg, &ctx()).await.unwrap();
        assert_eq!(out[0], ok_line(1, "C’est fini."));
        if mode == "réussi" {
            assert_eq!(out[1], ok_line(2, "Boston s’impose 104 à 102."));
        } else {
            assert!(out[1].untranslated);
            assert_eq!(out[1].fr, src[1].en);
        }
        assert_eq!(log.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn lignes_douteuses_reprises_par_le_modele_de_secours() {
    let _g = clean_env().await;
    let models: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let m2 = models.clone();
    let (base, _) = serve(Arc::new(move |_, b| {
        let model = b["model"].as_str().unwrap_or_default().to_string();
        let plain = is_plain(b);
        m2.lock().unwrap().push((model.clone(), plain));
        if plain {
            let user = b["messages"][1]["content"].as_str().unwrap_or_default();
            // Reprise : consigne stricte, ligne seule ; avant elle, les essais
            // ordinaires en texte brut du modèle principal échouent encore.
            if user.starts_with("Attention : la traduction précédente") {
                return chat_res("Ne pas en faire trop.");
            }
            return chat_res("Toujours江区 faux.");
        }
        // Modèle principal : une ligne propre, une restée en anglais, une
        // avec des caractères chinois (refusée, puis reprise).
        let t: Vec<Value> = requested_lines(b)
            .iter()
            .map(|(i, _)| {
                let fr = match i {
                    1 => "Panier de Booker.",
                    2 => "Et ne pas trying to overdo it.",
                    _ => "Il a certainement江区 beaucoup de fautes.",
                };
                json!({ "i": i, "fr": fr })
            })
            .collect();
        chat_res(&json!({ "t": t }).to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.repair_model = Some("gros-modele".into());
    let src = lines(&[
        (1, "Booker scores."),
        (2, "And not trying to overdo it."),
        (3, "He certainly drew a lot of fouls."),
    ]);
    let out = ai::translate_batch(&src, &[], &cfg, &ctx()).await.unwrap();
    assert_eq!(out[0], ok_line(1, "Panier de Booker."));
    assert_eq!(out[1], ok_line(2, "Ne pas en faire trop."));
    assert_eq!(out[2], ok_line(3, "Ne pas en faire trop."));
    let m = models.lock().unwrap().clone();
    // Les reprises (texte brut, consigne stricte) passent par le modèle de secours.
    let repairs = m.iter().filter(|(model, _)| model == "gros-modele").count();
    assert_eq!(repairs, 2, "{m:?}");
    assert!(m
        .iter()
        .filter(|(model, _)| model == "gros-modele")
        .all(|(_, plain)| *plain));
    assert!(m
        .iter()
        .filter(|(_, plain)| !plain)
        .all(|(model, _)| model == "mistral-nemo:12b"));
}

#[tokio::test]
async fn lot_incomplet_jusqu_a_l_anglais_marque() {
    let _g = clean_env().await;
    let asked: Arc<Mutex<Vec<Vec<i64>>>> = Arc::default();
    let plain: Arc<Mutex<Vec<f64>>> = Arc::default();
    let (a2, p2) = (asked.clone(), plain.clone());
    let (base, _) = serve(Arc::new(move |_, b| {
        if is_plain(b) {
            p2.lock().unwrap().push(b["temperature"].as_f64().unwrap());
            return chat_res("");
        }
        let req = requested_lines(b);
        a2.lock().unwrap().push(req.iter().map(|l| l.0).collect());
        if req.len() > 1 || req[0].0 == 1 {
            let t: Vec<Value> = req
                .iter()
                .filter(|l| l.0 == 1)
                .map(|(i, _)| json!({ "i": i, "fr": fr_of(*i) }))
                .collect();
            return chat_res(&json!({ "t": t }).to_string());
        }
        if req[0].0 == 2 {
            return chat_res(r#"{"t":[{"i":2,"fr":"Dedans !"}]}"#);
        }
        chat_res(r#"{"t":[{"i":3,"fr":""}]}"#)
    }))
    .await;
    let cfg = remote_cfg(&base);
    let out = ai::translate_batch(&lines(&LINES), &[], &cfg, &ctx())
        .await
        .unwrap();
    assert_eq!(
        out,
        vec![
            ok_line(1, fr_of(1)),
            ok_line(2, "Dedans !"),
            TranslatedLine {
                i: 3,
                fr: "Timeout Portland.".into(),
                untranslated: true
            }
        ]
    );
    assert_eq!(
        *asked.lock().unwrap(),
        // La ligne 1, bonne dès le premier lot, n'est plus jamais redemandée :
        // six requêtes au lieu de huit.
        vec![
            vec![1, 2, 3],
            vec![2, 3],
            vec![2, 3],
            vec![2],
            vec![3],
            vec![3]
        ]
    );
    // Deux essais en texte brut, puis la reprise stricte des lignes restées
    // sans traduction (modèle de secours, à défaut le principal).
    assert_eq!(*plain.lock().unwrap(), vec![0.2, 0.0, 0.0]);
}

#[tokio::test]
async fn ligne_rebelle_rattrapee_en_texte_brut() {
    let _g = clean_env().await;
    let en = "Now Kamara from beyond the arc. And Edie with the board.";
    let (base, log) = serve(Arc::new(move |_, b| {
        if !is_plain(b) {
            return chat_res(&json!({ "t": [{ "i": 7, "fr": en }] }).to_string());
        }
        chat_res("Traduction : « Maintenant Kamara derrière l’arc. Et Edey au rebond. »")
    }))
    .await;
    let cfg = remote_cfg(&base);
    let o = TranslateContext {
        match_label: Some("Memphis Grizzlies @ Portland Trail Blazers".into()),
        ..ctx()
    };
    let out = ai::translate_batch(
        &lines(&[(7, en)]),
        &["Portland brings it up.".into()],
        &cfg,
        &o,
    )
    .await
    .unwrap();
    assert_eq!(
        out,
        vec![ok_line(
            7,
            "Maintenant Kamara derrière l’arc. Et Edey au rebond."
        )]
    );
    let reqs = log.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    let body: Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert!(body.get("response_format").is_none());
    let sys = body["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("« board » = rebond") && !sys.contains("{\"t\""));
    let user = body["messages"][1]["content"].as_str().unwrap();
    assert!(user.contains("match : Memphis Grizzlies @ Portland Trail Blazers"));
    assert!(user.contains("context (à ne pas traduire) :\nPortland brings it up."));
    assert!(user.contains(&format!("ligne :\n{en}")));
}

#[tokio::test]
async fn reponse_illisible_et_modele_absent() {
    let _g = clean_env().await;
    let (base, _) = serve(Arc::new(|_, _| chat_res("Désolé, je ne peux pas."))).await;
    let out = ai::translate_batch(&lines(&LINES[..1]), &[], &remote_cfg(&base), &ctx())
        .await
        .unwrap();
    assert_eq!(
        out,
        vec![TranslatedLine {
            i: 1,
            fr: "He pulls up from deep.".into(),
            untranslated: true
        }]
    );
    let (base, _) = serve(Arc::new(|_, _| {
        (
            404,
            r#"{"error":{"message":"model \"mistral-nemo:12b\" not found, try pulling it first"}}"#
                .into(),
        )
    }))
    .await;
    let e = ai::translate_batch(&lines(&LINES), &[], &remote_cfg(&base), &ctx())
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        "modèle de traduction « mistral-nemo:12b » absent d'Ollama (ollama pull mistral-nemo:12b)"
    );
}

/// Refus tel que MiniMax le rend vraiment (relevé le 2026-12-30).
fn minimax_429(code: u32, message: &str) -> (u16, String) {
    (
        429,
        json!({ "type": "error", "error": { "type": "rate_limit_error", "message": format!("{message} ({code})"), "http_code": "429" } })
            .to_string(),
    )
}

fn minimax_cfg(base: &str) -> CommentaryConfig {
    let mut cfg = ai::commentary_config(&Settings::from_pairs([
        (keys::MINIMAX_API_KEY, "mm-key-0123456789abcdef"),
        (keys::MINIMAX_TRANSLATE, "1"),
    ]));
    cfg.translate_url = format!("{base}/v1");
    cfg
}

#[tokio::test]
async fn minimax_debit_depasse_attend_au_lieu_d_echouer() {
    let _g = clean_env().await;
    const RATE: &str = "Token Plan rate limit reached: Upgrade your Token Plan or switch to pay-as-you-go API usage.";
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (base, log) = serve(Arc::new(move |_, _| {
        if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 5 {
            minimax_429(2062, RATE)
        } else {
            chat_res(r#"{"lines":[{"i":1,"fr":"Dans le mille !"}]}"#)
        }
    }))
    .await;
    let out = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &minimax_cfg(&base), &ctx())
        .await
        .unwrap();
    assert_eq!(out, vec![ok_line(1, "Dans le mille !")]);
    assert_eq!(log.lock().unwrap().len(), 6);

    // Débit dépassé sans fin : échec passager, surtout pas « quota épuisé »
    // (qui mettait toute la file en pause une heure).
    let (base, _) = serve(Arc::new(|_, _| minimax_429(2062, RATE))).await;
    let e = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &minimax_cfg(&base), &ctx())
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        "API MiniMax : trop de requêtes par minute (code 2062)"
    );
    assert!(!ai::is_quota_error(&e.message));

    // Vrai quota épuisé, rendu en HTTP 429 : reconnu du premier coup.
    let (base, log) = serve(Arc::new(|_, _| minimax_429(2056, "usage limit exceeded"))).await;
    let e = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &minimax_cfg(&base), &ctx())
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        "API MiniMax : quota du forfait atteint (code 2056)"
    );
    assert!(ai::is_quota_error(&e.message));
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn minimax_lots_plus_grands_que_l_ollama_embarque() {
    let _g = clean_env().await;
    assert_eq!(minimax_cfg("http://x").batch, 28);
    assert_eq!(ai::commentary_config(&Settings::default()).batch, 14);
    set("TRANSLATE_BATCH", "10");
    assert_eq!(minimax_cfg("http://x").batch, 10);
}

#[tokio::test]
async fn api_minimax() {
    let _g = clean_env().await;
    let s = Settings::from_pairs([
        (keys::MINIMAX_API_KEY, "mm-key-0123456789abcdef"),
        (keys::MINIMAX_TRANSLATE, "1"),
    ]);
    let mut cfg = ai::commentary_config(&s);
    assert_eq!(
        (cfg.translate_provider, cfg.translate_model.as_str()),
        (TranslateProvider::Minimax, "DeepSeek-Flash")
    );
    let (base, log) = serve(Arc::new(|_, _| {
        (
            200,
            json!({ "base_resp": { "status_code": 1008, "status_msg": "insufficient balance" } })
                .to_string(),
        )
    }))
    .await;
    cfg.translate_url = format!("{base}/v1");
    let e = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &cfg, &ctx())
        .await
        .unwrap_err();
    assert_eq!(e.message, "API MiniMax : crédit épuisé");
    assert_eq!(
        log.lock().unwrap()[0].headers["authorization"],
        "Bearer mm-key-0123456789abcdef"
    );
    let (base, _) = serve(Arc::new(|_, _| (401, "{}".into()))).await;
    cfg.translate_url = format!("{base}/v1");
    let e = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &cfg, &ctx())
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        "API MiniMax : clé refusée (vérifier la clé dans les paramètres)"
    );
    let (base, log) = serve(Arc::new(|_, _| {
        (
            200,
            json!({ "base_resp": { "status_code": 1002, "status_msg": "rate limit" } }).to_string(),
        )
    }))
    .await;
    cfg.translate_url = format!("{base}/v1");
    let e = ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &cfg, &ctx())
        .await
        .unwrap_err();
    assert_eq!(e.message, "API MiniMax : rate limit (code 1002)");
    // Débit dépassé (1002) : neuf attentes (plus de deux minutes) avant d'abandonner.
    assert_eq!(log.lock().unwrap().len(), 10);
}

#[tokio::test]
async fn modele_de_traduction_pur() {
    let _g = clean_env().await;
    let prompts: Arc<Mutex<Vec<String>>> = Arc::default();
    let p2 = prompts.clone();
    let (base, log) = serve(Arc::new(move |path, b| {
        assert_eq!(path, "/api/generate");
        let prompt = b["prompt"].as_str().unwrap().to_string();
        p2.lock().unwrap().push(prompt.clone());
        let en = prompt
            .split("English: ")
            .nth(1)
            .unwrap()
            .split("\nFrench:")
            .next()
            .unwrap()
            .to_string();
        let fr = if en == "Curry brings it up, looks for the screen." {
            " Curry remonte la balle, cherche l’écran."
        } else {
            " Dedans !"
        };
        (200, json!({ "response": fr, "done": true }).to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_engine = TranslateEngine::Mt;
    cfg.translate_model = ai::TRANSLATEGEMMA_MODEL.into();
    let out = ai::translate_batch(
        &lines(&[
            (1, "Curry brings it up,"),
            (2, "looks for the screen."),
            (3, "Bang!"),
        ]),
        &[],
        &cfg,
        &ctx(),
    )
    .await
    .unwrap();
    assert_eq!(prompts.lock().unwrap().len(), 2);
    assert!(out.iter().all(|l| !l.untranslated));
    assert_eq!(
        format!("{} {}", out[0].fr, out[1].fr),
        "Curry remonte la balle, cherche l’écran."
    );
    assert_eq!(out[2].fr, "Dedans !");
    let body: Value = serde_json::from_str(&log.lock().unwrap()[0].body).unwrap();
    assert_eq!(
        (
            body["raw"].as_bool(),
            body["options"]["top_k"].as_i64(),
            body["options"]["stop"].clone()
        ),
        (Some(true), Some(1), json!(["\n"]))
    );

    let (base, _) = serve(Arc::new(|_, _| (200, r#"{"response":""}"#.into()))).await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_engine = TranslateEngine::Mt;
    let out = ai::translate_batch_mt(&lines(&[(1, "Timeout Portland.")]), &[], &cfg, &ctx())
        .await
        .unwrap();
    assert_eq!(
        out,
        vec![TranslatedLine {
            i: 1,
            fr: "Timeout Portland.".into(),
            untranslated: true
        }]
    );
}

/// Hy-MT3 : gabarit officiel avec les joueurs cités (« Terminology »),
/// réglages conseillés ; une traduction qui perd un joueur est redemandée ;
/// « Retraduire ce passage » écarte la traduction signalée.
#[tokio::test]
async fn hy_mt3_noms_et_reprises() {
    let _g = clean_env().await;
    let calls: Arc<Mutex<usize>> = Arc::default();
    let c2 = calls.clone();
    let (base, log) = serve(Arc::new(move |_, b| {
        let prompt = b["prompt"].as_str().unwrap();
        assert!(
            prompt.contains("Reference the following translations:\nWhite translates to White\n"),
            "{prompt}"
        );
        assert!(
            prompt.ends_with("\n\nAnd White hits the three!<|extra_0|>"),
            "{prompt}"
        );
        let mut n = c2.lock().unwrap();
        *n += 1;
        // Premier essai : le nom est traduit (« Blanc ») ; ensuite, gardé.
        let fr = match *n {
            1 => "Et Blanc marque à trois points !",
            2 | 3 => "Et White marque à trois points !",
            _ => "Et White plante le tir à trois points !",
        };
        (
            200,
            json!({ "response": fr, "done": true, "eval_count": 9, "eval_duration": 300_000_000 })
                .to_string(),
        )
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_model = ai::DEFAULT_TRANSLATE_MODEL.into();
    cfg.translate_engine = TranslateEngine::Mt;
    let stats = Arc::new(ai::TranslateStats::default());
    let o = TranslateContext {
        roster: Some(basketland_server::media::roster_names::roster_index(&[
            "Derrick White",
        ])),
        stats: Some(stats.clone()),
        ..ctx()
    };
    let out = ai::translate_batch(&lines(&[(1, "And White hits the three!")]), &[], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(out[0].fr, "Et White marque à trois points !");
    assert_eq!(*calls.lock().unwrap(), 2);
    let body: Value = serde_json::from_str(&log.lock().unwrap()[0].body).unwrap();
    assert_eq!(body["options"]["top_k"], 20);
    assert_eq!(body["options"]["repeat_penalty"], 1.05);
    // Débit relevé pour le bilan (et le banc d'essai).
    assert_eq!(stats.tokens_per_sec().map(|t| t.round()), Some(30.0));
    // Retraduire : la même traduction que celle signalée ne compte pas.
    let o = TranslateContext {
        previous: Some("Et White marque à trois points !".into()),
        ..o
    };
    let out = ai::translate_batch(&lines(&[(1, "And White hits the three!")]), &[], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(out[0].fr, "Et White plante le tir à trois points !");
}

#[tokio::test]
async fn les_erreurs_de_chiffres_et_les_phrases_tronquees_ne_restent_pas_en_cache() {
    let _g = clean_env().await;
    let n = Mutex::new(0);
    let (base, log) = serve(Arc::new(move |_, _| {
        let mut i = n.lock().unwrap();
        *i += 1;
        let response = match *i {
            1 => json!({"response":"Boston gagne 102 à 104."}),
            2 => json!({"response":"Boston gagne 104 à 102", "done":true, "done_reason":"length"}),
            3 => json!({"response":"Boston gagne 104 à 102", "done":false}),
            _ => json!({"response":"Boston s’impose 104 à 102.", "done":true}),
        };
        (200, response.to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_model = ai::DEFAULT_TRANSLATE_MODEL.into();
    cfg.translate_engine = TranslateEngine::Mt;
    let stats = Arc::new(ai::TranslateStats::default());
    let o = TranslateContext {
        mt_cache: Some(Arc::default()),
        stats: Some(stats.clone()),
        ..ctx()
    };
    let src = lines(&[(3, "Boston wins 104 to 102.")]);
    let out = ai::translate_batch(&src, &[], &cfg, &o).await.unwrap();
    assert!(out[0].untranslated);
    assert_eq!(out[0].fr, src[0].en);
    for _ in 0..2 {
        let out = ai::translate_batch(&src, &[], &cfg, &o).await.unwrap();
        assert_eq!(out[0], ok_line(3, "Boston s’impose 104 à 102."));
    }
    assert_eq!(log.lock().unwrap().len(), 4);
    assert_eq!(stats.to_json()["mtRetries"], 2);
    assert_eq!(stats.to_json()["mtHits"], 1);
}

#[tokio::test]
async fn hy_mt3_contexte_de_jeu_et_cache_entre_deux_lots() {
    let _g = clean_env().await;
    let (base, log) = serve(Arc::new(|_, b| {
        let prompt = b["prompt"].as_str().unwrap();
        assert!(prompt.contains("Boston @ Denver"));
        let fr = if prompt.contains("8 minutes and 20 seconds left in the first quarter") {
            "Il est 8h20 dans le premier quart-temps."
        } else if prompt.contains("A shot from the elbow.") {
            "Ça ressort !"
        } else {
            "Le ballon sort !"
        };
        (200, json!({ "response": fr }).to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_model = ai::DEFAULT_TRANSLATE_MODEL.into();
    cfg.translate_engine = TranslateEngine::Mt;
    let mut o = TranslateContext {
        mt_cache: Some(Arc::default()),
        match_label: Some("Boston @ Denver".into()),
        ..ctx()
    };
    let clock = lines(&[(1, "8:20 in the first quarter.")]);
    let out = ai::translate_batch(&clock, &[], &cfg, &o).await.unwrap();
    assert_eq!(
        out[0].fr,
        "Il reste 8 minutes et 20 secondes dans le premier quart-temps."
    );
    let line = lines(&[(2, "It's out!")]);
    let context = ["A shot from the elbow.".to_owned()];
    for _ in 0..2 {
        let out = ai::translate_batch(&line, &context, &cfg, &o)
            .await
            .unwrap();
        assert_eq!(out[0].fr, "Ça ressort !");
    }
    let shot = lines(&[(3, "Got it!")]);
    let out = ai::translate_batch(&shot, &["White from downtown.".into()], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(out[0].fr, "Et ça rentre !");
    o.mt_breaks = vec![2];
    let out = ai::translate_batch(&line, &context, &cfg, &o)
        .await
        .unwrap();
    assert_eq!(out[0].fr, "Le ballon sort !");
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn hy_mt3_une_traduction_litterale_n_est_ni_publiee_ni_memorisee() {
    let _g = clean_env().await;
    let count = Mutex::new(0);
    let (base, log) = serve(Arc::new(move |_, b| {
        let mut n = count.lock().unwrap();
        *n += 1;
        let prompt = b["prompt"].as_str().unwrap();
        assert!(prompt.contains("pénétrer dans la raquette"));
        if *n == 2 {
            assert!(prompt.contains("Rephrase in natural French"));
        }
        let fr = if *n <= 2 {
            "Il cherche un chemin le long de la voie."
        } else {
            "Il cherche une ouverture pour pénétrer dans la raquette."
        };
        (200, json!({ "response": fr }).to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_model = ai::DEFAULT_TRANSLATE_MODEL.into();
    cfg.translate_engine = TranslateEngine::Mt;
    let o = TranslateContext {
        mt_cache: Some(Arc::default()),
        ..ctx()
    };
    let line = lines(&[(1, "He is looking for a path down the lane.")]);
    let out = ai::translate_batch(&line, &[], &cfg, &o).await.unwrap();
    assert!(out[0].untranslated);
    let out = ai::translate_batch(&line, &[], &cfg, &o).await.unwrap();
    assert_eq!(
        out[0].fr,
        "Il cherche une ouverture pour pénétrer dans la raquette."
    );
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn interruption_d_une_traduction() {
    let _g = clean_env().await;
    // Serveur qui accepte la connexion et ne répond jamais.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((sock, _)) = listener.accept().await {
            held.push(sock);
        }
    });
    let cfg = remote_cfg(&base);
    let signal = AbortSignal::new();
    let s2 = signal.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        s2.abort();
    });
    let o = TranslateContext {
        signal: Some(signal),
        ..ctx()
    };
    let e = ai::chat_completion("s", "u", &cfg, &o, 0.2, true)
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        format!("serveur de traduction injoignable ({base}/v1) : interrompu")
    );
    // Délai dépassé.
    let o = TranslateContext {
        timeout: Some(Duration::from_millis(100)),
        ..ctx()
    };
    let e = ai::chat_completion("s", "u", &cfg, &o, 0.2, true)
        .await
        .unwrap_err();
    assert_eq!(
        e.message,
        format!("serveur de traduction injoignable ({base}/v1) : délai dépassé")
    );
}

// ---------------------------------------------------------------- Whisper embarqué (faux processus)

/// `WHISPER_BEAM_SIZE` borné (1 à 10, 5 par défaut).
#[tokio::test]
async fn largeur_de_faisceau_de_whisper() {
    let _g = clean_env().await;
    use basketland_server::media::local_ai::whisper_beam_size;
    for (v, want) in [
        (None, 5),
        (Some("1"), 1),
        (Some("0"), 5),
        (Some("x"), 5),
        (Some("11"), 5),
    ] {
        match v {
            Some(v) => set("WHISPER_BEAM_SIZE", v),
            None => std::env::remove_var("WHISPER_BEAM_SIZE"),
        }
        assert_eq!(whisper_beam_size(), want, "{v:?}");
    }
}

#[tokio::test]
async fn whisper_embarque_protocole() {
    let Some(py) = python() else { return };
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    set("WHISPER_PYTHON", &py);
    set("WHISPER_WORKER", helper("fake_whisper_worker.py"));
    set("MODELS_DIR", dir.path().join("models"));
    let log = dir.path().join("req.log");
    set("FAKE_LOG", &log);
    let s = WhisperSession::open("distil-large-v3", None).await.unwrap();
    let a = s
        .transcribe("/tmp/chunk-000.ogg", Some("NBA"), None, None)
        .await
        .unwrap();
    let b = s
        .transcribe(
            "/tmp/chunk-001.ogg",
            None,
            None,
            Some("Zach Edey, Ja Morant"),
        )
        .await
        .unwrap();
    assert_eq!(a.segments.len(), 1);
    assert_eq!(
        a.words.iter().map(|w| w.word.trim()).collect::<Vec<_>>(),
        ["Curry", "pulls", "up.", "Bang!"]
    );
    assert_eq!(b.segments[0].text.trim(), "Curry pulls up. Bang!");
    // Empreintes de voix demandées (COMMENTARY_VOICES actif par défaut) et relues.
    assert_eq!(a.voices.len(), 1);
    assert_eq!(
        (a.voices[0].end, a.voices[0].emb.clone()),
        (2.0, vec![0.6, 0.8])
    );
    // Protocole exact : une ligne JSON par requête, champs dans l'ordre de Node.
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "{\"id\":1,\"file\":\"/tmp/chunk-000.ogg\",\"language\":\"en\",\"prompt\":\"NBA\",\"voices\":true}\n{\"id\":2,\"file\":\"/tmp/chunk-001.ogg\",\"language\":\"en\",\"hotwords\":\"Zach Edey, Ja Morant\",\"voices\":true}\n"
    );
    let env: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{}.env", log.display())).unwrap())
            .unwrap();
    assert_eq!(
        env["HF_HOME"],
        json!(dir.path().join("models/hf").to_string_lossy())
    );
    assert_eq!(env["PYTHONUNBUFFERED"], "1");
    assert_eq!(
        env["argv"].as_array().unwrap()[..],
        json!([
            "--model",
            "distil-large-v3",
            "--device",
            "auto",
            "--compute-type",
            "auto",
            "--download-root",
            dir.path().join("models/whisper").to_string_lossy(),
            // Recherche en faisceau par défaut (`WHISPER_BEAM_SIZE`).
            "--beam-size",
            "5"
        ])
        .as_array()
        .unwrap()[..]
    );
    // Mémoire de la carte épuisée : panne du service, pas un défaut du fichier.
    let e = s
        .transcribe_within("/tmp/memoire.ogg", None, None, None, None)
        .await
        .unwrap_err();
    assert!(e.service, "{e:?}");
    let e = s
        .transcribe_within("/tmp/erreur.ogg", None, None, None, None)
        .await
        .unwrap_err();
    assert_eq!(
        (e.message.as_str(), e.service),
        ("Whisper : fichier illisible", false)
    );
    // Erreur de transcription remontée, la session reste utilisable.
    assert_eq!(
        s.transcribe("/tmp/erreur.ogg", None, None, None)
            .await
            .unwrap_err(),
        "Whisper : fichier illisible"
    );
    assert_eq!(
        s.transcribe("/tmp/ok.ogg", None, None, None)
            .await
            .unwrap()
            .segments
            .len(),
        1
    );
    let pid = s.pid().unwrap();
    s.close().await;
    wait_dead(pid).await;
    assert_eq!(
        s.transcribe("/tmp/x.ogg", None, None, None)
            .await
            .unwrap_err(),
        "session Whisper fermée"
    );
}

/// Parakeet : même processus (`--engine parakeet`) ; s'il ne se charge pas,
/// repli sur Whisper turbo, raison gardée pour les Paramètres ; un Whisper
/// qui ne se charge pas n'a pas de repli.
#[tokio::test]
async fn parakeet_et_repli_sur_whisper() {
    let Some(py) = python() else { return };
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    set("WHISPER_PYTHON", &py);
    set("WHISPER_WORKER", helper("fake_whisper_worker.py"));
    set("MODELS_DIR", dir.path().join("models"));
    let log = dir.path().join("req.log");
    set("FAKE_LOG", &log);
    let argv = || -> Vec<Value> {
        let env: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{}.env", log.display())).unwrap(),
        )
        .unwrap();
        env["argv"].as_array().unwrap().clone()
    };
    let parakeet_on = Settings::from_pairs([(keys::TRANSCRIBE_ENGINE, "parakeet")]);

    // Parakeet se charge : moteur demandé au script, pas de repli.
    let s = WhisperSession::open_with_fallback(ai::PARAKEET_MODEL, None, None)
        .await
        .unwrap();
    assert_eq!(s.model(), ai::PARAKEET_MODEL);
    assert_eq!(
        argv()[argv().len() - 2..],
        [json!("--engine"), json!("parakeet")]
    );
    assert_eq!(basketland_server::media::local_ai::asr_fallback(), None);
    assert_eq!(
        s.transcribe("/tmp/ok.ogg", None, None, Some("Zach Edey"))
            .await
            .unwrap()
            .words
            .len(),
        4
    );
    s.close().await;

    // Parakeet ne se charge pas : Whisper turbo à sa place, sans erreur.
    set("FAKE_PARAKEET_FAIL", "1");
    let s = WhisperSession::open_with_fallback(ai::PARAKEET_MODEL, None, None)
        .await
        .unwrap();
    assert_eq!(s.model(), ai::DEFAULT_TRANSCRIBE_MODEL);
    assert!(!argv().contains(&json!("--engine")));
    let why = basketland_server::media::local_ai::asr_fallback().unwrap();
    assert!(why.contains("No module named 'onnx_asr'"), "{why}");
    assert!(ai::transcribe_engine_override(&parakeet_on)
        .unwrap()
        .contains("Whisper turbo l'a remplacé"));
    // Whisper choisi : le repli de Parakeet ne le concerne pas.
    assert_eq!(
        ai::transcribe_engine_override(&Settings::from_pairs([(
            keys::TRANSCRIBE_ENGINE,
            "whisper"
        )])),
        None
    );
    assert_eq!(
        s.transcribe("/tmp/ok.ogg", None, None, None)
            .await
            .unwrap()
            .segments
            .len(),
        1
    );
    s.close().await;

    // Parakeet de nouveau chargé : la raison du repli s'efface.
    std::env::remove_var("FAKE_PARAKEET_FAIL");
    let s = WhisperSession::open_with_fallback(ai::PARAKEET_MODEL, None, None)
        .await
        .unwrap();
    assert_eq!(basketland_server::media::local_ai::asr_fallback(), None);
    assert_eq!(ai::transcribe_engine_override(&parakeet_on), None);
    s.close().await;

    // Whisper qui ne se charge pas : l'erreur remonte, pas de repli.
    assert_eq!(
        WhisperSession::open_with_fallback("casse", None, None)
            .await
            .err()
            .unwrap(),
        "modèle introuvable"
    );
}

#[tokio::test]
async fn whisper_chargement_et_interruption() {
    let Some(py) = python() else { return };
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    set("WHISPER_PYTHON", &py);
    set("WHISPER_WORKER", helper("fake_whisper_worker.py"));
    set("MODELS_DIR", dir.path().join("models"));
    assert_eq!(
        WhisperSession::open("casse", None).await.err().unwrap(),
        "modèle introuvable"
    );
    assert_eq!(
        WhisperSession::open("meurt", None).await.err().unwrap(),
        "Whisper s'est arrêté (code 3) : trace 1 | trace 2"
    );
    set("WHISPER_PYTHON", "/nexiste/pas/python");
    assert_eq!(
        WhisperSession::open("x", None).await.err().unwrap(),
        "Whisper ne démarre pas : spawn /nexiste/pas/python ENOENT"
    );
    // Interruption : requête rejetée, processus arrêté.
    set("WHISPER_PYTHON", &py);
    let s = WhisperSession::open("x", None).await.unwrap();
    let pid = s.pid().unwrap();
    let sig = AbortSignal::new();
    let s2 = sig.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        s2.abort();
    });
    assert_eq!(
        s.transcribe("/tmp/lent.ogg", None, Some(&sig), None)
            .await
            .unwrap_err(),
        "transcription interrompue"
    );
    wait_dead(pid).await;
}

#[test]
fn bibliotheques_cuda_dans_le_seul_whisper() {
    let dir = tempfile::tempdir().unwrap();
    let venv = dir.path().join("venv");
    std::fs::create_dir_all(venv.join("lib/python3.12/site-packages/nvidia/cudnn/lib")).unwrap();
    std::fs::create_dir_all(venv.join("lib/python3.11/site-packages/nvidia/cublas/lib")).unwrap();
    std::fs::create_dir_all(venv.join("lib/autre")).unwrap();
    let lib = basketland_server::media::local_ai::whisper_library_path(
        &venv.join("bin/python").to_string_lossy(),
    );
    assert_eq!(
        lib,
        format!("{0}/lib/python3.11/site-packages/nvidia/cublas/lib:{0}/lib/python3.12/site-packages/nvidia/cudnn/lib", venv.display())
    );
}

// ---------------------------------------------------------------- Ollama embarqué (faux binaire)

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn ollama_embarque_cycle_de_vie() {
    if python().is_none() {
        return;
    }
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    set("OLLAMA_BIN", helper("fake_ollama.py"));
    set("OLLAMA_PORT", free_port().to_string());
    set("MODELS_DIR", dir.path().join("models"));
    set("TRANSLATE_PARALLEL", "3.7");
    set("OLLAMA_CUDA_DEVICE", "0");
    let s = OllamaSession::open(Some(Duration::from_secs(20)))
        .await
        .unwrap();
    let v: Value = reqwest::get(format!("{}/api/version", s.base))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // HOME dans le volume des modèles (clé ~/.ollama accessible), modèles, parallélisme, contexte.
    let home = dir.path().join("models/ollama-home");
    assert_eq!(v["home"], json!(home.to_string_lossy()));
    assert!(home.exists());
    assert_eq!(
        (
            v["parallel"].as_str(),
            v["context"].as_str(),
            v["keep"].as_str()
        ),
        (Some("3"), Some("8192"), Some("10m"))
    );
    // Carte imposée à Ollama seul (OLLAMA_CUDA_DEVICE).
    assert_eq!(v["cuda"].as_str(), Some("0"));
    assert_eq!(
        v["models"],
        json!(dir.path().join("models/ollama").to_string_lossy())
    );
    // Téléchargement refusé : erreur Ollama explicite.
    assert_eq!(
        s.ensure_model("inconnu", None, None).await.unwrap_err(),
        "Ollama : pull model manifest: file does not exist"
    );
    let steps: Arc<Mutex<Vec<(f64, f64)>>> = Arc::default();
    let s2 = steps.clone();
    let progress = move |d: f64, t: f64| s2.lock().unwrap().push((d, t));
    s.ensure_model(
        "hf.co/mradermacher/MiLMMT-46-4B-v1.0-GGUF:Q8_0",
        Some(&progress),
        None,
    )
    .await
    .unwrap();
    assert_eq!(*steps.lock().unwrap(), vec![(2.0, 4.0), (4.0, 4.0)]);
    s.ensure_model("hf.co/mradermacher/MiLMMT-46-4B-v1.0-GGUF:Q8_0", None, None)
        .await
        .unwrap();
    s.warm("x", None).await;
    let base = s.base.clone();
    s.close().await;
    let r = reqwest::Client::new()
        .get(format!("{base}/api/version"))
        .timeout(Duration::from_secs(1))
        .send()
        .await;
    assert!(r.is_err());
}

// ---------------------------------------------------------------- extraction audio (vrai ffmpeg)

fn has_opus() -> bool {
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| {
            o.status.success() && String::from_utf8_lossy(&o.stdout).contains("libopus")
        })
        && Command::new("ffprobe")
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("ffmpeg (libopus) ou ffprobe absent : extraction audio non testée");
    }
    ok
}

fn probe(file: &Path) -> (f64, u64, u64, String) {
    let o = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,sample_rate,channels:format=duration",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .unwrap();
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    (
        j["format"]["duration"].as_str().unwrap().parse().unwrap(),
        j["streams"][0]["sample_rate"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
        j["streams"][0]["channels"].as_u64().unwrap(),
        j["streams"][0]["codec_name"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn extraction_audio_ffmpeg_reel() {
    if !has_opus() {
        return;
    }
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("source.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=30:sample_rate=44100",
            "-ac",
            "2",
            "-c:a",
            "aac",
            "-y",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(st.success());
    let src_s = src.to_string_lossy().into_owned();
    let o = ExtractOptions::default();

    // [10 s, 18 s] en Opus mono 16 kHz.
    let out = dir.path().join("chunk-000.ogg");
    extract_audio_chunk(&src_s, 10.0, 8.0, &out.to_string_lossy(), &o)
        .await
        .unwrap();
    assert!(!dir.path().join("chunk-000.ogg.part").exists());
    let (d, rate, ch, codec) = probe(&out);
    assert_eq!((codec.as_str(), ch), ("opus", 1));
    assert!([16000, 48000].contains(&rate));
    assert!((d - 8.0).abs() < 0.5, "{d}");

    // Dernier tronçon demandé au-delà de la fin : s'arrête à la fin du flux.
    let out1 = dir.path().join("chunk-001.ogg");
    extract_audio_chunk(&src_s, 25.0, 60.0, &out1.to_string_lossy(), &o)
        .await
        .unwrap();
    assert!((probe(&out1).0 - 5.0).abs() < 0.5);

    // Source illisible : erreur, aucun fichier laissé.
    let out2 = dir.path().join("chunk-002.ogg");
    let e = extract_audio_chunk(
        &dir.path().join("absent.mp4").to_string_lossy(),
        0.0,
        10.0,
        &out2.to_string_lossy(),
        &o,
    )
    .await
    .unwrap_err();
    assert!(
        e.starts_with("ffmpeg audio @0s code ")
            && e.contains(", aucun son lu: ")
            && e.contains("absent.mp4"),
        "{e}"
    );
    assert!(!out2.exists() && !dir.path().join("chunk-002.ogg.part").exists());

    // Interruption : ffmpeg arrêté, rien de laissé.
    let sig = AbortSignal::new();
    sig.abort();
    let o2 = ExtractOptions {
        signal: Some(sig),
        ..Default::default()
    };
    let out3 = dir.path().join("chunk-003.ogg");
    assert!(
        extract_audio_chunk(&src_s, 0.0, 20.0, &out3.to_string_lossy(), &o2)
            .await
            .is_err()
    );
    assert!(!out3.exists() && !dir.path().join("chunk-003.ogg.part").exists());

    // Enveloppe d'un vrai fichier : 50 ms par trame ; décodage impossible : None.
    let env = audio_envelope(&out.to_string_lossy(), None, None)
        .await
        .unwrap();
    assert!(
        (env.power.len() as f64 - 8.0 / 0.05).abs() <= 2.0,
        "{}",
        env.power.len()
    );
    assert!(env.power.iter().all(|p| *p > 0.0));
    assert_eq!(
        audio_envelope("/nonexistent/chunk.ogg", None, None).await,
        None
    );
    // ffmpeg introuvable : erreur de lancement comme Node.
    set("FFMPEG_PATH", "/nexiste/ffmpeg");
    let e = extract_audio_chunk(&src_s, 0.0, 1.0, &out.to_string_lossy(), &o)
        .await
        .unwrap_err();
    std::env::remove_var("FFMPEG_PATH");
    assert_eq!(e, "spawn /nexiste/ffmpeg ENOENT");
}

#[tokio::test]
async fn whisper_fige_ou_tue_panne_du_service() {
    let Some(py) = python() else { return };
    let _g = clean_env().await;
    let dir = tempfile::tempdir().unwrap();
    set("WHISPER_PYTHON", &py);
    set("WHISPER_WORKER", helper("fake_whisper_worker.py"));
    set("MODELS_DIR", dir.path().join("models"));
    // Worker qui ne répond jamais : le délai coupe, la session est fermée.
    let s = WhisperSession::open("distil-large-v3", None).await.unwrap();
    let copy = s.clone();
    let t0 = std::time::Instant::now();
    let e = s
        .transcribe_within(
            "/tmp/lent.ogg",
            None,
            None,
            None,
            Some(Duration::from_millis(300)),
        )
        .await
        .unwrap_err();
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert!(e.service, "{e:?}");
    assert!(e.message.starts_with("Whisper ne répond plus"), "{e:?}");
    // La session ne sert plus : toute nouvelle demande est aussi une panne.
    let e = copy
        .transcribe_within("/tmp/chunk-000.ogg", None, None, None, None)
        .await
        .unwrap_err();
    assert!(e.service, "{e:?}");
    assert_eq!(e.message, "session Whisper fermée");
    s.close().await;
    // Processus tué en pleine transcription : panne du service aussi.
    let s = WhisperSession::open("distil-large-v3", None).await.unwrap();
    let e = s
        .transcribe_within(
            "/tmp/tue.ogg",
            None,
            None,
            None,
            Some(Duration::from_secs(20)),
        )
        .await
        .unwrap_err();
    assert!(e.service, "{e:?}");
    s.close().await;
    // Délai par défaut : trois fois le tronçon, dix minutes au moins.
    use basketland_server::media::local_ai::whisper_request_timeout as limit;
    assert_eq!(limit(120.0), Duration::from_secs(600));
    assert_eq!(limit(600.0), Duration::from_secs(1800));
    set("WHISPER_REQUEST_TIMEOUT_MS", "45000");
    assert_eq!(limit(120.0), Duration::from_secs(45));
}

// ---------------------------------------------------------------- réglages de vitesse

/// Remet les réglages par défaut à la fin du test, même en cas d'échec.
struct TuningGuard;
impl Drop for TuningGuard {
    fn drop(&mut self) {
        ai::set_translate_tuning(ai::TranslateTuning::default());
    }
}

#[tokio::test]
async fn reponse_compacte_schema_et_repli() {
    let _g = clean_env().await;
    let _t = TuningGuard;
    ai::set_translate_tuning(ai::TranslateTuning {
        compact: true,
        ..Default::default()
    });
    // Premier appel : l'Ollama refuse le schéma (version ancienne) ; ensuite
    // il répond au format compact.
    let refused = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let r2 = refused.clone();
    let (base, log) = serve(Arc::new(move |_, b| {
        if b.get("format").is_some() && b["model"] == "vieux:12b" {
            r2.store(true, std::sync::atomic::Ordering::SeqCst);
            return (
                400,
                json!({ "error": "invalid JSON schema in format" }).to_string(),
            );
        }
        let mut t = serde_json::Map::new();
        for (i, _) in requested_lines(b) {
            t.insert(i.to_string(), json!(fr_of(i)));
        }
        (
            200,
            json!({ "message": { "role": "assistant", "content": Value::Object(t).to_string() } })
                .to_string(),
        )
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_mode = ServiceMode::Embedded;
    cfg.translate_model = "gemma4:12b".into();
    let stats = Arc::new(ai::TranslateStats::default());
    let o = TranslateContext {
        stats: Some(stats.clone()),
        ..ctx()
    };
    let out = ai::translate_batch(&lines(&LINES), &[], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(
        out,
        FR.iter().map(|(i, f)| ok_line(*i, f)).collect::<Vec<_>>()
    );
    let reqs = log.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    let b0: Value = serde_json::from_str(&reqs[0].body).unwrap();
    // Une propriété obligatoire par ligne, dans l'ordre, et aucune autre.
    assert_eq!(
        b0["format"],
        json!({
            "type": "object",
            "properties": { "1": { "type": "string" }, "2": { "type": "string" }, "3": { "type": "string" } },
            "required": ["1", "2", "3"],
            "additionalProperties": false,
        })
    );
    let system = b0["messages"][0]["content"].as_str().unwrap();
    assert!(
        system.ends_with("dans le même ordre, et rien d'autre."),
        "{system}"
    );
    assert!(!system.contains(r#"{"t":[{"i""#));
    // Une API en ligne garde le format d'origine.
    let mut online = cfg.clone();
    online.translate_provider = ai::TranslateProvider::Minimax;
    assert!(ai::batch_system_prompt(&online).contains(r#"{"t":[{"i""#));
    // Réflexion : coupée pour DeepSeek Flash, réduite pour MiniMax (qui refuse de la couper).
    let body = |m: &str| -> Value {
        let mut c = online.clone();
        c.translate_mode = ai::ServiceMode::Remote;
        c.translate_model = m.into();
        serde_json::from_str(&ai::chat_body_for("s", "u", &c, 0.2, true, &[1])).unwrap()
    };
    let deepseek = body("DeepSeek-Flash");
    assert_eq!(deepseek["thinking"]["type"], "disabled");
    assert!(deepseek.get("reasoning_effort").is_none());
    let m4 = body("MiniMax-M4");
    assert_eq!(m4["reasoning_effort"], "low");
    assert!(m4.get("thinking").is_none());

    // Schéma refusé : même requête sans lui, et plus jamais envoyé ensuite.
    cfg.translate_model = "vieux:12b".into();
    let out = ai::translate_batch(&lines(&LINES), &[], &cfg, &o)
        .await
        .unwrap();
    assert!(out.iter().all(|l| !l.untranslated));
    assert!(refused.load(std::sync::atomic::Ordering::SeqCst));
    let reqs = log.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    let last: Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert!(last.get("format").is_none());
    let again = ai::chat_body_for("s", "u", &cfg, 0.2, true, &[1, 2]);
    assert!(!again.contains("\"format\""));

    // Les deux formes de réponse sont comprises.
    let m = ai::parse_translation(r#"{"7":"Dedans !","8":" Temps mort. "}"#);
    assert_eq!(m.get(&7).map(String::as_str), Some("Dedans !"));
    assert_eq!(m.get(&8).map(String::as_str), Some("Temps mort."));
    let m = ai::parse_translation(r#"{"t":{"7":"Dedans !"}}"#);
    assert_eq!(m.len(), 1);
}

#[tokio::test]
async fn prompt_court_parallele_et_contexte() {
    let _g = clean_env().await;
    let _t = TuningGuard;
    use basketland_server::media::local_ai::ollama_num_ctx;
    assert_eq!((ai::translate_parallel(), ollama_num_ctx()), (2, 8192));
    let full = ai::translate_system_prompt();
    set("TRANSLATE_PARALLEL", "3");
    assert_eq!(ai::translate_parallel(), 3);
    ai::set_translate_tuning(ai::TranslateTuning {
        parallel: Some(4),
        short_prompt: true,
        compact: false,
    });
    // Le choix des Paramètres l'emporte sur la variable du conteneur.
    assert_eq!(ai::translate_parallel(), 4);
    assert_eq!(ai::commentary_config(&Settings::default()).parallel, 4);
    // Prompt court : mêmes dix règles, trois fois moins de texte, contexte 4096.
    let short = ai::translate_system_prompt();
    assert!(
        short.len() * 2 < full.len(),
        "{} / {}",
        short.len(),
        full.len()
    );
    for rule in 1..=10 {
        assert!(short.contains(&format!("\n{rule}. ")), "règle {rule}");
    }
    assert!(short.ends_with("avec le même id."));
    assert!(ai::plain_translate_prompt().starts_with(&short[..200]));
    assert!(ai::plain_translate_prompt().ends_with("ni explication."));
    assert_eq!(ollama_num_ctx(), 4096);
    set("OLLAMA_CONTEXT_LENGTH", "6144");
    assert_eq!(ollama_num_ctx(), 6144);
}

#[tokio::test]
async fn retraduction_d_une_ligne_signalee() {
    let _g = clean_env().await;
    let asked: Arc<Mutex<Vec<(String, f64)>>> = Arc::default();
    let a2 = asked.clone();
    let (base, _) = serve(Arc::new(move |_, b| {
        let user = b["messages"][1]["content"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let temp = b["temperature"].as_f64().unwrap();
        a2.lock().unwrap().push((user, temp));
        // Premier essai : la même phrase, à la casse près ; second : une autre.
        chat_res(if temp < 0.5 {
            "il déclenche de loin"
        } else {
            "Il prend son tir à huit mètres."
        })
    }))
    .await;
    let cfg = remote_cfg(&base);
    let o = TranslateContext {
        previous: Some("Il déclenche de loin.".into()),
        ..ctx()
    };
    let out = ai::translate_batch(&lines(&LINES[..1]), &[], &cfg, &o)
        .await
        .unwrap();
    assert_eq!(out, vec![ok_line(1, "Il prend son tir à huit mètres.")]);
    let a = asked.lock().unwrap().clone();
    assert_eq!(a.iter().map(|x| x.1).collect::<Vec<_>>(), vec![0.3, 0.7]);
    assert!(a[0].0.starts_with("Un spectateur a signalé"), "{}", a[0].0);
    assert!(a[0].0.contains("« Il déclenche de loin. »"));
}

// ---------------------------------------------------------------- R18 : places de traduction

/// Les reprises de lignes douteuses attendent une place (`lot_slots`), au lieu
/// de partir toutes ensemble hors du sémaphore.
#[tokio::test]
async fn reprises_passent_par_les_places() {
    let _g = clean_env().await;
    let strict: Arc<Mutex<usize>> = Arc::default();
    let s2 = strict.clone();
    let (base, _) = serve(Arc::new(move |_, b| {
        if is_plain(b) {
            let user = b["messages"][1]["content"].as_str().unwrap_or_default();
            if user.starts_with("Attention : la traduction précédente") {
                *s2.lock().unwrap() += 1;
                return chat_res("Ne pas en faire trop.");
            }
            return chat_res("Toujours江区 faux.");
        }
        let t: Vec<Value> = requested_lines(b)
            .iter()
            .map(|(i, _)| json!({ "i": i, "fr": if *i == 1 { "Panier de Booker." } else { "Et ne pas trying to overdo it." } }))
            .collect();
        chat_res(&json!({ "t": t }).to_string())
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.repair_model = Some("gros-modele".into());
    let slots = Arc::new(tokio::sync::Semaphore::new(0));
    let o = TranslateContext {
        slots: Some(slots.clone()),
        ..ctx()
    };
    let src = lines(&[
        (1, "Booker scores."),
        (2, "And not trying to overdo it."),
        (3, "He certainly drew a lot of fouls."),
    ]);
    let job = tokio::spawn({
        let cfg = cfg.clone();
        async move { ai::translate_batch(&src, &[], &cfg, &o).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(*strict.lock().unwrap(), 0, "reprise partie sans place");
    assert!(!job.is_finished());
    slots.add_permits(1);
    let out = job.await.unwrap().unwrap();
    assert_eq!(out[1], ok_line(2, "Ne pas en faire trop."));
    assert_eq!(*strict.lock().unwrap(), 2);
}

/// Moteur `Mt` : chaque phrase attend aussi une place.
#[tokio::test]
async fn phrases_mt_passent_par_les_places() {
    let _g = clean_env().await;
    let (base, log) = serve(Arc::new(|_, _| {
        (
            200,
            json!({ "response": " Dedans !", "done": true }).to_string(),
        )
    }))
    .await;
    let mut cfg = remote_cfg(&base);
    cfg.translate_engine = TranslateEngine::Mt;
    let slots = Arc::new(tokio::sync::Semaphore::new(0));
    let o = TranslateContext {
        slots: Some(slots.clone()),
        ..ctx()
    };
    let job =
        tokio::spawn(
            async move { ai::translate_batch(&lines(&[(1, "Bang!")]), &[], &cfg, &o).await },
        );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(log.lock().unwrap().len(), 0, "requête partie sans place");
    slots.add_permits(1);
    let out = job.await.unwrap().unwrap();
    assert_eq!(out[0].fr, "Dedans !");
}

/// Variables renommées : le nouveau nom l'emporte, l'ancien est encore lu.
#[tokio::test]
async fn variables_de_telechargement_renommees() {
    use basketland_server::media::hls_fetch::{fetch_parallel_default, parallel_fetch_enabled};
    let _g = clean_env().await;
    assert_eq!(
        (fetch_parallel_default(), parallel_fetch_enabled()),
        (16, true)
    );
    // Anciens noms : encore pris en compte (avec un avertissement).
    set("COMMENTARY_FETCH_PARALLEL", "6");
    set("COMMENTARY_PARALLEL_FETCH", "0");
    assert_eq!(
        (fetch_parallel_default(), parallel_fetch_enabled()),
        (6, false)
    );
    // Nouveaux noms : prioritaires.
    set("COMMENTARY_FETCH_CONNECTIONS", "9");
    set("COMMENTARY_FETCH_SEGMENTS", "1");
    assert_eq!(
        (fetch_parallel_default(), parallel_fetch_enabled()),
        (9, true)
    );
}
