//! `basketland-server reset-password` (portage de `scripts/reset-password.mjs`
//! et de son test dans `tests/auth-routes.test.ts`) : vrai binaire, base
//! temporaire (`DB_PATH`).

use basketland_server::accounts::ScryptPermit;

/// `accounts::verify_password` avec une place scrypt (attendue si le processus en manque).
fn verify_password(pw: &str, hash: &str) -> bool {
    let slot = loop {
        if let Some(s) = ScryptPermit::try_now() {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    basketland_server::accounts::verify_password(pw, hash, &slot)
}
use rusqlite::Connection;
use std::process::Command;

fn run(db: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_basketland-server"))
        .arg("reset-password")
        .args(args)
        .env("DB_PATH", db)
        .output()
        .expect("binaire")
}

#[test]
fn cree_un_administrateur_puis_change_son_mot_de_passe_et_ferme_ses_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sous").join("basketland.db");
    let out = run(&db, &["Secours", "motdepasse1"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("Compte administrateur « secours » créé."),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("Base : {}", db.display())),
        "{stdout}"
    );

    let c = Connection::open(&db).unwrap();
    let (id, role, hash): (i64, String, String) = c
        .query_row(
            "SELECT id, role, password_hash FROM users WHERE username = 'secours'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(role, "admin");
    assert!(hash.starts_with("scrypt$32768$8$1$"), "{hash}");
    assert!(verify_password("motdepasse1", &hash));
    c.execute(
        "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('h', ?1, 'x', 'y')",
        [id],
    )
    .unwrap();
    drop(c);

    let out = run(&db, &["secours", "autremdp22"]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(
            "Mot de passe de « secours » (administrateur) mis à jour ; 1 session(s) fermée(s)."
        ),
        "{stdout}"
    );
    let c = Connection::open(&db).unwrap();
    let hash: String = c
        .query_row("SELECT password_hash FROM users WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(verify_password("autremdp22", &hash));
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);

    // Erreurs : identifiant ou mot de passe invalides (1), usage (2).
    for (args, code, msg) in [
        (
            &["x", "motdepasse1"][..],
            1,
            "Erreur : identifiant invalide",
        ),
        (
            &["secours", "court"][..],
            1,
            "Erreur : le mot de passe doit contenir au moins 8 caractères.",
        ),
        (
            &["secours"][..],
            2,
            "Usage : basketland-server reset-password",
        ),
        (&[][..], 2, "Usage : basketland-server reset-password"),
    ] {
        let out = run(&db, args);
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).starts_with(msg),
            "{args:?}"
        );
    }
    let long = "x".repeat(201);
    assert_eq!(run(&db, &["secours", &long]).status.code(), Some(1));
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

/// Mot de passe lu sur l'entrée standard (hors de la liste des processus).
fn run_stdin(db: &std::path::Path, args: &[&str], input: &str) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_basketland-server"))
        .arg("reset-password")
        .args(args)
        .env("DB_PATH", db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("binaire");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn mot_de_passe_lu_sur_l_entree_standard() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("basketland.db");
    let out = run_stdin(&db, &["secours"], "mot de passe 1\r\n");
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let c = Connection::open(&db).unwrap();
    let hash: String = c
        .query_row(
            "SELECT password_hash FROM users WHERE username = 'secours'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(verify_password("mot de passe 1", &hash));
    // Le mot de passe en argument reste accepté (compatibilité), avec un avertissement.
    let out = run(&db, &["secours", "autremdp22"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Avertissement"));
    // Entrée vide : usage.
    assert_eq!(run_stdin(&db, &["secours"], "").status.code(), Some(2));
}

/// Lancé en root sur une base appartenant à un autre utilisateur : le processus prend
/// son identité (groupes compris) avant d'ouvrir la base ; les fichiers créés sont à lui.
#[test]
fn en_root_prend_l_identite_du_proprietaire_de_la_base() {
    use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};
    if unsafe { libc::getuid() } != 0 {
        return;
    }
    // Hors du TMPDIR du test (souvent privé) : le nouvel uid doit pouvoir y descendre.
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    chown(&data, Some(23456), Some(23457)).unwrap();
    let db = data.join("basketland.db");
    let out = run(&db, &["secours", "motdepasse1"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta = std::fs::metadata(&db).unwrap();
    assert_eq!((meta.uid(), meta.gid()), (23456, 23457));
}
