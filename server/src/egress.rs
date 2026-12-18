//! Liste unique des hôtes que le serveur peut contacter (S2, anti-SSRF) : pages de
//! basketball-video.com (liens « Server »), pages d'embed et médias d'ok.ru (manifestes
//! HLS et DASH, MP4, segments, redirections). Tout le reste est refusé : `https`
//! exigé, jamais d'adresse IP (privée, loopback ou publique), jamais d'identifiants
//! dans l'URL ni de port inhabituel.

use regex::Regex;
use std::sync::OnceLock;

/// Hôtes (et leurs sous-domaines) autorisés.
const HOSTS: &[&str] = &[
    "basketball-video.com",
    "vkuser.net",
    "okcdn.ru",
    "mycdn.me",
    "ok.ru",
    "vk.com",
    "userapi.com",
    "vkuseraudio.net",
    "vkuservideo.net",
];

fn host_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        let alt = HOSTS
            .iter()
            .map(|h| regex::escape(h))
            .collect::<Vec<_>>()
            .join("|");
        Regex::new(&format!(r"(?i)(^|\.)({alt})$")).expect("regex des hôtes")
    })
}

/// L'URL peut-elle être contactée ?
pub fn is_allowed_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| is_allowed(&u))
}

/// Même règle sur une URL déjà analysée (redirections).
pub fn is_allowed(u: &url::Url) -> bool {
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    if u.port().is_some_and(|p| p != 443) {
        return false;
    }
    match u.host() {
        Some(url::Host::Domain(d)) => host_re().is_match(d.trim_end_matches('.')),
        // Adresses IP (privées, loopback ou non) : toujours refusées.
        _ => false,
    }
}

/// Politique de redirection des clients qui suivent les redirections : chaque saut
/// est validé, 10 au plus.
pub fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("trop de redirections")
        } else if is_allowed(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirection refusée")
        }
    })
}

/// Protocoles que ffmpeg peut ouvrir : fichiers locaux, tube d'entrée et HTTP(S).
/// Sans cela, une playlist piégée ferait lire `concat:`, `subfile:`, `udp:`…
pub const FFMPEG_PROTOCOLS: &str = "file,pipe,http,https,tcp,tls,crypto";

/// Arguments d'entrée de ffmpeg (à placer avant `-i`).
pub fn ffmpeg_protocol_args() -> [String; 2] {
    ["-protocol_whitelist".into(), FFMPEG_PROTOCOLS.into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotes_autorises() {
        assert!(is_allowed_url("https://ok.ru/videoembed/1"));
        assert!(is_allowed_url("https://ok6-29.vkuser.net/a.ts?x=1"));
        assert!(is_allowed_url("https://OK.RU:443/x"));
        assert!(is_allowed_url("https://basketball-video.com/2025-2026/x"));
        assert!(is_allowed_url("https://www.basketball-video.com/x"));
    }

    #[test]
    fn hotes_et_adresses_refuses() {
        for u in [
            "https://127.0.0.1:11434/api/tags",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://10.0.0.5/x",
            "https://169.254.169.254/latest/meta-data",
            "https://93.184.216.34/x",
            "http://ok.ru/x",
            "https://ok.ru:8443/x",
            "https://user:pw@ok.ru/x",
            "https://ok.ru.evil.com/x",
            "https://evilok.ru/x",
            "https://localhost/x",
            "ftp://ok.ru/x",
            "pas une url",
        ] {
            assert!(!is_allowed_url(u), "{u} devrait être refusée");
        }
    }

    #[test]
    fn ffmpeg_sans_protocoles_dangereux() {
        for p in ["concat", "subfile", "udp", "rtp", "data", "ftp", "gopher"] {
            assert!(!FFMPEG_PROTOCOLS.split(',').any(|x| x == p), "{p}");
        }
        assert_eq!(ffmpeg_protocol_args()[0], "-protocol_whitelist");
    }
}
