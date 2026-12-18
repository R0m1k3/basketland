//! Sessions et règles d'accès des routes servies par Rust (mêmes règles que
//! `src/middleware.ts`, `src/lib/authRoutes.ts` et `src/lib/auth.ts`). Les
//! routes relayées à Node y sont toujours contrôlées par son middleware.

use crate::db::{self, Db};
use crate::time::iso_utc;
use axum::http::{header, HeaderMap, HeaderValue};
use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};

pub const SESSION_COOKIE: &str = "bl_session";
pub const SESSION_TTL_MS: i64 = 30 * 24 * 3_600_000;
/// La date d'expiration n'est réécrite qu'une fois par jour au plus.
pub const SESSION_RENEW_AFTER_MS: i64 = 24 * 3_600_000;

const PUBLIC_EXACT: [&str; 7] = [
    "/api/health",
    "/api/ingest",
    "/api/auth/login",
    "/api/auth/setup",
    "/api/auth/logout",
    // Connexion d'une TV par code : la TV n'a pas encore de session.
    "/api/auth/device/start",
    "/api/auth/device/poll",
];
/// `/logos/` : logos d'équipes de `public/logos/` (images, aucune donnée).
const PUBLIC_PREFIXES: [&str; 3] = ["/_next/", "/__nextjs", "/logos/"];
const ROOT_STATIC_EXT: [&str; 12] = [
    "ico",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "svg",
    "webp",
    "avif",
    "xml",
    "webmanifest",
    "woff",
    "woff2",
];

fn normalize(p: &str) -> &str {
    if p.len() > 1 && p.ends_with('/') {
        let t = p.trim_end_matches('/');
        if t.is_empty() {
            "/"
        } else {
            t
        }
    } else {
        p
    }
}

/// Fichier statique à la racine (`/favicon.ico`, `/icon.svg`…).
fn root_static(p: &str) -> bool {
    let Some(name) = p.strip_prefix('/') else {
        return false;
    };
    if name.is_empty() || name.contains('/') {
        return false;
    }
    match name.rsplit_once('.') {
        Some((base, ext)) if !base.is_empty() => {
            ROOT_STATIC_EXT.iter().any(|e| e.eq_ignore_ascii_case(ext))
        }
        _ => false,
    }
}

pub fn is_public_path(pathname: &str) -> bool {
    // `/_next/../x` : un préfixe public ne couvre jamais une remontée de dossier.
    if pathname
        .split('/')
        .any(|s| s == ".." || s == "." || s.contains('\\'))
    {
        return false;
    }
    let p = normalize(pathname);
    PUBLIC_EXACT.contains(&p) || PUBLIC_PREFIXES.iter().any(|x| p.starts_with(x)) || root_static(p)
}

/// `isApiPath`.
pub fn is_api_path(pathname: &str) -> bool {
    let p = normalize(pathname);
    p == "/api" || p.starts_with("/api/")
}

pub const LOGIN_PATH: &str = "/login";
pub const SETUP_PATH: &str = "/setup";

/// `safeNextPath` : destination après connexion (`?next=`), uniquement un
/// chemin relatif du même site ; tout le reste (URL absolue, `//hôte`,
/// antislash, caractères de contrôle, pages d'authentification, API) renvoie
/// vers l'accueil. Analyse WHATWG (`new URL(raw, base)`) par la crate `url`.
pub fn safe_next_path(raw: Option<&str>) -> String {
    let home = || "/".to_string();
    let Some(raw) = raw.filter(|r| r.starts_with('/') && !r.starts_with("//")) else {
        return home();
    };
    if raw.contains('\\') || raw.chars().any(|c| c <= '\x1f' || c == '\x7f') {
        return home();
    }
    let Ok(base) = url::Url::parse("http://basketland.invalid") else {
        return home();
    };
    let Ok(u) = base.join(raw) else {
        return home();
    };
    if u.origin() != base.origin() {
        return home();
    }
    let path = normalize(u.path());
    if path == LOGIN_PATH || path == SETUP_PATH || is_api_path(path) {
        return home();
    }
    let search = u.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}"));
    let hash = u
        .fragment()
        .filter(|f| !f.is_empty())
        .map(|f| format!("#{f}"));
    format!(
        "{}{}{}",
        u.path(),
        search.unwrap_or_default(),
        hash.unwrap_or_default()
    )
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

#[derive(Debug, Clone)]
pub struct Session {
    pub user_id: i64,
    pub username: String,
    pub role: String,
    pub expires_at: String,
    /// Expiration repoussée : le cookie est à renvoyer.
    pub renewed: bool,
}

/// `validateSession` : session valide (renouvelée au besoin), sinon `None`.
pub fn validate_session_opts(
    c: &rusqlite::Connection,
    token: Option<&str>,
    now: DateTime<Utc>,
    renew: bool,
) -> rusqlite::Result<Option<Session>> {
    let Some(token) = token.filter(|t| !t.is_empty() && t.len() <= 128) else {
        return Ok(None);
    };
    let h = hash_token(token);
    let Some(s) = db::session_with_user(c, &h)? else {
        return Ok(None);
    };
    let exp = crate::time::parse_instant(&s.expires_at);
    let Some(exp) = exp.filter(|e| *e > now) else {
        db::delete_session(c, &h)?;
        return Ok(None);
    };
    let mut expires_at = s.expires_at.clone();
    let mut renewed = false;
    if renew && (exp - now).num_milliseconds() < SESSION_TTL_MS - SESSION_RENEW_AFTER_MS {
        expires_at = iso_utc(now + Duration::milliseconds(SESSION_TTL_MS));
        db::extend_session(c, &h, &expires_at)?;
        renewed = true;
    }
    Ok(Some(Session {
        user_id: s.user_id,
        username: s.username,
        role: s.role,
        expires_at,
        renewed,
    }))
}

/// `validateSession` avec renouvellement glissant.
pub fn validate_session(
    c: &rusqlite::Connection,
    token: Option<&str>,
    now: DateTime<Utc>,
) -> rusqlite::Result<Option<Session>> {
    validate_session_opts(c, token, now, true)
}

/// Valeur d'un cookie de l'en-tête `Cookie` (décodée comme le fait Next).
pub fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for h in headers.get_all(header::COOKIE) {
        let Ok(s) = h.to_str() else { continue };
        for part in s.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let v = v.trim();
                let v = v
                    .strip_prefix('"')
                    .and_then(|x| x.strip_suffix('"'))
                    .unwrap_or(v);
                return Some(
                    percent_encoding::percent_decode_str(v)
                        .decode_utf8_lossy()
                        .into_owned(),
                );
            }
        }
    }
    None
}

/// `isHttps` : `X-Forwarded-Proto` du proxy inverse, sinon la connexion (HTTP ici).
/// L'en-tête n'arrive jusqu'ici que d'un proxy de confiance : [`crate::client::prepare`]
/// le retire des requêtes des autres pairs.
pub fn is_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

/// Attribut `Secure` du cookie de session (`BL_COOKIE_SECURE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookieSecure {
    /// Défaut : `Secure` si la requête est arrivée en HTTPS chez un proxy de confiance.
    Auto,
    /// `1` : toujours (le cookie n'est alors plus envoyé en HTTP simple).
    Always,
    /// `0` : jamais.
    Never,
}

impl CookieSecure {
    pub fn parse(raw: &str) -> CookieSecure {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => CookieSecure::Always,
            "0" | "false" | "no" | "off" => CookieSecure::Never,
            _ => CookieSecure::Auto,
        }
    }

    pub fn from_env() -> CookieSecure {
        static M: std::sync::OnceLock<CookieSecure> = std::sync::OnceLock::new();
        *M.get_or_init(|| {
            CookieSecure::parse(&std::env::var("BL_COOKIE_SECURE").unwrap_or_default())
        })
    }

    pub fn secure(self, https: bool) -> bool {
        match self {
            CookieSecure::Auto => https,
            CookieSecure::Always => true,
            CookieSecure::Never => false,
        }
    }
}

/// Le cookie de session de cette requête porte-t-il `Secure` ?
pub fn secure_cookie(headers: &HeaderMap) -> bool {
    CookieSecure::from_env().secure(is_https(headers))
}

/// En-tête `Set-Cookie` du renouvellement glissant (comme `setSessionCookie`).
pub fn session_cookie(
    token: &str,
    expires_at: &str,
    https: bool,
    now: DateTime<Utc>,
) -> Option<HeaderValue> {
    let exp = crate::time::parse_instant(expires_at)?;
    let max_age = ((exp - now).num_milliseconds() / 1000).max(0);
    // Ordre des attributs de Next (Path, Expires, Max-Age, Secure, HttpOnly, SameSite).
    let v = format!(
        "{SESSION_COOKIE}={}; Path=/; Expires={}; Max-Age={max_age}{}; HttpOnly; SameSite=lax",
        encode_uri_component(token),
        exp.format("%a, %d %b %Y %H:%M:%S GMT"),
        if https { "; Secure" } else { "" },
    );
    HeaderValue::from_str(&v).ok()
}

/// Cookie de session effacé (`clearSessionCookie`).
pub fn clear_session_cookie(https: bool) -> HeaderValue {
    let v = format!(
        "{SESSION_COOKIE}=; Path=/; Max-Age=0{}; HttpOnly; SameSite=lax",
        if https { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&v).expect("cookie")
}

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(s, SET).to_string()
}

/// Contrôle d'accès d'une route d'API servie par Rust.
pub enum Access {
    Allowed(Option<Session>),
    Unauthorized,
}

pub async fn check_api(db: &Db, path: &str, headers: &HeaderMap) -> Result<Access, String> {
    if is_public_path(path) {
        return Ok(Access::Allowed(None));
    }
    let token = cookie(headers, SESSION_COOKIE);
    let s = db
        .run(move |c| validate_session(c, token.as_deref(), Utc::now()))
        .await?;
    Ok(match s {
        Some(s) => Access::Allowed(Some(s)),
        None => Access::Unauthorized,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chemins_publics_comme_authroutes() {
        for p in [
            "/api/health",
            "/api/health/",
            "/api/ingest",
            "/api/auth/login",
            "/_next/static/x.js",
            "/favicon.ico",
            "/icon.SVG",
        ] {
            assert!(is_public_path(p), "{p}");
        }
        for p in [
            "/api/matches",
            "/api/schedule",
            "/",
            "/matchs/1",
            "/a/b.png",
            "/.png",
            "/api/healthz",
            "/robots.txt",
            "/index.txt",
            "/_next/../matchs",
            "/_next/static/../../api/matches",
            "/logos/..\\x",
        ] {
            assert!(!is_public_path(p), "{p}");
        }
    }

    // Cas de tests/auth.test.ts.
    #[test]
    fn destination_apres_connexion_comme_safenextpath() {
        assert_eq!(
            safe_next_path(Some("/matchs/1?x=2#pbp")),
            "/matchs/1?x=2#pbp"
        );
        for bad in [
            None,
            Some(""),
            Some("https://evil.example"),
            Some("//evil.example"),
            Some("/\\evil.example"),
            Some("\\\\evil"),
            Some("javascript:alert(1)"),
            Some("/\tevil"),
            Some("/login"),
            Some("/setup?x"),
            Some("/api/matches"),
        ] {
            assert_eq!(safe_next_path(bad), "/", "{bad:?}");
        }
        assert_eq!(safe_next_path(Some("/a/../equipes/?")), "/equipes/");
        assert_eq!(safe_next_path(Some("/x y?a=é#")), "/x%20y?a=%C3%A9");
    }

    #[test]
    fn hachage_du_jeton_comme_node() {
        // crypto.createHash('sha256').update('abc').digest('hex')
        assert_eq!(
            hash_token("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn cookie_secure_selon_bl_cookie_secure() {
        use CookieSecure::*;
        assert_eq!(CookieSecure::parse(""), Auto);
        assert_eq!(CookieSecure::parse("auto"), Auto);
        assert_eq!(CookieSecure::parse(" 1 "), Always);
        assert_eq!(CookieSecure::parse("TRUE"), Always);
        assert_eq!(CookieSecure::parse("0"), Never);
        assert!(Auto.secure(true) && !Auto.secure(false));
        assert!(Always.secure(false));
        assert!(!Never.secure(true));
    }

    #[test]
    fn lecture_du_cookie() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; bl_session=AbC-_9%3D; b=2"),
        );
        assert_eq!(cookie(&h, SESSION_COOKIE).as_deref(), Some("AbC-_9="));
        assert_eq!(cookie(&h, "zz"), None);
    }
}
