use basketland_server::{app, cron, db, node, proxy, schema, state, video};
use std::future::IntoFuture;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};

/// Adresse du contrôle de santé : celle où le serveur écoute (`BL_LISTEN_HOST`),
/// ou le bouclage local quand il écoute sur toutes les interfaces (vide, `0.0.0.0`,
/// `::`) ou sur un nom qui n'est pas une adresse IP.
fn health_addr(host: Option<&str>, port: u16) -> SocketAddr {
    use std::net::{IpAddr, Ipv4Addr};
    let ip = host
        .map(str::trim)
        .and_then(|h| {
            h.trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
                .ok()
        })
        .filter(|ip| !ip.is_unspecified())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    SocketAddr::new(ip, port)
}

/// `GET /api/health` sur le port local (`PORT`, 3012) et l'adresse d'écoute
/// (`BL_LISTEN_HOST`) : 0 si 200, sinon 1.
/// La raison est écrite sur la sortie : Docker la garde dans le journal du
/// contrôle (`docker inspect --format '{{json .State.Health}}' basketland`).
fn health_check() -> i32 {
    use std::io::{Read, Write};
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3012);
    let addr = health_addr(std::env::var("BL_LISTEN_HOST").ok().as_deref(), port);
    let res = (|| -> std::io::Result<String> {
        // 2 s + 2 s : sous le délai de Docker (5 s), sinon il tue le contrôle
        // avant que la raison soit écrite.
        let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.set_write_timeout(Some(Duration::from_secs(1)))?;
        s.write_all(format!("GET /api/health HTTP/1.0\r\nHost: {addr}\r\n\r\n").as_bytes())?;
        let mut head = [0u8; 12];
        s.read_exact(&mut head)?;
        Ok(String::from_utf8_lossy(&head).into_owned())
    })();
    match res {
        Ok(head) if head.starts_with("HTTP/1.") && head.get(9..12) == Some("200") => {
            println!("ok");
            0
        }
        Ok(head) => {
            println!("/api/health sur {addr} : réponse « {} »", head.trim());
            1
        }
        Err(e) => {
            println!("/api/health sur {addr} : {e}");
            1
        }
    }
}

#[tokio::main]
async fn main() {
    // Récupération d'accès : `basketland-server reset-password <identifiant> <mot-de-passe>`.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("reset-password") {
        std::process::exit(basketland_server::reset_password::run(&args[2..]));
    }
    // Banc de traduction : `basketland-server bench translate [--models a,b]`.
    if args.get(1).map(String::as_str) == Some("bench") {
        std::process::exit(basketland_server::bench::run(&args[2..]).await);
    }
    // Variantes .br/.gz de l'interface (build de l'image) : `basketland-server precompress <dossier>`.
    if args.get(1).map(String::as_str) == Some("precompress") {
        std::process::exit(basketland_server::precompress::run(&args[2..]));
    }
    // Contrôle de santé de l'image (HEALTHCHECK) : `basketland-server health`.
    if args.get(1).map(String::as_str) == Some("health") {
        std::process::exit(health_check());
    }
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3012);
    let host = std::env::var("BL_LISTEN_HOST")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "0.0.0.0".into());
    let node_url = std::env::var("BL_NODE_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", node::node_port()));

    // Le serveur passe après les services du NAS si la mémoire manque (ses
    // processus lourds, eux, passent en tout premier : `lower_priority`).
    basketland_server::media::mem_guard::protect_host(std::process::id(), 300);
    let st = state::AppState::new(
        db::Db::new(db::default_db_path()),
        proxy::Upstream::new(&node_url),
        video::Video::new(),
    );
    // Vérifications lentes faites une fois, hors des requêtes.
    tokio::task::spawn_blocking(|| {
        state::ffmpeg_available();
        state::node_version();
    });

    let addr: SocketAddr = match format!("{host}:{port}").parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("[serveur] adresse d'écoute invalide {host}:{port} : {e}");
            std::process::exit(1);
        }
    };
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[serveur] écoute impossible sur {addr} : {e}");
            std::process::exit(1);
        }
    };
    // Base créée et migrée avant tout (Node la trouve prête ; il applique
    // encore son propre schéma, identique et idempotent).
    let db_path = db::default_db_path();
    match tokio::task::spawn_blocking(move || schema::ensure_schema(&db_path)).await {
        Ok(Ok(())) => {}
        // Migration en échec ou base plus récente que le binaire : on ne
        // démarre pas (le conteneur le dit au lieu d'écrire dans un schéma inconnu).
        Ok(Err(e)) => {
            eprintln!("[serveur] {e}");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("[serveur] schéma de la base : {e}");
            std::process::exit(1);
        }
    }
    // Doublage français, Parakeet v2 et Hunyuan-MT 2025 retirés : leurs
    // modèles (plusieurs Go) et les pistes doublées (audio) ne servent plus.
    tokio::task::spawn_blocking(|| {
        let models = basketland_server::media::local_ai::models_dir();
        let (removed, freed) = basketland_server::media::local_ai::purge_retired_models(&models);
        if !removed.is_empty() {
            println!(
                "[serveur] modèles retirés (voix du doublage, Parakeet v2, Hunyuan-MT) effacés : {} dossier(s), {:.1} Go libérés",
                removed.len(),
                freed as f64 / 1e9
            );
        }
        let dir = basketland_server::ingest::data_dir().join("dub");
        if dir.is_dir() {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => println!(
                    "[serveur] doublage retiré : pistes doublées effacées ({})",
                    dir.display()
                ),
                Err(e) => eprintln!("[serveur] {} non effacé : {e}", dir.display()),
            }
        }
    });
    // Node n'est lancé qu'une fois le port public obtenu : jamais d'application orpheline.
    // Interface statique servie par Rust (`BL_STATIC_DIR`) : plus de Node.
    let static_dir = state::static_dir_from_env();
    let mut child = match node::NodeConfig::from_env().filter(|_| static_dir.is_none()) {
        Some(cfg) => match node::spawn(&cfg) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!(
                    "[serveur] impossible de lancer l'application Node ({}) : {e}",
                    cfg.cmd.join(" ")
                );
                std::process::exit(1);
            }
        },
        None => None,
    };

    match &static_dir {
        Some(d) => println!(
            "[serveur] Basketland (Rust {}) sur http://{addr}, interface servie depuis {}",
            env!("CARGO_PKG_VERSION"),
            d.display()
        ),
        None => println!(
            "[serveur] Basketland (Rust {}) sur http://{addr}, application Node relayée sur {node_url}",
            env!("CARGO_PKG_VERSION")
        ),
    }

    let mut term = signal(SignalKind::terminate()).expect("signal SIGTERM");
    let mut int = signal(SignalKind::interrupt()).expect("signal SIGINT");
    // Tous les jobs (calendrier, stats, replays, VF, analyses, pré-traductions) ; Node n'en lance plus.
    cron::start(st.clone());
    // Connexions simultanées choisies dans les Paramètres (audio des tronçons).
    let db = st.db.clone();
    tokio::spawn(async move {
        if let Ok(s) = db.run(basketland_server::settings::Settings::load).await {
            basketland_server::settings::apply_settings(&s);
        }
    });
    // Adresse de la socket : base de l'adresse du client (`client.rs`).
    let media = st.media.clone();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(
        listener,
        app(st).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = stop_rx.await;
    })
    .into_future();
    tokio::pin!(server);

    let mut by_signal = false;
    let code = tokio::select! {
        r = &mut server => {
            if let Err(e) = r { eprintln!("[serveur] arrêt sur erreur : {e}"); }
            1
        }
        status = async { match child.as_mut() { Some(c) => c.wait().await.ok(), None => std::future::pending().await } } => {
            // Node arrêté : le conteneur redémarre le tout (restart: unless-stopped).
            eprintln!("[serveur] l'application Node s'est arrêtée ({status:?}) : arrêt du serveur");
            1
        }
        _ = term.recv() => { by_signal = true; 0 },
        _ = int.recv() => { by_signal = true; 0 },
    };
    if by_signal {
        // Arrêt propre en moins de 8 s (Docker laisse 10 s avant SIGKILL) :
        // plus de nouvelles connexions, travail de traduction interrompu (il
        // reprendra au démarrage, sans compter d'échec), puis les processus
        // restants (ffmpeg, Whisper, Ollama lancé par nous) reçoivent SIGTERM.
        println!("[serveur] arrêt demandé");
        let _ = stop_tx.send(());
        let work = async {
            media.commentary.shutdown(Duration::from_secs(4)).await;
            basketland_server::media::proc::terminate_all(Duration::from_secs(2)).await
        };
        let (_, forced) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(4), &mut server),
            tokio::time::timeout(Duration::from_secs(6), work)
        );
        if let Ok(n) = forced {
            if n > 0 {
                eprintln!("[serveur] {n} processus tué(s) de force");
            }
        }
    }
    if let Some(c) = child.as_mut() {
        node::stop(c, Duration::from_secs(1)).await;
    }
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::health_addr;

    #[test]
    fn controle_de_sante_sur_l_adresse_d_ecoute() {
        let a = |h: Option<&str>| health_addr(h, 3012).to_string();
        assert_eq!(a(None), "127.0.0.1:3012");
        assert_eq!(a(Some("")), "127.0.0.1:3012");
        assert_eq!(a(Some("0.0.0.0")), "127.0.0.1:3012");
        assert_eq!(a(Some("::")), "127.0.0.1:3012");
        assert_eq!(a(Some("localhost")), "127.0.0.1:3012");
        assert_eq!(a(Some("192.168.1.20")), "192.168.1.20:3012");
        assert_eq!(a(Some("::1")), "[::1]:3012");
        assert_eq!(a(Some("[::1]")), "[::1]:3012");
    }
}
