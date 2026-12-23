//! Interface statique servie par Rust (étape 8b) : règles d'accès de l'ancien
//! middleware (redirections, 401 des API, renouvellement du cookie),
//! résolution des fichiers de l'export Next, méthodes non servies, et
//! `POST /api/diag/stall`.

#[path = "helpers/media_kit.rs"]
mod media_kit;

use axum::body::Body;
use axum::http::{header, StatusCode};
use basketland_server::state::AppState;
use basketland_server::{app, auth, db, schema};
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use rusqlite::Connection;
use tower::ServiceExt;

struct T {
    _dir: tempfile::TempDir,
    db_path: std::path::PathBuf,
    r: axum::Router,
}

fn setup(with_users: bool) -> T {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data").join("basketland.db");
    schema::ensure_schema(&db_path).unwrap();
    let c = Connection::open(&db_path).unwrap();
    if with_users {
        c.execute(
            "INSERT INTO users (id, username, password_hash, role, created_at) VALUES (1, 'michel', 'x', 'admin', 'x')",
            [],
        )
        .unwrap();
        let now = Utc::now();
        for (token, exp) in [
            ("frais", now + Duration::days(30)),
            ("a-renouveler", now + Duration::days(10)),
        ] {
            c.execute(
                "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?1, 1, 'x', ?2)",
                rusqlite::params![auth::hash_token(token), basketland_server::time::iso_utc(exp)],
            )
            .unwrap();
        }
    }
    let out = dir.path().join("out");
    for f in [
        "index.html",
        "login.html",
        "setup.html",
        "matchs.html",
        "matchs.txt",
        "matchs/_.html",
        "matchs/_.txt",
        "404.html",
        "_next/static/chunks/app.js",
        "favicon.ico",
    ] {
        let p = out.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("<{f}>")).unwrap();
    }
    let dbh = db::Db::new(db_path.clone());
    let video = basketland_server::video::Video::new();
    let media = media_kit::test_media(&dbh, &video);
    let mut st = AppState::with_media(dbh, video, media);
    st.static_dir = Some(out);
    T {
        _dir: dir,
        db_path,
        r: app(st),
    }
}

struct Res {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: String,
}

async fn send(
    t: &T,
    method: &str,
    uri: &str,
    session: Option<&str>,
    body: &str,
    h: &[(&str, &str)],
) -> Res {
    let mut b = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "nas.local:3012");
    if let Some(s) = session {
        b = b.header(header::COOKIE, format!("bl_session={s}"));
    }
    for (k, v) in h {
        b = b.header(*k, *v);
    }
    let res =
        t.r.clone()
            .oneshot(b.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
    let (parts, body) = res.into_parts();
    Res {
        status: parts.status,
        headers: parts.headers,
        body: String::from_utf8_lossy(&body.collect().await.unwrap().to_bytes()).into_owned(),
    }
}

async fn get(t: &T, uri: &str, session: Option<&str>) -> Res {
    send(t, "GET", uri, session, "", &[]).await
}

fn location(r: &Res) -> &str {
    r.headers[header::LOCATION].to_str().unwrap()
}

#[tokio::test]
async fn pages_protegees_et_redirections() {
    let t = setup(true);
    for (uri, want) in [
        ("/", "/login"),
        (
            "/matchs/401909880?x=2&_rsc=abc",
            "/login?next=%2Fmatchs%2F401909880%3Fx%3D2",
        ),
        ("/parametres", "/login?next=%2Fparametres"),
        ("/setup", "/login"),
    ] {
        let r = get(&t, uri, None).await;
        assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT, "{uri}");
        assert_eq!(location(&r), want, "{uri}");
    }
    // Session inconnue : comme sans session.
    assert_eq!(
        get(&t, "/matchs", Some("inconnu")).await.status,
        StatusCode::TEMPORARY_REDIRECT
    );
    // Publics : connexion, ressources de build, icônes.
    for (uri, body, ct) in [
        ("/login", "<login.html>", "text/html; charset=utf-8"),
        (
            "/_next/static/chunks/app.js",
            "<_next/static/chunks/app.js>",
            "application/javascript; charset=utf-8",
        ),
        ("/favicon.ico", "<favicon.ico>", "image/x-icon"),
    ] {
        let r = get(&t, uri, None).await;
        assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, body), "{uri}");
        assert_eq!(r.headers[header::CONTENT_TYPE], ct, "{uri}");
    }
    assert_eq!(
        get(&t, "/_next/static/chunks/app.js", None).await.headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    // Connecté : pages servies, routes dynamiques par leur page `_`.
    for (uri, body) in [
        ("/", "<index.html>"),
        ("/matchs", "<matchs.html>"),
        ("/matchs.txt?_rsc=1", "<matchs.txt>"),
        ("/matchs/401909880", "<matchs/_.html>"),
        ("/matchs/401909880.txt?_rsc=1", "<matchs/_.txt>"),
    ] {
        let r = get(&t, uri, Some("frais")).await;
        assert_eq!((r.status, r.body.as_str()), (StatusCode::OK, body), "{uri}");
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store", "{uri}");
        assert!(r.headers.get(header::SET_COOKIE).is_none());
    }
    // Déjà connecté : /login → destination, /setup → accueil.
    let r = get(&t, "/login?next=%2Fmatchs", Some("frais")).await;
    assert_eq!(location(&r), "/matchs");
    assert_eq!(location(&get(&t, "/setup", Some("frais")).await), "/");
    // Introuvable : page 404 de l'export.
    let r = get(&t, "/equipes/LAL", Some("frais")).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::NOT_FOUND, "<404.html>")
    );
    // HEAD : en-têtes sans corps.
    let r = send(&t, "HEAD", "/matchs", Some("frais"), "", &[]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CONTENT_LENGTH], "13");
    assert!(r.body.is_empty());
    // Renouvellement glissant du cookie, comme le middleware.
    let r = get(&t, "/matchs", Some("a-renouveler")).await;
    assert_eq!(r.status, StatusCode::OK);
    let set = r.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("bl_session=a-renouveler; Path=/; Expires="),
        "{set}"
    );
    let exp: String = Connection::open(&t.db_path)
        .unwrap()
        .query_row(
            "SELECT expires_at FROM sessions WHERE token_hash = ?1",
            [auth::hash_token("a-renouveler")],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        basketland_server::time::parse_instant(&exp).unwrap() > Utc::now() + Duration::days(29)
    );
}

#[tokio::test]
async fn api_et_methodes() {
    let t = setup(true);
    // API inconnue : 401 sans session, 404 avec.
    let r = get(&t, "/api/inconnue", None).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::UNAUTHORIZED, r#"{"error":"non connecté"}"#)
    );
    let r = get(&t, "/api/inconnue", Some("frais")).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::NOT_FOUND, r#"{"error":"introuvable"}"#)
    );
    // Anciens chemins internes de Node : toujours 404.
    assert_eq!(
        send(
            &t,
            "POST",
            "/api/internal/replays",
            Some("frais"),
            "{}",
            &[]
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    // Méthode non servie par une route portée ou une page : 405 (plus de Node).
    assert_eq!(
        send(
            &t,
            "PUT",
            "/api/matches/1/subtitles",
            Some("frais"),
            "",
            &[]
        )
        .await
        .status,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        send(&t, "POST", "/matchs", Some("frais"), "", &[])
            .await
            .status,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn premier_demarrage() {
    let t = setup(false);
    for uri in ["/", "/matchs", "/login"] {
        let r = get(&t, uri, None).await;
        assert_eq!(location(&r), "/setup", "{uri}");
    }
    let r = get(&t, "/setup", None).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::OK, "<setup.html>")
    );
}

#[tokio::test]
async fn signalement_des_gels_de_lecture() {
    let t = setup(true);
    let origin = [
        ("origin", "http://nas.local:3012"),
        ("content-type", "text/plain"),
    ];
    let s = |r: Res| r.status;
    assert_eq!(
        s(send(&t, "POST", "/api/diag/stall", None, r#"{"ms":1}"#, &origin).await),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        s(send(
            &t,
            "POST",
            "/api/diag/stall",
            Some("frais"),
            r#"{"ms":3200,"t":754}"#,
            &origin
        )
        .await),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        s(send(
            &t,
            "POST",
            "/api/diag/stall",
            Some("frais"),
            r#"{"ms":1}"#,
            &[("origin", "https://evil.example")]
        )
        .await),
        StatusCode::FORBIDDEN
    );
    for body in ["pas du json", r#"{"t":3}"#, r#"{"ms":"3"}"#] {
        assert_eq!(
            s(send(&t, "POST", "/api/diag/stall", Some("frais"), body, &origin).await),
            StatusCode::BAD_REQUEST,
            "{body}"
        );
    }
    let big = format!(r#"{{"ms":1,"x":"{}"}}"#, "a".repeat(2000));
    assert_eq!(
        s(send(&t, "POST", "/api/diag/stall", Some("frais"), &big, &origin).await),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn ecouter_la_deuxieme_prononciation_dans_un_mp3() {
    let t = setup(true);
    let out = t._dir.path().join("out/prononciations");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("test.mp3"), b"0123456789").unwrap();
    let path = "/prononciations/test.mp3";
    let who = Some("frais");
    let probe = &[("range", "bytes=0-1")];
    let r = send(&t, "GET", path, None, "", probe).await;
    assert!(r.status.is_redirection());
    let r = send(&t, "HEAD", path, who, "", probe).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::ACCEPT_RANGES], "bytes");
    assert_eq!(r.headers[header::CONTENT_LENGTH], "10");
    assert!(r.body.is_empty());
    for (req, body, response) in [
        ("bytes=0-1", "01", "bytes 0-1/10"),
        ("bytes=5-", "56789", "bytes 5-9/10"),
        ("bytes=-3", "789", "bytes 7-9/10"),
        ("bytes=3-20", "3456789", "bytes 3-9/10"),
    ] {
        let r = send(&t, "GET", path, who, "", &[("range", req)]).await;
        assert_eq!(r.status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.headers[header::CONTENT_TYPE], "audio/mpeg");
        assert_eq!(r.headers[header::CONTENT_RANGE], response);
        assert_eq!(r.headers[header::CONTENT_LENGTH], body.len().to_string());
        assert_eq!(r.body, body);
    }
    let r = send(&t, "GET", path, who, "", &[("range", "bytes=10-")]).await;
    assert_eq!(r.status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(r.headers[header::CONTENT_RANGE], "bytes */10");
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
    assert!(r.body.is_empty());
    for headers in [
        &[][..],
        &[("range", "bytes=1-3,6-7")],
        &[("range", "bytes=2-"), ("if-range", "\"autre\"")],
    ] {
        let r = send(&t, "GET", path, who, "", headers).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_eq!(r.body, "0123456789");
    }
    let r = send(&t, "GET", "/matchs", who, "", probe).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, "<matchs.html>");
}

#[tokio::test]
async fn variantes_precompressees_selon_accept_encoding() {
    let t = setup(true);
    let out = t._dir.path().join("out");
    // Contenus factices : le serveur renvoie la variante telle quelle.
    std::fs::write(out.join("_next/static/chunks/app.js.br"), "BR-app").unwrap();
    std::fs::write(out.join("_next/static/chunks/app.js.gz"), "GZ-app").unwrap();
    std::fs::write(out.join("matchs.html.br"), "BR-matchs").unwrap();
    let js = "/_next/static/chunks/app.js";
    let enc = |r: &Res| {
        r.headers
            .get(header::CONTENT_ENCODING)
            .map(|v| v.to_str().unwrap().to_string())
    };
    let vary = |r: &Res| {
        r.headers
            .get(header::VARY)
            .map(|v| v.to_str().unwrap().to_string())
    };

    let r = send(
        &t,
        "GET",
        js,
        None,
        "",
        &[("accept-encoding", "gzip, deflate, br")],
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body, "BR-app");
    assert_eq!(enc(&r).as_deref(), Some("br"));
    assert_eq!(vary(&r).as_deref(), Some("Accept-Encoding"));
    assert_eq!(
        r.headers[header::CONTENT_TYPE],
        "application/javascript; charset=utf-8"
    );
    assert_eq!(r.headers[header::CONTENT_LENGTH], "6");
    assert_eq!(
        r.headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );

    // gzip seul, ou brotli refusé (q=0) : variante .gz.
    for ae in ["gzip", "br;q=0, gzip;q=0.8"] {
        let r = send(&t, "GET", js, None, "", &[("accept-encoding", ae)]).await;
        assert_eq!(r.body, "GZ-app", "{ae}");
        assert_eq!(enc(&r).as_deref(), Some("gzip"), "{ae}");
        assert_eq!(vary(&r).as_deref(), Some("Accept-Encoding"), "{ae}");
    }

    // Sans Accept-Encoding (ou rien d'accepté) : fichier brut, Vary quand même.
    for h in [vec![], vec![("accept-encoding", "identity")]] {
        let r = send(&t, "GET", js, None, "", &h).await;
        assert_eq!(r.body, "<_next/static/chunks/app.js>");
        assert_eq!(enc(&r), None);
        assert_eq!(vary(&r).as_deref(), Some("Accept-Encoding"));
    }

    // HEAD : en-têtes de la variante, corps vide.
    let r = send(&t, "HEAD", js, None, "", &[("accept-encoding", "br")]).await;
    assert_eq!(r.body, "");
    assert_eq!(enc(&r).as_deref(), Some("br"));
    assert_eq!(r.headers[header::CONTENT_LENGTH], "6");

    // Page protégée : la variante passe après la règle d'accès.
    let r = send(
        &t,
        "GET",
        "/matchs",
        Some("frais"),
        "",
        &[("accept-encoding", "br")],
    )
    .await;
    assert_eq!(r.body, "BR-matchs");
    assert_eq!(enc(&r).as_deref(), Some("br"));
    assert_eq!(r.headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
    let r = send(&t, "GET", "/matchs", None, "", &[("accept-encoding", "br")]).await;
    assert_eq!(r.status, StatusCode::TEMPORARY_REDIRECT);

    // Fichier sans variante (dev local) : comportement inchangé, pas de Vary.
    let r = send(
        &t,
        "GET",
        "/matchs.txt",
        Some("frais"),
        "",
        &[("accept-encoding", "br, gzip")],
    )
    .await;
    assert_eq!(r.body, "<matchs.txt>");
    assert_eq!(enc(&r), None);
    assert_eq!(vary(&r), None);

    // Variante plus ancienne que l'original (export refait sans précompression) : ignorée.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(out.join("_next/static/chunks/app.js.br"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let r = send(&t, "GET", js, None, "", &[("accept-encoding", "br")]).await;
    assert_eq!(r.body, "<_next/static/chunks/app.js>");
    assert_eq!(enc(&r), None);
}

#[tokio::test]
async fn logos_publics_avec_cache_long() {
    let t = setup(true);
    let out = t._dir.path().join("out");
    std::fs::create_dir_all(out.join("logos/nba/96")).unwrap();
    std::fs::write(out.join("logos/nba/96/lal.webp"), "RIFF").unwrap();
    let r = get(&t, "/logos/nba/96/lal.webp", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CONTENT_TYPE], "image/webp");
    assert_eq!(
        r.headers[header::CACHE_CONTROL],
        "public, max-age=2592000, immutable"
    );
    assert!(r.headers.get(header::VARY).is_none());
}

#[test]
fn precompression_d_un_dossier() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let js = "const a = 1;\n".repeat(400);
    std::fs::create_dir_all(root.join("_next/static")).unwrap();
    std::fs::write(root.join("_next/static/a.js"), &js).unwrap();
    std::fs::write(root.join("index.html"), "<p>x</p>".repeat(300)).unwrap();
    std::fs::write(root.join("petit.css"), "a{}").unwrap();
    std::fs::write(root.join("logo.webp"), vec![7u8; 5000]).unwrap();
    let n = basketland_server::precompress::precompress_dir(root).unwrap();
    assert_eq!(n, 2);
    let mut out = String::new();
    brotli::Decompressor::new(
        std::fs::File::open(root.join("_next/static/a.js.br")).unwrap(),
        4096,
    )
    .read_to_string(&mut out)
    .unwrap();
    assert_eq!(out, js);
    let mut out = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(root.join("_next/static/a.js.gz")).unwrap())
        .read_to_string(&mut out)
        .unwrap();
    assert_eq!(out, js);
    assert!(root.join("index.html.br").exists() && root.join("index.html.gz").exists());
    // Trop petit pour y gagner, ou déjà compressé : pas de variante.
    assert!(!root.join("petit.css.br").exists());
    assert!(!root.join("logo.webp.br").exists() && !root.join("logo.webp.gz").exists());
    // Relance : variantes refaites, pas de variante de variante.
    assert_eq!(
        basketland_server::precompress::precompress_dir(root).unwrap(),
        2
    );
    assert!(!root.join("_next/static/a.js.br.br").exists());
}

/// S3 : la décision d'accès porte sur le chemin décodé. `/matchs%2Fx.png` se lisait
/// comme un fichier statique de la racine (public) alors que le serveur servait
/// `matchs/x.png` ; les fichiers `.txt` (charges RSC des pages) ne sont plus publics.
#[tokio::test]
async fn acces_decide_sur_le_chemin_decode() {
    let t = setup(true);
    for uri in [
        "/matchs%2Fx.png",
        "/matchs%2fx.png",
        "/%6datchs.txt",
        "/matchs.txt",
        "/matchs.txt?_rsc=1",
        "/index.txt",
        "/robots.txt",
        "/matchs%2F401909880.txt",
        "/api%2Fmatches",
        "/%5Fnext%2Fstatic%2Fchunks%2Fapp.js/../../../matchs",
    ] {
        let r = get(&t, uri, None).await;
        assert!(
            r.status == StatusCode::UNAUTHORIZED
                || (r.status == StatusCode::TEMPORARY_REDIRECT
                    && location(&r).starts_with("/login")),
            "{uri} : {} {:?}",
            r.status,
            r.headers.get(header::LOCATION)
        );
    }
    // Les vrais fichiers publics restent publics, encodés ou non.
    for uri in [
        "/favicon.ico",
        "/%66avicon.ico",
        "/_next/static/chunks/app.js",
        "/login",
    ] {
        assert_eq!(get(&t, uri, None).await.status, StatusCode::OK, "{uri}");
    }
}
