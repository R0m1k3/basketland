//! Récupération d'accès (équivalent de `scripts/reset-password.mjs`) :
//!
//! ```text
//! docker exec -it basketland basketland-server reset-password <identifiant>
//! echo 'nouveau-mot-de-passe' | docker exec -i basketland basketland-server reset-password <identifiant>
//! ```
//!
//! Le mot de passe est lu sur l'entrée standard (saisie masquée au terminal), pour ne
//! pas apparaître dans la liste des processus ni l'historique du shell. L'ancienne
//! forme `<identifiant> <mot-de-passe>` marche encore, avec un avertissement.
//!
//! - crée le compte (ADMINISTRATEUR) s'il n'existe pas ;
//! - ferme toutes ses sessions ouvertes ;
//! - même empreinte que l'application (`scrypt$N$r$p$sel$empreinte`) ;
//! - même base que le serveur (`DB_PATH`, sinon `DATA_DIR`, `/data` ou
//!   `./data` + `basketland.db`), créée et migrée au besoin.
//!
//! Codes de sortie : 0 fait, 1 erreur, 2 usage.

use crate::accounts::{hash_password, js_len};
use crate::db::default_db_path;
use crate::js::{jsre, trim};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::path::Path;

const USAGE: &str = "Usage : basketland-server reset-password <identifiant>   (le mot de passe est lu sur l'entrée standard)";

/// `docker exec` tourne en root par défaut, le serveur en `node` : des
/// fichiers -wal/-shm créés par root le bloqueraient. On prend donc
/// l'identité du propriétaire de la base (ou de son dossier) avant de l'ouvrir :
/// groupes supplémentaires vidés, puis gid, puis uid (dans cet ordre : une fois
/// l'uid changé, on ne pourrait plus changer le reste). Chaque retour est
/// vérifié : si l'identité n'a pas vraiment changé, on s'arrête.
pub(crate) fn drop_root(db_file: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid ne fait que lire l'identité du processus.
    if unsafe { libc::getuid() } != 0 {
        return Ok(());
    }
    let reference = if db_file.exists() {
        Some(db_file)
    } else {
        db_file.parent().filter(|d| d.exists())
    };
    let Some(meta) = reference.and_then(|r| std::fs::metadata(r).ok()) else {
        return Ok(());
    };
    if meta.uid() == 0 {
        return Ok(());
    }
    let (uid, gid) = (meta.uid(), meta.gid());
    // SAFETY: changement d'identité du processus, sans fil lancé à ce stade.
    unsafe {
        if libc::setgroups(0, std::ptr::null()) != 0 {
            return Err(format!(
                "setgroups a échoué : {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::setgid(gid) != 0 {
            return Err(format!(
                "setgid({gid}) a échoué : {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::setuid(uid) != 0 {
            return Err(format!(
                "setuid({uid}) a échoué : {}",
                std::io::Error::last_os_error()
            ));
        }
        if libc::getuid() != uid || libc::geteuid() != uid || libc::getgid() != gid {
            return Err("l'identité du processus n'a pas changé".into());
        }
        // Retour à root impossible : sinon l'abandon n'est pas définitif.
        if libc::setuid(0) == 0 {
            return Err("le processus peut encore redevenir root".into());
        }
    }
    Ok(())
}

/// Lit le mot de passe sur l'entrée standard. Au terminal : saisie sans écho,
/// demandée deux fois ; sinon (tube) : une ligne.
fn read_password_stdin() -> Result<Option<String>, String> {
    use std::io::{BufRead, Write};
    let tty = unsafe { libc::isatty(0) } == 1;
    let mut read = |prompt: &str| -> Result<String, String> {
        let mut saved: Option<libc::termios> = None;
        if tty {
            eprint!("{prompt}");
            let _ = std::io::stderr().flush();
            // SAFETY: structure remplie par tcgetattr avant tout usage.
            unsafe {
                let mut t: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(0, &mut t) == 0 {
                    saved = Some(t);
                    t.c_lflag &= !libc::ECHO;
                    libc::tcsetattr(0, libc::TCSANOW, &t);
                }
            }
        }
        let mut line = String::new();
        let r = std::io::stdin().lock().read_line(&mut line);
        if let Some(t) = saved {
            // SAFETY: restaure les réglages lus plus haut.
            unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) };
            eprintln!();
        }
        r.map_err(|e| e.to_string())?;
        Ok(line.trim_end_matches(['\n', '\r']).to_string())
    };
    let first = read("Nouveau mot de passe : ")?;
    if first.is_empty() {
        return Ok(None);
    }
    if tty && read("Confirmez le mot de passe : ")? != first {
        return Err("les deux saisies ne correspondent pas.".into());
    }
    Ok(Some(first))
}

/// Met à jour (ou crée) le compte ; message de réussite.
fn apply(db_file: &Path, username: &str, password: &str) -> Result<String, String> {
    crate::schema::ensure_schema(db_file)?;
    let mut c = rusqlite::Connection::open(db_file).map_err(|e| e.to_string())?;
    c.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    c.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    let hash = hash_password(password);
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let existing: Option<(i64, String)> = tx
        .query_row(
            "SELECT id, role FROM users WHERE username = ?1",
            [username],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let msg = match existing {
        Some((id, role)) => {
            tx.execute(
                "UPDATE users SET password_hash = ?1 WHERE id = ?2",
                params![hash, id],
            )
            .map_err(|e| e.to_string())?;
            let n = tx
                .execute("DELETE FROM sessions WHERE user_id = ?1", [id])
                .map_err(|e| e.to_string())?;
            let who = if role == "admin" {
                "administrateur"
            } else {
                "utilisateur"
            };
            format!("Mot de passe de « {username} » ({who}) mis à jour ; {n} session(s) fermée(s).")
        }
        None => {
            tx.execute(
                "INSERT INTO users (username, password_hash, role, created_at) VALUES (?1, ?2, 'admin', ?3)",
                params![username, hash, crate::time::iso_utc(chrono::Utc::now())],
            )
            .map_err(|e| e.to_string())?;
            format!("Compte administrateur « {username} » créé.")
        }
    };
    tx.commit().map_err(|e| e.to_string())?;
    Ok(msg)
}

/// Sous-commande `reset-password` ; `args` : ce qui suit son nom.
pub fn run(args: &[String]) -> i32 {
    let Some(raw_user) = args.first() else {
        eprintln!("{USAGE}");
        return 2;
    };
    let die = |msg: &str| {
        eprintln!("Erreur : {msg}");
        1
    };
    let username = trim(raw_user).to_lowercase();
    if !jsre!(r"^[a-z0-9._-]{3,32}$").is_match(&username) {
        return die(
            "identifiant invalide (3 à 32 caractères parmi a-z, 0-9, point, tiret, tiret bas).",
        );
    }
    let password = match args.get(1) {
        Some(p) => p.clone(),
        None => match read_password_stdin() {
            Ok(Some(p)) => p,
            Ok(None) => {
                eprintln!("{USAGE}");
                return 2;
            }
            Err(e) => return die(&e),
        },
    };
    if js_len(&password) < 8 {
        return die("le mot de passe doit contenir au moins 8 caractères.");
    }
    if js_len(&password) > 200 {
        return die("le mot de passe ne doit pas dépasser 200 caractères.");
    }
    if args.get(1).is_some() {
        eprintln!(
            "Avertissement : un mot de passe en argument reste visible (liste des processus, historique) ; préférez la saisie ou l'entrée standard."
        );
    }
    let db_file = default_db_path();
    if let Err(e) = drop_root(&db_file) {
        return die(&e);
    }
    match apply(&db_file, &username, &password) {
        Ok(msg) => {
            println!("{msg}");
            println!("Base : {}", db_file.display());
            0
        }
        Err(e) => die(&e),
    }
}
