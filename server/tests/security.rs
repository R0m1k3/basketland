//! Sécurité P0 (lot B) de bout en bout, sur une vraie base SQLite temporaire :
//! adresse du client (S1a), calculs scrypt limités (S1b), blocage par couple
//! adresse + identifiant (S1c), sessions d'appareil sans droits admin (S9),
//! en-têtes de sécurité et cookie `Secure` (S4), santé publique réduite (S5).
//!
//! Chaque test a ses propres adresses et identifiants : le limiteur de tentatives
//! est global au processus.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use basketland_server::{accounts, app, db, proxy, state};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt;

struct Env {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
}

fn setup() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("basketland.db");
    basketland_server::schema::ensure_schema(&path).unwrap();
    Env { _dir: dir, path }
}

fn router(env: &Env) -> axum::Router {
    app(state::AppState::new(
        db::Db::new(env.path.clone()),
        proxy::Upstream::new("http://127.0.0.1:9"),
        basketland_server::video::Video::new(),
    ))
}

/// Requête depuis le pair TCP `peer`, avec des en-têtes en plus.
async fn call(
    env: &Env,
    method: &str,
    uri: &str,
    body: Option<Value>,
    cookie: Option<&str>,
    peer: &str,
    extra: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "nas:3012")
        .header(header::ORIGIN, "http://nas:3012")
        .extension(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 40_000)));
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("bl_session={c}"));
    }
    let req = b
        .body(body.map_or(Body::empty(), |v| Body::from(v.to_string())))
        .unwrap();
    let res = router(env).oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn session_of(h: &HeaderMap) -> String {
    let c = h[header::SET_COOKIE].to_str().unwrap();
    c.strip_prefix("bl_session=")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn login(env: &Env, user: &str, pw: &str, peer: &str) -> (StatusCode, HeaderMap, Value) {
    call(
        env,
        "POST",
        "/api/auth/login",
        Some(json!({ "username": user, "password": pw })),
        None,
        peer,
        &[],
    )
    .await
}

/// Base avec un administrateur `michael` (mot de passe `motdepasse`) ; rend sa session.
async fn with_admin(env: &Env, peer: &str) -> String {
    let (s, h, v) = call(
        env,
        "POST",
        "/api/auth/setup",
        Some(json!({ "username": "michael", "password": "motdepasse", "confirm": "motdepasse" })),
        None,
        peer,
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    session_of(&h)
}

// ---------------------------------------------------------------- S1a

#[tokio::test]
async fn s1a_x_forwarded_for_ignore_sans_proxy_de_confiance() {
    let env = setup();
    // Pair public : chaque demande de code forge une autre adresse, toutes comptées
    // sur l'adresse de la socket (10 demandes par adresse et par 10 min).
    for i in 0..10 {
        let xff = format!("1.2.3.{i}");
        let (s, _, v) = call(
            &env,
            "POST",
            "/api/auth/device/start",
            Some(json!({ "name": "TV" })),
            None,
            "203.0.113.50",
            &[("x-forwarded-for", &xff), ("x-real-ip", &xff)],
        )
        .await;
        assert_eq!(s, StatusCode::OK, "demande {i} : {v}");
    }
    let (s, _, _) = call(
        &env,
        "POST",
        "/api/auth/device/start",
        Some(json!({ "name": "TV" })),
        None,
        "203.0.113.50",
        &[("x-forwarded-for", "9.9.9.9")],
    )
    .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn s1a_adresse_du_client_derriere_le_proxy() {
    let env = setup();
    let phone = with_admin(&env, "192.168.1.2").await;
    // Proxy local de confiance ; le client a ajouté une fausse adresse à gauche.
    let (s, _, v) = call(
        &env,
        "POST",
        "/api/auth/device/start",
        Some(json!({ "name": "TV du salon" })),
        None,
        "172.17.0.1",
        &[("x-forwarded-for", "6.6.6.6, 198.51.100.9")],
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let code = v["user_code"].as_str().unwrap().to_string();
    let (s, _, v) = call(
        &env,
        "POST",
        "/api/auth/device/check",
        Some(json!({ "code": code })),
        Some(&phone),
        "192.168.1.2",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ip"], "198.51.100.9");

    // Pair hors confiance : l'adresse affichée est celle de la socket.
    let (_, _, v) = call(
        &env,
        "POST",
        "/api/auth/device/start",
        Some(json!({ "name": "TV" })),
        None,
        "203.0.113.51",
        &[("x-forwarded-for", "192.168.1.50")],
    )
    .await;
    let code = v["user_code"].as_str().unwrap().to_string();
    let (_, _, v) = call(
        &env,
        "POST",
        "/api/auth/device/check",
        Some(json!({ "code": code })),
        Some(&phone),
        "192.168.1.2",
        &[],
    )
    .await;
    assert_eq!(v["ip"], "203.0.113.51");
}

// ---------------------------------------------------------------- S1b

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn s1b_cinquante_connexions_au_plus_deux_scrypt() {
    let env = setup();
    with_admin(&env, "192.168.1.3").await;
    let mut tasks = Vec::new();
    for i in 0..50u32 {
        let router = router(&env);
        tasks.push(tokio::spawn(async move {
            let req = Request::post("/api/auth/login")
                .header(header::HOST, "nas:3012")
                .header(header::ORIGIN, "http://nas:3012")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo(SocketAddr::from((
                    [198, 18, (i / 200) as u8, (i % 200) as u8 + 1],
                    40_000,
                ))))
                .body(Body::from(
                    json!({ "username": format!("parallele{i}"), "password": "mauvais-mot" })
                        .to_string(),
                ))
                .unwrap();
            router.oneshot(req).await.unwrap().status()
        }));
    }
    let mut seen = std::collections::BTreeMap::new();
    for t in tasks {
        *seen.entry(t.await.unwrap().as_u16()).or_insert(0) += 1;
    }
    assert!(
        seen.keys().all(|s| *s == 401 || *s == 429),
        "statuts : {seen:?}"
    );
    assert!(seen.get(&401).copied().unwrap_or(0) > 0, "{seen:?}");
    let peak = accounts::scrypt_peak();
    assert!(
        (1..=2).contains(&peak),
        "calculs scrypt simultanés : {peak} ({seen:?})"
    );
}

// ---------------------------------------------------------------- S1c

#[tokio::test]
async fn s1c_un_tiers_ne_bloque_pas_l_admin() {
    let env = setup();
    with_admin(&env, "192.168.1.4").await;
    // Attaquant sur l'adresse A, avec un X-Forwarded-For différent à chaque essai.
    for i in 0..5 {
        let xff = format!("100.64.0.{i}");
        let (s, _, _) = call(
            &env,
            "POST",
            "/api/auth/login",
            Some(json!({ "username": "michael", "password": "devine" })),
            None,
            "203.0.113.60",
            &[("x-forwarded-for", &xff)],
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "essai {i}");
    }
    let (s, _, v) = call(
        &env,
        "POST",
        "/api/auth/login",
        Some(json!({ "username": "michael", "password": "devine" })),
        None,
        "203.0.113.60",
        &[("x-forwarded-for", "100.64.0.99")],
    )
    .await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "6e essai : {v}");
    // Même le bon mot de passe est refusé depuis A pendant le blocage.
    let (s, _, _) = login(&env, "michael", "motdepasse", "203.0.113.60").await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    // L'administrateur, depuis l'adresse B, se connecte.
    let (s, _, v) = login(&env, "michael", "motdepasse", "203.0.113.61").await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

// ---------------------------------------------------------------- S9

#[tokio::test]
async fn s9_session_par_code_sans_droits_admin() {
    let env = setup();
    let admin = with_admin(&env, "192.168.1.5").await;
    let (_, _, v) = call(
        &env,
        "POST",
        "/api/auth/device/start",
        Some(json!({ "name": "TV du salon" })),
        None,
        "203.0.113.70",
        &[],
    )
    .await;
    let device = v["device_code"].as_str().unwrap().to_string();
    let code = v["user_code"].as_str().unwrap().to_string();
    let (s, _, _) = call(
        &env,
        "POST",
        "/api/auth/device/approve",
        Some(json!({ "code": code })),
        Some(&admin),
        "192.168.1.5",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, h, v) = call(
        &env,
        "POST",
        "/api/auth/device/poll",
        Some(json!({ "device_code": device })),
        None,
        "203.0.113.70",
        &[],
    )
    .await;
    assert_eq!(v["status"], "approved", "{s} {v}");
    assert_eq!(v["user"]["role"], "user");
    let tv = session_of(&h);

    for path in [
        "/api/admin/users",
        "/api/admin/settings",
        "/api/admin/health",
    ] {
        let (s, _, _) = call(&env, "GET", path, None, Some(&tv), "203.0.113.70", &[]).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
        let (s, _, _) = call(&env, "GET", path, None, Some(&admin), "192.168.1.5", &[]).await;
        assert_eq!(s, StatusCode::OK, "{path} (admin)");
    }
    let (s, _, _) = call(
        &env,
        "POST",
        "/api/admin/users",
        Some(json!({ "action": "create", "username": "intrus", "password": "motdepasse", "role": "admin" })),
        Some(&tv),
        "203.0.113.70",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // L'interface ne voit pas de rôle admin pour la TV.
    let (_, _, v) = call(
        &env,
        "GET",
        "/api/pages/session",
        None,
        Some(&tv),
        "203.0.113.70",
        &[],
    )
    .await;
    assert_eq!(v["user"]["role"], "user", "{v}");
    let (s, _, v) = call(
        &env,
        "GET",
        "/api/pages/parametres",
        None,
        Some(&tv),
        "203.0.113.70",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["admin"], false, "pas de section d'administration");
    // La TV regarde toujours les matchs.
    let (s, _, _) = call(
        &env,
        "GET",
        "/api/matches",
        None,
        Some(&tv),
        "203.0.113.70",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

// ---------------------------------------------------------------- S4

#[tokio::test]
async fn s4_en_tetes_de_securite_sur_toutes_les_reponses() {
    let env = setup();
    for (method, path) in [
        ("GET", "/api/health"),
        ("GET", "/api/matches"),
        ("GET", "/api/introuvable"),
        ("POST", "/api/auth/login"),
    ] {
        let (_, h, _) = call(&env, method, path, None, None, "203.0.113.80", &[]).await;
        assert_eq!(h["x-content-type-options"], "nosniff", "{path}");
        assert_eq!(h["x-frame-options"], "DENY", "{path}");
        assert_eq!(h["referrer-policy"], "same-origin", "{path}");
        let csp = h["content-security-policy"].to_str().unwrap();
        for d in [
            "frame-ancestors 'none'",
            "worker-src 'self' blob:",
            "media-src 'self' blob:",
            "connect-src 'self'",
        ] {
            assert!(csp.contains(d), "{path} : {d} absent de {csp}");
        }
        assert!(h.get("strict-transport-security").is_none(), "{path}");
    }
    // HTTPS annoncé par un pair hors confiance : ni HSTS ni cookie Secure.
    let (_, h, _) = call(
        &env,
        "GET",
        "/api/health",
        None,
        None,
        "203.0.113.80",
        &[("x-forwarded-proto", "https")],
    )
    .await;
    assert!(h.get("strict-transport-security").is_none());
    // Par le proxy de confiance : HSTS.
    let (_, h, _) = call(
        &env,
        "GET",
        "/api/health",
        None,
        None,
        "127.0.0.1",
        &[("x-forwarded-proto", "https")],
    )
    .await;
    assert_eq!(h["strict-transport-security"], "max-age=31536000");
}

#[tokio::test]
async fn s4_cookie_secure_seulement_en_https_via_proxy_de_confiance() {
    let env = setup();
    with_admin(&env, "192.168.1.6").await;
    let secure = |h: &HeaderMap| h[header::SET_COOKIE].to_str().unwrap().contains("; Secure");
    let https = [("x-forwarded-proto", "https")];
    let (s, h, _) = call(
        &env,
        "POST",
        "/api/auth/login",
        Some(json!({ "username": "michael", "password": "motdepasse" })),
        None,
        "10.0.0.2",
        &https,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(secure(&h), "proxy de confiance en HTTPS");
    let (_, h, _) = call(
        &env,
        "POST",
        "/api/auth/login",
        Some(json!({ "username": "michael", "password": "motdepasse" })),
        None,
        "203.0.113.81",
        &https,
    )
    .await;
    assert!(!secure(&h), "pair hors confiance : en-tête ignoré");
    let (_, h, _) = login(&env, "michael", "motdepasse", "192.168.1.6").await;
    assert!(!secure(&h), "HTTP sur le réseau local");
}

// ---------------------------------------------------------------- S5

#[tokio::test]
async fn s5_sante_publique_reduite_detail_admin() {
    let env = setup();
    let (s, _, v) = call(&env, "GET", "/api/health", None, None, "203.0.113.90", &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!({ "ok": true }));
    let (s, _, _) = call(
        &env,
        "GET",
        "/api/admin/health",
        None,
        None,
        "203.0.113.90",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let admin = with_admin(&env, "192.168.1.7").await;
    let (s, _, v) = call(
        &env,
        "GET",
        "/api/admin/health",
        None,
        Some(&admin),
        "192.168.1.7",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["status"], "ok");
    assert!(v["recent_jobs"].is_array() && v["db"]["ok"] == true, "{v}");

    // Base illisible : 503 et `{ ok: false }`, sans le message SQLite.
    let dir = tempfile::tempdir().unwrap();
    let missing = Env {
        path: dir.path().join("absente.db"),
        _dir: dir,
    };
    let (s, _, v) = call(
        &missing,
        "GET",
        "/api/health",
        None,
        None,
        "203.0.113.90",
        &[],
    )
    .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(v, json!({ "ok": false }));
}

#[tokio::test]
async fn s5_erreur_sqlite_masquee() {
    // Base sans tables : la connexion échoue sur une erreur SQLite.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vide.db");
    rusqlite::Connection::open(&path).unwrap();
    let env = Env { _dir: dir, path };
    let (s, _, v) = login(&env, "personne", "motdepasse", "203.0.113.91").await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    let msg = v["error"].as_str().unwrap();
    assert!(!msg.contains("users") && !msg.contains("no such"), "{msg}");
}
