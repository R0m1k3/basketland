//! Client HTTP sortant (équivalent de `src/lib/http.ts`) : User-Agent de
//! navigateur, délai de 20 s, 2 nouvelles tentatives sur erreur réseau ou 5xx.

use reqwest::Client;
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

pub const BROWSER_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

pub fn client() -> &'static Client {
    static C: OnceLock<Client> = OnceLock::new();
    C.get_or_init(|| {
        Client::builder()
            .user_agent(BROWSER_UA)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("client HTTP")
    })
}

/// Attente maximale accordée à un `Retry-After` (au-delà, on rend la 429 telle quelle).
const RETRY_AFTER_MAX: Duration = Duration::from_secs(10);

/// Délai demandé par `Retry-After` (secondes entières), borné ; `None` si absent,
/// illisible ou trop long.
pub fn retry_after(value: Option<&str>) -> Option<Duration> {
    let secs: u64 = value?.trim().parse().ok()?;
    let d = Duration::from_secs(secs);
    (d <= RETRY_AFTER_MAX).then_some(d)
}

/// GET avec nouvelles tentatives ; rend la dernière réponse (même en erreur 4xx).
/// Sur 429 : attend `Retry-After` (au lieu de retenter vite) ; pas de pause après
/// la dernière tentative.
pub async fn get_with_retry(
    url: &str,
    accept: &str,
    retries: u32,
) -> Result<reqwest::Response, String> {
    let mut last = String::new();
    for attempt in 0..=retries {
        let mut pause = Duration::from_millis(500 * (attempt as u64 + 1));
        match client()
            .get(url)
            .header("Accept", accept)
            .header("Accept-Language", "en-US,en;q=0.9")
            .send()
            .await
        {
            Ok(res) if res.status().is_server_error() && attempt < retries => {
                last = format!("HTTP {} pour {url}", res.status().as_u16())
            }
            Ok(res) if res.status().as_u16() == 429 && attempt < retries => {
                let wait = retry_after(
                    res.headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok()),
                );
                match wait {
                    Some(d) => pause = d,
                    None => return Ok(res),
                }
                last = format!("HTTP 429 pour {url}")
            }
            Ok(res) => return Ok(res),
            Err(e) => {
                last = if e.is_timeout() {
                    "The operation was aborted due to timeout".into()
                } else {
                    "fetch failed".into()
                }
            }
        }
        if attempt < retries {
            tokio::time::sleep(pause).await;
        }
    }
    Err(last)
}

type Flight<T> = futures_util::future::Shared<futures_util::future::BoxFuture<'static, Option<T>>>;

/// Appels dédoublonnés par clé (effet de troupeau) : tant qu'un appel pour une
/// clé est en cours, les autres demandes de cette clé attendent SON résultat au
/// lieu de refaire la requête. L'appel est lancé dans sa propre tâche (il va au
/// bout même si le premier demandeur s'en va) et la clé est libérée quoi qu'il
/// arrive (fin, panique).
pub struct SingleFlight<T: Clone + Send + Sync + 'static> {
    inflight: std::sync::Mutex<Vec<(String, Flight<T>)>>,
}

/// Libère la clé de la table à la fin de la tâche, même en cas de panique.
struct Slot<T: Clone + Send + Sync + 'static>(&'static SingleFlight<T>, String);

impl<T: Clone + Send + Sync + 'static> Drop for Slot<T> {
    fn drop(&mut self) {
        self.0.map().retain(|(k, _)| *k != self.1);
    }
}

impl<T: Clone + Send + Sync + 'static> Default for SingleFlight<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone + Send + Sync + 'static> SingleFlight<T> {
    pub const fn new() -> Self {
        SingleFlight {
            inflight: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn map(&self) -> std::sync::MutexGuard<'_, Vec<(String, Flight<T>)>> {
        self.inflight.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Résultat de `make()` pour `key`, partagé avec les appels simultanés.
    /// `None` : la tâche s'est arrêtée (panique) sans résultat.
    pub async fn run<F, Fut>(&'static self, key: &str, make: F) -> Option<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = T> + Send + 'static,
    {
        use futures_util::FutureExt;
        let shared = {
            let mut map = self.map();
            if let Some((_, f)) = map.iter().find(|(k, _)| k == key) {
                f.clone()
            } else {
                let fut = make();
                let slot_key = key.to_string();
                let f: Flight<T> = async move {
                    let _slot = Slot(self, slot_key);
                    // Une panique de l'appel rend `None` à tous (au lieu de les faire paniquer).
                    futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(fut))
                        .await
                        .ok()
                }
                .boxed()
                .shared();
                map.push((key.to_string(), f.clone()));
                tokio::spawn(f.clone());
                f
            }
        };
        shared.await
    }
}

/// `fetchJson` : JSON d'une URL, erreur `HTTP <statut> pour <url>` hors 2xx.
pub async fn fetch_json(url: &str) -> Result<Value, String> {
    let res = get_with_retry(url, "application/json", 2).await?;
    if !res.status().is_success() {
        return Err(format!("HTTP {} pour {url}", res.status().as_u16()));
    }
    let text = res.text().await.map_err(|e| e.to_string())?;
    crate::jsval::js_parse(&text).ok_or_else(|| format!("réponse JSON invalide pour {url}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn appels_simultanes_partages_puis_cle_liberee() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SF: SingleFlight<usize> = SingleFlight::new();
        static N: AtomicUsize = AtomicUsize::new(0);
        let call = || {
            SF.run("k", || async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                N.fetch_add(1, Ordering::SeqCst) + 1
            })
        };
        let (a, b, c) = tokio::join!(call(), call(), call());
        assert_eq!((a, b, c), (Some(1), Some(1), Some(1)));
        assert_eq!(
            N.load(Ordering::SeqCst),
            1,
            "un seul appel pour trois demandes"
        );
        // Clé libérée : un appel suivant refait la requête.
        assert_eq!(call().await, Some(2));
    }

    #[tokio::test]
    async fn panique_de_l_appel_libere_la_cle() {
        static SF: SingleFlight<u8> = SingleFlight::new();
        let r = SF.run("p", || async { panic!("boum") }).await;
        assert_eq!(r, None);
        assert_eq!(SF.run("p", || async { 7 }).await, Some(7));
    }

    #[test]
    fn retry_after_lu_et_borne() {
        assert_eq!(retry_after(Some("2")), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(Some(" 0 ")), Some(Duration::ZERO));
        assert_eq!(retry_after(Some("3600")), None);
        assert_eq!(retry_after(Some("Wed, 21 Oct 2026 07:28:00 GMT")), None);
        assert_eq!(retry_after(None), None);
    }

    /// Serveur minimal : rend les réponses dans l'ordre, une par connexion.
    async fn serveur(
        reponses: Vec<&'static str>,
    ) -> (String, tokio::task::JoinHandle<Vec<std::time::Instant>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        let h = tokio::spawn(async move {
            let mut t = vec![];
            for r in reponses {
                let (mut s, _) = l.accept().await.unwrap();
                let mut b = [0u8; 2048];
                let _ = s.read(&mut b).await;
                t.push(std::time::Instant::now());
                s.write_all(r.as_bytes()).await.unwrap();
            }
            t
        });
        (url, h)
    }

    #[tokio::test]
    async fn un_429_attend_retry_after_puis_reussit() {
        let (url, h) = serveur(vec![
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        ])
        .await;
        let res = get_with_retry(&url, "*/*", 2).await.unwrap();
        assert_eq!(res.status().as_u16(), 200);
        let t = h.await.unwrap();
        assert!(
            t[1] - t[0] >= Duration::from_millis(950),
            "attente {:?}",
            t[1] - t[0]
        );
    }

    #[tokio::test]
    async fn pas_de_pause_apres_la_derniere_tentative() {
        let (url, _h) = serveur(vec![
            "HTTP/1.1 500 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ])
        .await;
        // Client créé avant le chrono (lent sur le runner) ; une pause après
        // la dernière tentative durerait 500 ms à elle seule.
        let _ = client();
        let t0 = std::time::Instant::now();
        let r = get_with_retry(&url, "*/*", 0).await.unwrap();
        assert_eq!(r.status().as_u16(), 500);
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
    }
}
