//! Adresse IP du client et protocole d'origine (HTTP ou HTTPS), une seule fois par requête.
//!
//! L'adresse retenue est celle de la socket. Les en-têtes `X-Forwarded-For`,
//! `X-Real-IP` et `X-Forwarded-Proto` ne sont lus que si le pair TCP est un proxy de
//! confiance (`BL_TRUSTED_PROXIES`) ; sinon ils sont retirés de la requête, pour
//! qu'aucun code en aval ne puisse s'y fier. `X-Forwarded-For` est lu de droite à
//! gauche en sautant les proxys de confiance : la première adresse qui n'en est pas
//! un est le client (les valeurs plus à gauche sont écrites par le client lui-même).
//!
//! `BL_TRUSTED_PROXIES` : liste de CIDR ou d'adresses (IPv4, IPv6) séparés par des
//! virgules ou des espaces ; `none` = aucun proxy de confiance. Absente ou vide :
//! [`DEFAULT_TRUSTED`] (boucle locale, plages privées RFC 1918 et ULA IPv6), le cas
//! d'un conteneur Docker derrière un proxy sur le même hôte ou le même réseau local.

use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::OnceLock;

/// Proxys de confiance par défaut : boucle locale, RFC 1918, ULA IPv6 (`fc00::/7`).
pub const DEFAULT_TRUSTED: &str =
    "127.0.0.0/8, ::1/128, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, fc00::/7";

/// Adresse affichée ou utilisée comme clé quand aucune n'est connue.
pub const UNKNOWN_IP: &str = "inconnue";

/// Réseau `adresse/préfixe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    net: IpAddr,
    prefix: u8,
}

impl Cidr {
    /// `10.0.0.0/8`, `fd00::/8`, `192.168.1.10` (= /32), `::1` (= /128).
    pub fn parse(s: &str) -> Option<Cidr> {
        let s = s.trim();
        let (addr, prefix) = match s.split_once('/') {
            Some((a, p)) => (a.trim(), Some(p.trim().parse::<u8>().ok()?)),
            None => (s, None),
        };
        let net = canonical(addr.parse::<IpAddr>().ok()?);
        let max = if net.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Cidr { net, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.net, canonical(ip)) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(n) & mask == u32::from(a) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(n) & mask == u128::from(a) & mask
            }
            _ => false,
        }
    }
}

/// IPv4 écrite en IPv6 (`::ffff:192.168.1.2`, socket double pile) → IPv4.
fn canonical(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// Liste des proxys de confiance.
#[derive(Clone, Debug, Default)]
pub struct TrustedProxies(Vec<Cidr>);

impl TrustedProxies {
    /// Lit une liste ; rend aussi les entrées illisibles (ignorées).
    pub fn parse(spec: &str) -> (TrustedProxies, Vec<String>) {
        let spec = spec.trim();
        if spec.is_empty() {
            return Self::parse(DEFAULT_TRUSTED);
        }
        if spec.eq_ignore_ascii_case("none") {
            return (TrustedProxies(Vec::new()), Vec::new());
        }
        let mut nets = Vec::new();
        let mut bad = Vec::new();
        for item in spec.split([',', ' ', ';', '\n', '\t']) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            match Cidr::parse(item) {
                Some(c) => nets.push(c),
                None => bad.push(item.to_string()),
            }
        }
        (TrustedProxies(nets), bad)
    }

    /// Valeur de `BL_TRUSTED_PROXIES`, lue une fois (entrées illisibles signalées au journal).
    pub fn from_env() -> &'static TrustedProxies {
        static T: OnceLock<TrustedProxies> = OnceLock::new();
        T.get_or_init(|| {
            let raw = std::env::var("BL_TRUSTED_PROXIES").unwrap_or_default();
            let (t, bad) = Self::parse(&raw);
            if !bad.is_empty() {
                eprintln!(
                    "[serveur] BL_TRUSTED_PROXIES : entrée(s) ignorée(s) : {}",
                    bad.join(", ")
                );
            }
            t
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|c| c.contains(ip))
    }
}

/// Ce que l'on sait du client, calculé une fois par requête ([`layer`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientInfo {
    /// Adresse du client (`None` : inconnue, par exemple sans socket dans les tests).
    pub ip: Option<IpAddr>,
    /// Requête arrivée en HTTPS chez un proxy de confiance (`X-Forwarded-Proto`).
    pub https: bool,
    /// Le pair TCP est un proxy de confiance.
    pub via_trusted_proxy: bool,
}

impl ClientInfo {
    /// Adresse en texte (clé de limitation, affichage), `inconnue` à défaut.
    pub fn ip_string(&self) -> String {
        self.ip
            .map(|i| i.to_string())
            .unwrap_or_else(|| UNKNOWN_IP.into())
    }
}

/// Une entrée de `X-Forwarded-For` : `1.2.3.4`, `1.2.3.4:5678`, `2001:db8::1`, `[2001:db8::1]:443`.
fn parse_hop(raw: &str) -> Option<IpAddr> {
    let s = raw.trim().trim_matches('"');
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Some(canonical(ip));
    }
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return Some(canonical(sa.ip()));
    }
    s.strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .and_then(|x| x.parse::<Ipv6Addr>().ok())
        .map(|ip| canonical(IpAddr::V6(ip)))
}

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> impl Iterator<Item = &'a str> {
    h.get_all(name).into_iter().filter_map(|v| v.to_str().ok())
}

/// Adresse et protocole du client à partir du pair TCP et des en-têtes.
pub fn resolve(peer: Option<IpAddr>, h: &HeaderMap, trusted: &TrustedProxies) -> ClientInfo {
    let peer = peer.map(canonical);
    let Some(p) = peer.filter(|p| trusted.contains(*p)) else {
        return ClientInfo {
            ip: peer,
            https: false,
            via_trusted_proxy: false,
        };
    };
    let hops: Vec<&str> = header_str(h, "x-forwarded-for")
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut ip = p;
    if hops.is_empty() {
        if let Some(r) = header_str(h, "x-real-ip").next().and_then(parse_hop) {
            ip = r;
        }
    } else {
        for hop in hops.iter().rev() {
            // Entrée illisible : on s'arrête au dernier proxy de confiance.
            let Some(a) = parse_hop(hop) else { break };
            ip = a;
            if !trusted.contains(a) {
                break;
            }
        }
    }
    let https = header_str(h, "x-forwarded-proto")
        .next()
        .and_then(|v| v.split(',').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"));
    ClientInfo {
        ip: Some(ip),
        https,
        via_trusted_proxy: true,
    }
}

/// En-têtes de transfert d'un proxy : retirés quand le pair n'est pas de confiance.
const FORWARDING_HEADERS: [&str; 5] = [
    "x-forwarded-for",
    "x-forwarded-proto",
    "x-forwarded-host",
    "x-real-ip",
    "forwarded",
];

/// Calcule [`ClientInfo`] (extension de la requête) et retire les en-têtes de
/// transfert qu'un pair hors confiance aurait envoyés.
pub fn prepare(req: &mut Request, trusted: &TrustedProxies) -> ClientInfo {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let info = resolve(peer, req.headers(), trusted);
    if !info.via_trusted_proxy {
        for n in FORWARDING_HEADERS {
            req.headers_mut().remove(n);
        }
    }
    req.extensions_mut().insert(info.clone());
    info
}

/// Adresse du client d'une requête passée par [`prepare`] : la seule source d'IP du serveur.
pub fn client_ip(ext: &axum::http::Extensions) -> String {
    ext.get::<ClientInfo>()
        .map(ClientInfo::ip_string)
        .unwrap_or_else(|| UNKNOWN_IP.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn reseaux() {
        let (t, bad) = TrustedProxies::parse("");
        assert!(bad.is_empty());
        for a in [
            "127.0.0.1",
            "::1",
            "10.1.2.3",
            "172.17.0.1",
            "172.31.255.255",
            "192.168.1.16",
            "fd12::5",
            "::ffff:192.168.1.2",
        ] {
            assert!(t.contains(ip(a)), "{a}");
        }
        for a in [
            "8.8.8.8",
            "172.32.0.1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
            "fe80::1",
        ] {
            assert!(!t.contains(ip(a)), "{a}");
        }
        let (t, bad) = TrustedProxies::parse("192.168.1.10 2001:db8::/32, x/3, 10.0.0.0/33");
        assert_eq!(bad, vec!["x/3".to_string(), "10.0.0.0/33".to_string()]);
        assert!(t.contains(ip("192.168.1.10")));
        assert!(!t.contains(ip("192.168.1.11")));
        assert!(t.contains(ip("2001:db8:ffff::1")));
        assert!(Cidr::parse("0.0.0.0/0").unwrap().contains(ip("1.2.3.4")));
        let (t, _) = TrustedProxies::parse("none");
        assert!(!t.contains(ip("127.0.0.1")));
    }

    #[test]
    fn pair_hors_confiance_en_tetes_ignores() {
        let (t, _) = TrustedProxies::parse("");
        let h = headers(&[
            ("x-forwarded-for", "1.1.1.1"),
            ("x-real-ip", "2.2.2.2"),
            ("x-forwarded-proto", "https"),
        ]);
        let i = resolve(Some(ip("203.0.113.7")), &h, &t);
        assert_eq!(i.ip, Some(ip("203.0.113.7")));
        assert!(!i.https && !i.via_trusted_proxy);
        let i = resolve(None, &h, &t);
        assert_eq!(i.ip_string(), UNKNOWN_IP);
        assert!(!i.https);
    }

    #[test]
    fn proxy_de_confiance_lu_de_droite_a_gauche() {
        let (t, _) = TrustedProxies::parse("");
        // Le client a forgé « 6.6.6.6 » ; le proxy a ajouté l'adresse réelle.
        let h = headers(&[
            ("x-forwarded-for", "6.6.6.6, 198.51.100.9"),
            ("x-forwarded-for", "10.0.0.5"),
            ("x-forwarded-proto", "https"),
        ]);
        let i = resolve(Some(ip("172.17.0.1")), &h, &t);
        assert_eq!(i.ip, Some(ip("198.51.100.9")));
        assert!(i.https && i.via_trusted_proxy);
        // Client du réseau local : toutes les entrées sont de confiance → la plus à gauche.
        let h = headers(&[("x-forwarded-for", "192.168.1.30, 192.168.1.2")]);
        let i = resolve(Some(ip("127.0.0.1")), &h, &t);
        assert_eq!(i.ip, Some(ip("192.168.1.30")));
        assert!(!i.https);
        // Formes avec port, IPv6 entre crochets, entrée illisible.
        let h = headers(&[("x-forwarded-for", "[2001:db8::7]:443")]);
        assert_eq!(resolve(Some(ip("::1")), &h, &t).ip, Some(ip("2001:db8::7")));
        let h = headers(&[("x-forwarded-for", "203.0.113.4:5555")]);
        assert_eq!(resolve(Some(ip("::1")), &h, &t).ip, Some(ip("203.0.113.4")));
        let h = headers(&[("x-forwarded-for", "1.2.3.4, unknown, 10.0.0.9")]);
        assert_eq!(
            resolve(Some(ip("10.0.0.1")), &h, &t).ip,
            Some(ip("10.0.0.9"))
        );
        // Sans X-Forwarded-For : X-Real-IP, sinon le pair.
        let h = headers(&[("x-real-ip", "198.51.100.1")]);
        assert_eq!(
            resolve(Some(ip("10.0.0.1")), &h, &t).ip,
            Some(ip("198.51.100.1"))
        );
        assert_eq!(
            resolve(Some(ip("::ffff:10.0.0.1")), &HeaderMap::new(), &t).ip,
            Some(ip("10.0.0.1"))
        );
    }
}
