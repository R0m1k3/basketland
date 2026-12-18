//! `GET/POST /api/admin/settings` (équivalent de
//! `src/app/api/admin/settings/route.ts`) : configuration MiniMax
//! (clés MASQUÉES), traduction automatique, version française.
//! Administrateurs seulement. La route ne fait que lire et écrire la table
//! `settings` ; Node relit cette table à chaque usage.

use crate::api::{error, json_response};
use crate::routes::{db_error, guarded};
use crate::routes_auth::require_admin;
use crate::settings::{self as s, keys, Settings};
use crate::state::AppState;
use crate::writes::read_json_write;
use axum::extract::{OriginalUri, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::{Map, Value};

/// `GET /api/admin/settings`.
pub async fn get(State(st): State<AppState>, uri: OriginalUri, headers: HeaderMap) -> Response {
    let fut = async {
        if let Err(r) = require_admin(&st, &headers).await {
            return r;
        }
        match st.db.run(Settings::load).await {
            Ok(set) => json_response(StatusCode::OK, &s::settings_view(&set)),
            Err(e) => db_error(e),
        }
    };
    guarded(&st, &uri, &headers, fut).await
}

type Check = fn(&str) -> Option<&'static str>;

/// Champs texte : (champ du corps, clé de la table, validation).
const TEXT_FIELDS: [(&str, &str, Check); 2] = [
    ("minimaxApiKey", keys::MINIMAX_API_KEY, s::minimax_key_error),
    (
        "minimaxTranslateModel",
        keys::MINIMAX_TRANSLATE_MODEL,
        s::minimax_translate_model_error,
    ),
];

/// Écritures à faire, dans l'ordre de Node ; toute la requête est validée
/// avant la première écriture : une requête invalide ne change rien.
fn plan_updates(body: &Map<String, Value>) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let mut updates: Vec<(&'static str, Option<String>)> = Vec::new();
    for (field, key, check) in TEXT_FIELDS {
        let Some(raw) = body.get(field) else { continue };
        let value = match raw {
            Value::Null => None,
            Value::String(v) => Some(crate::js::trim(v).to_string()).filter(|v| !v.is_empty()),
            _ => return Err(format!("{field} invalide")),
        };
        if let Some(e) = value.as_deref().and_then(check) {
            return Err(e.into());
        }
        updates.push((key, value));
    }
    if body.get("autoTranslate").is_some_and(|v| !v.is_boolean()) {
        return Err("autoTranslate invalide (attendu : true ou false)".into());
    }
    if body.contains_key("transcribeEngine")
        && !s::is_transcribe_engine(body.get("transcribeEngine"))
    {
        return Err(
            "transcribeEngine invalide (attendu : 'parakeet', 'whisper' ou 'whisper-large')".into(),
        );
    }
    if body.contains_key("fetchParallel") && !s::is_fetch_parallel(body.get("fetchParallel")) {
        return Err("fetchParallel invalide (attendu : un entier de 1 à 32, ou null)".into());
    }
    if let Some(v) = body.get("fetchParallel") {
        updates.push((keys::FETCH_PARALLEL, v.as_u64().map(|n| n.to_string())));
    }
    if body.contains_key("translateParallel")
        && !s::is_translate_parallel(body.get("translateParallel"))
    {
        return Err("translateParallel invalide (attendu : un entier de 1 à 8, ou null)".into());
    }
    if let Some(v) = body.get("translateParallel") {
        updates.push((keys::TRANSLATE_PARALLEL, v.as_u64().map(|n| n.to_string())));
    }
    match body.get("translatePrompt") {
        None => {}
        Some(Value::String(p)) if p == "court" => {
            updates.push((keys::TRANSLATE_PROMPT, Some("court".into())));
        }
        Some(Value::String(p)) if p == "complet" => updates.push((keys::TRANSLATE_PROMPT, None)),
        Some(_) => {
            return Err("translatePrompt invalide (attendu : 'complet' ou 'court')".into());
        }
    }
    match body.get("translateCompact") {
        None => {}
        Some(Value::Bool(on)) => {
            updates.push((keys::TRANSLATE_COMPACT, on.then(|| "1".to_string())));
        }
        Some(_) => return Err("translateCompact invalide (attendu : true ou false)".into()),
    }
    if let Some(v) = body.get("extraNames") {
        let names = match v {
            Value::Null => None,
            Value::String(s) if s.chars().count() <= 4000 => {
                Some(crate::js::trim(s).to_string()).filter(|s| !s.is_empty())
            }
            _ => {
                return Err(
                    "extraNames invalide (attendu : un texte de 4000 caractères au plus)".into(),
                )
            }
        };
        updates.push((keys::EXTRA_NAMES, names));
    }
    if let Some(v) = body.get("translateRepairModel") {
        let model = match v {
            Value::Null => None,
            Value::String(m) => Some(crate::js::trim(m).to_string()).filter(|m| !m.is_empty()),
            _ => {
                return Err(
                    "translateRepairModel invalide (attendu : un nom de modèle ou null)".into(),
                )
            }
        };
        if model
            .as_ref()
            .is_some_and(|m| m.len() > 100 || m.chars().any(char::is_control))
        {
            return Err(
                "translateRepairModel invalide (attendu : un nom de modèle ou null)".into(),
            );
        }
        updates.push((keys::TRANSLATE_REPAIR_MODEL, model));
    }
    if body.contains_key("translateEngine") && !s::is_translate_engine(body.get("translateEngine"))
    {
        return Err("translateEngine invalide (attendu : 'local' ou 'minimax')".into());
    }
    if let Some(e) = body.get("translateEngine").and_then(Value::as_str) {
        updates.push((keys::TRANSLATE_ENGINE, Some(e.to_string())));
        // La case « traduction par MiniMax » du panneau MiniMax suit ce choix.
        if !body.contains_key("minimaxTranslate") {
            updates.push((
                keys::MINIMAX_TRANSLATE,
                Some(if e == "minimax" { "1" } else { "0" }.into()),
            ));
        }
    }
    if let Some(v) = body.get("translateLocalModel") {
        let model = match v {
            Value::Null => None,
            Value::String(m) => {
                let m = crate::js::trim(m).to_string();
                if !m.is_empty() && s::model_error(&m).is_some() {
                    return Err("translateLocalModel invalide (nom de modèle Ollama)".into());
                }
                Some(m).filter(|m| !m.is_empty())
            }
            _ => return Err("translateLocalModel invalide (nom de modèle Ollama)".into()),
        };
        updates.push((keys::TRANSLATE_LOCAL_MODEL, model));
    }
    if let Some(v) = body.get("minimaxTranslate") {
        let Some(b) = v.as_bool() else {
            return Err("minimaxTranslate invalide (attendu : true ou false)".into());
        };
        updates.push((
            keys::MINIMAX_TRANSLATE,
            Some(if b { "1" } else { "0" }.into()),
        ));
        // Et le « Moteur de traduction » suit la case : MiniMax, ou plus de choix imposé.
        if !body.contains_key("translateEngine") {
            updates.push((keys::TRANSLATE_ENGINE, b.then(|| "minimax".into())));
        }
    }
    if let Some(b) = body.get("autoTranslate").and_then(Value::as_bool) {
        updates.push((keys::AUTO_TRANSLATE, Some(if b { "1" } else { "0" }.into())));
    }
    if let Some(engine) = body.get("transcribeEngine").and_then(Value::as_str) {
        updates.push((keys::TRANSCRIBE_ENGINE, Some(engine.to_string())));
    }
    Ok(updates)
}

/// `POST /api/admin/settings` : champ absent = inchangé ; null ou chaîne vide = supprimé.
pub async fn post(State(st): State<AppState>, uri: OriginalUri, req: Request) -> Response {
    let headers = req.headers().clone();
    let st2 = st.clone();
    let fut = async move {
        let (parts, body) = req.into_parts();
        if let Err(r) = require_admin(&st2, &parts.headers).await {
            return r;
        }
        let body = match read_json_write(&parts.headers, body).await {
            Ok(b) => b,
            Err(r) => return r,
        };
        let updates = match plan_updates(&body) {
            Ok(u) => u,
            Err(e) => return error(StatusCode::BAD_REQUEST, &e),
        };
        let r = st2
            .db
            .run(move |c| {
                // Tous les réglages du formulaire ou aucun.
                crate::db::tx(c, || {
                    for (key, value) in &updates {
                        s::setting_set(c, key, value.as_deref())?;
                    }
                    Ok(())
                })?;
                Settings::load(c)
            })
            .await;
        match r {
            Ok(set) => {
                s::apply_settings(&set);
                let mut out = Map::new();
                out.insert("ok".into(), Value::Bool(true));
                if let Value::Object(v) = s::settings_view(&set) {
                    out.extend(v);
                }
                json_response(StatusCode::OK, &Value::Object(out))
            }
            Err(e) => db_error(e),
        }
    };
    guarded(&st, &uri, &headers, fut).await
}

#[cfg(test)]
mod tests {
    use super::plan_updates;
    use serde_json::{json, Value};

    fn plan(v: Value) -> Result<Vec<(&'static str, Option<String>)>, String> {
        plan_updates(v.as_object().expect("objet"))
    }

    #[test]
    fn validation_dans_l_ordre_de_node() {
        assert_eq!(
            plan(json!({"minimaxTranslateModel": "x", "minimaxApiKey": "x"})),
            Err("La clé API semble invalide (longueur inattendue).".into())
        );
        assert_eq!(
            plan(json!({"minimaxTranslateModel": 3})),
            Err("minimaxTranslateModel invalide".into())
        );
        // Le fournisseur OpenAI n'existe plus.
        assert_eq!(plan(json!({"openaiApiKey": "x"})), Ok(vec![]));
        assert!(plan(json!({"translateEngine": "openai"})).is_err());
        assert_eq!(
            plan(json!({"autoTranslate": "1"})),
            Err("autoTranslate invalide (attendu : true ou false)".into())
        );
        assert_eq!(
            plan(json!({"minimaxApiKey": "  ", "minimaxTranslate": true, "autoTranslate": false})),
            Ok(vec![
                ("minimax_api_key", None),
                ("minimax_translate", Some("1".into())),
                ("translate_engine", Some("minimax".into())),
                ("auto_translate", Some("0".into())),
            ])
        );
    }

    #[test]
    fn moteur_de_traduction() {
        assert_eq!(
            plan(
                json!({"translateEngine": "local", "translateLocalModel": "hf.co/mradermacher/Hunyuan-MT-7B-GGUF:Q8_0"})
            ),
            Ok(vec![
                ("translate_engine", Some("local".into())),
                ("minimax_translate", Some("0".into())),
                (
                    "translate_local_model",
                    Some("hf.co/mradermacher/Hunyuan-MT-7B-GGUF:Q8_0".into())
                ),
            ])
        );
        assert!(plan(json!({"translateEngine": "deepl"})).is_err());
        assert!(plan(json!({"translateLocalModel": "a b"})).is_err());
    }

    #[test]
    fn moteur_de_transcription() {
        for bad in [
            json!({"transcribeEngine": "nvidia"}),
            json!({"transcribeEngine": "x"}),
            json!({"transcribeEngine": null}),
        ] {
            assert_eq!(
                plan(bad),
                Err("transcribeEngine invalide (attendu : 'parakeet', 'whisper' ou 'whisper-large')".into())
            );
        }
        let s = |v: Option<&str>| {
            crate::settings::Settings::from_pairs(v.map(|v| ("transcribe_engine", v)))
        };
        // Parakeet par défaut (et pour l'ancien choix « nvidia », déjà Parakeet).
        assert_eq!(crate::settings::transcribe_engine(&s(None)), "parakeet");
        assert_eq!(
            crate::settings::transcribe_engine(&s(Some("nvidia"))),
            "parakeet"
        );
        assert_eq!(
            crate::settings::transcribe_engine(&s(Some("x"))),
            "parakeet"
        );
        for e in ["parakeet", "whisper", "whisper-large"] {
            assert_eq!(
                plan(json!({ "transcribeEngine": e })),
                Ok(vec![("transcribe_engine", Some(e.into()))])
            );
            assert_eq!(crate::settings::transcribe_engine(&s(Some(e))), e);
        }
        assert_eq!(
            crate::settings::settings_view(&s(Some("nvidia")))["transcribeEngine"],
            "parakeet"
        );
    }

    #[test]
    fn connexions_paralleles() {
        for bad in [
            json!({"fetchParallel": 0}),
            json!({"fetchParallel": 33}),
            json!({"fetchParallel": "8"}),
            json!({"fetchParallel": 4.5}),
        ] {
            assert_eq!(
                plan(bad),
                Err("fetchParallel invalide (attendu : un entier de 1 à 32, ou null)".into())
            );
        }
        assert_eq!(
            plan(json!({"fetchParallel": 24})),
            Ok(vec![("fetch_parallel", Some("24".into()))])
        );
        // Vitesse de traduction : lots en parallèle, prompt, réponse compacte.
        assert_eq!(
            plan(
                json!({"translateParallel": 4, "translatePrompt": "court", "translateCompact": true})
            ),
            Ok(vec![
                ("translate_parallel", Some("4".into())),
                ("translate_prompt", Some("court".into())),
                ("translate_compact", Some("1".into())),
            ])
        );
        assert_eq!(
            plan(
                json!({"translateParallel": null, "translatePrompt": "complet", "translateCompact": false})
            ),
            Ok(vec![
                ("translate_parallel", None),
                ("translate_prompt", None),
                ("translate_compact", None),
            ])
        );
        for bad in [
            json!({"translateParallel": 0}),
            json!({"translateParallel": 9}),
            json!({"translatePrompt": "long"}),
            json!({"translateCompact": "oui"}),
        ] {
            assert!(plan(bad.clone()).is_err(), "{bad}");
        }
        let tuned = crate::settings::Settings::from_pairs([
            ("translate_parallel", "3"),
            ("translate_prompt", "court"),
            ("translate_compact", "1"),
        ]);
        assert_eq!(
            crate::settings::translate_tuning(&tuned),
            crate::media::commentary_ai::TranslateTuning {
                parallel: Some(3),
                short_prompt: true,
                compact: true,
            }
        );
        assert_eq!(
            crate::settings::settings_view(&tuned)["translateTuning"]["prompt"],
            "court"
        );
        assert_eq!(
            plan(json!({"fetchParallel": null})),
            Ok(vec![("fetch_parallel", None)])
        );
        let s = |v: Option<&str>| {
            crate::settings::Settings::from_pairs(v.map(|v| ("fetch_parallel", v)))
        };
        assert_eq!(crate::settings::fetch_parallel(&s(None)), None);
        assert_eq!(crate::settings::fetch_parallel(&s(Some("24"))), Some(24));
        assert_eq!(crate::settings::fetch_parallel(&s(Some("99"))), None);
        assert_eq!(
            crate::settings::settings_view(&s(Some("4")))["fetchParallel"],
            4
        );
    }

    #[test]
    fn modele_de_secours() {
        assert_eq!(
            plan(json!({"translateRepairModel": "  MiniMax-M3 "})),
            Ok(vec![("translate_repair_model", Some("MiniMax-M3".into()))])
        );
        for empty in [
            json!({"translateRepairModel": null}),
            json!({"translateRepairModel": ""}),
        ] {
            assert_eq!(plan(empty), Ok(vec![("translate_repair_model", None)]));
        }
        let view = |v: Option<&'static str>| {
            let s = crate::settings::Settings::from_pairs(v.map(|v| ("translate_repair_model", v)));
            crate::settings::settings_view(&s)["translateRepairModel"].clone()
        };
        assert_eq!(view(None), "MiniMax-M3");
        assert_eq!(view(Some("aucun")), Value::Null);
        assert!(plan(json!({"translateRepairModel": 3})).is_err());
        assert!(plan(json!({"translateRepairModel": "a\nb"})).is_err());
        let s =
            crate::settings::Settings::from_pairs(Some(("translate_repair_model", "MiniMax-M3")));
        assert_eq!(
            crate::settings::settings_view(&s)["translateRepairModel"],
            "MiniMax-M3"
        );
    }

    #[test]
    fn noms_a_respecter() {
        assert_eq!(
            plan(json!({"extraNames": " Kevin Ray\nJoker "})),
            Ok(vec![("extra_names", Some("Kevin Ray\nJoker".into()))])
        );
        assert_eq!(
            plan(json!({"extraNames": ""})),
            Ok(vec![("extra_names", None)])
        );
        assert!(plan(json!({"extraNames": 1})).is_err());
        assert!(plan(json!({"extraNames": "x".repeat(4001)})).is_err());
        let s = crate::settings::Settings::from_pairs(Some((
            "extra_names",
            "Kevin Ray\nEddie Johnson, Joker;Kevin Ray",
        )));
        assert_eq!(
            crate::settings::extra_names(&s),
            vec!["Kevin Ray", "Eddie Johnson", "Joker"]
        );
    }
}
