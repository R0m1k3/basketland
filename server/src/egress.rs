//! Sorties du serveur (S2, anti-SSRF), à deux niveaux :
//!
//! - **médias** ([`is_allowed`], liste stricte) : pages d'embed, manifestes HLS et
//!   DASH, MP4, segments et redirections d'ok.ru/vk, ffmpeg ;
//! - **pages** ([`is_public_page_url`]) : basketball-video.com et les pages
//!   intermédiaires des liens « Server » (nbaontv.com, nhlgamestoday.com… : hôtes qui
//!   changent), donc tout hôte public en https. Le nom ne doit pas être une adresse IP
//!   ni un nom local, et l'adresse RÉSOLUE doit être publique : vérifiée à la
//!   connexion par [`PublicResolver`] (pas de DNS rebinding).
//!
//! Dans les deux cas : `https` exigé, ni identifiants dans l'URL ni port inhabituel.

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

/// Page publique : https, nom de domaine (ni IP littérale ni nom local), sans
/// identifiants ni port inhabituel. L'adresse résolue est contrôlée à la connexion.
pub fn is_public_page_url(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    is_public_page(&u)
}

pub fn is_public_page(u: &url::Url) -> bool {
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    if u.port().is_some_and(|p| p != 443) {
        return false;
    }
    let Some(url::Host::Domain(d)) = u.host() else {
        return false;
    };
    let d = d.trim_end_matches('.').to_ascii_lowercase();
    d.contains('.')
        && !d.ends_with(".localhost")
        && !d.ends_with(".local")
        && !d.ends_with(".internal")
        && !d.ends_with(".lan")
        && !d.ends_with(".home.arpa")
}

/// Adresse joignable depuis Internet ? Refuse privée, loopback, link-local, ULA,
/// CGNAT, non spécifiée, multicast, documentation, réservée et IPv4 intégrée à IPv6.
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
                || o[0] >= 240)
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let s = v.segments();
            // NAT64 (64:ff9b::/96) : l'IPv4 est dans les 32 derniers bits.
            if s[0] == 0x64 && s[1] == 0xff9b && s[2..6].iter().all(|x| *x == 0) {
                let [a, b] = [s[6].to_be_bytes(), s[7].to_be_bytes()];
                return is_public_ip(IpAddr::V4(std::net::Ipv4Addr::new(a[0], a[1], b[0], b[1])));
            }
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || s[0] == 0)
        }
    }
}

/// Résolution DNS d'un nom, réduite aux adresses publiques ; erreur s'il n'en reste aucune.
pub async fn lookup_public(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let all = tokio::net::lookup_host((host, 0)).await?;
    let ok: Vec<_> = all.filter(|a| is_public_ip(a.ip())).collect();
    if ok.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "adresse non publique",
        ));
    }
    Ok(ok)
}

/// Résolveur des clients sortants : seules les adresses publiques sont connectables,
/// l'adresse contrôlée est celle à laquelle on se connecte (pas de DNS rebinding).
pub struct PublicResolver;

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addrs = lookup_public(name.as_str()).await?;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Redirections d'une requête de PAGE : chaque saut doit être une page publique
/// (ou un hôte média), 10 au plus.
pub fn page_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("trop de redirections")
        } else if is_public_page(attempt.url()) || is_allowed(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirection refusée")
        }
    })
}

/// Politique de redirection des clients de MÉDIAS : chaque saut est validé sur la
/// liste stricte, 10 au plus.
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
    fn pages_publiques() {
        for u in [
            "https://nbaontv.com/nba-games-on-tv-today-december-1-2026/",
            "https://nhlgamestoday.com/x",
            "https://basketball-video.com/x/2/",
            "https://ok.ru/videoembed/1",
        ] {
            assert!(is_public_page_url(u), "{u}");
        }
        for u in [
            "http://nbaontv.com/x",
            "https://127.0.0.1/x",
            "https://127.0.0.1:11434/api/tags",
            "https://localhost/x",
            "https://localhost:11434/x",
            "https://10.1.2.3/x",
            "https://192.168.1.10/x",
            "https://[::1]/x",
            "https://[fd00::1]/x",
            "https://nas/x",
            "https://x.local/x",
            "https://nbaontv.com:8080/x",
            "https://u:p@nbaontv.com/x",
            "file:///etc/passwd",
        ] {
            assert!(!is_public_page_url(u), "{u}");
        }
    }

    #[test]
    fn adresses_publiques() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for a in ["8.8.8.8", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(is_public_ip(ip(a)), "{a}");
        }
        for a in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.5.5",
            "192.168.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
        ] {
            assert!(!is_public_ip(ip(a)), "{a}");
        }
    }

    #[tokio::test]
    async fn nom_qui_resout_vers_loopback_refuse() {
        assert!(lookup_public("localhost").await.is_err());
        // Branchement dans un client : la connexion à un nom local échoue sans
        // atteindre le serveur.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let h = hit.clone();
        tokio::spawn(async move {
            if l.accept().await.is_ok() {
                h.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let c = reqwest::Client::builder()
            .dns_resolver(std::sync::Arc::new(PublicResolver))
            .no_proxy()
            .build()
            .unwrap();
        assert!(c
            .get(format!("http://localhost:{port}/"))
            .send()
            .await
            .is_err());
        assert!(!hit.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn ffmpeg_sans_protocoles_dangereux() {
        for p in ["concat", "subfile", "udp", "rtp", "data", "ftp", "gopher"] {
            assert!(!FFMPEG_PROTOCOLS.split(',').any(|x| x == p), "{p}");
        }
        assert_eq!(ffmpeg_protocol_args()[0], "-protocol_whitelist");
    }
}
