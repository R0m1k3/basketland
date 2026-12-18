//! Couche commune à toutes les réponses : adresse du client ([`crate::client`]) et
//! en-têtes de sécurité (S4).
//!
//! CSP : l'interface est un export statique de Next (scripts d'hydratation en ligne
//! `self.__next_f.push(…)`, différents à chaque build : ni nonce ni empreinte
//! possibles), d'où `'unsafe-inline'` pour les scripts et les styles ; aucun script
//! externe, pas d'`eval`. hls.js lance son worker depuis un `blob:` et lit la vidéo
//! par MediaSource (`blob:`). Images : logos et photos ESPN, écussons Euroleague
//! (hôtes variables) → toute image en HTTPS, sans risque d'exécution.

use crate::client::{self, TrustedProxies};
use axum::extract::Request;
use axum::http::{header, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;

pub const CSP: &str = "default-src 'self'; \
script-src 'self' 'unsafe-inline'; \
style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob: https:; \
font-src 'self' data:; \
connect-src 'self'; \
media-src 'self' blob:; \
worker-src 'self' blob:; \
manifest-src 'self'; \
object-src 'none'; \
base-uri 'self'; \
form-action 'self'; \
frame-ancestors 'none'";

/// HSTS, seulement quand le proxy de confiance a reçu la requête en HTTPS.
pub const HSTS: &str = "max-age=31536000";

/// Couche axum : [`client::prepare`] puis en-têtes de sécurité sur la réponse
/// (ceux posés par un gestionnaire sont gardés).
pub async fn layer(mut req: Request, next: Next) -> Response {
    let info = client::prepare(&mut req, TrustedProxies::from_env());
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    let mut set = |name: HeaderName, value: &'static str| {
        h.entry(name)
            .or_insert_with(|| HeaderValue::from_static(value));
    };
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::X_FRAME_OPTIONS, "DENY");
    set(header::REFERRER_POLICY, "same-origin");
    set(header::CONTENT_SECURITY_POLICY, CSP);
    if info.https {
        set(header::STRICT_TRANSPORT_SECURITY, HSTS);
    }
    res
}
