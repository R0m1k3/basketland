//! Processus enfants des tâches lourdes : priorité CPU basse
//! (`procPriority.ts`), arrêt propre (`stopChild` de `localAi.ts`), et
//! processus de travail Python qui parlent JSON, une ligne par message, sur
//! stdin/stdout (Whisper) — protocole de `scripts/whisper_worker.py`.

use serde_json::{Map, Value};
use std::collections::HashMap;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, watch};

/// `lowerPriority` : passe un processus en priorité CPU basse (`nice`,
/// `BACKGROUND_NICE`, 10 par défaut) ; sans effet si le système le refuse.
pub fn lower_priority(pid: Option<u32>) {
    // `Number(undefined)` → NaN (10) ; `Number('')` → 0.
    let n = std::env::var("BACKGROUND_NICE")
        .ok()
        .map_or(f64::NAN, |v| crate::api::js_number(&v));
    let nice = if n.is_finite() {
        n.trunc().clamp(0.0, 19.0) as i32
    } else {
        10
    };
    let Some(pid) = pid.filter(|p| *p > 0) else {
        return;
    };
    // Processus lourds (Whisper, Ollama, ffmpeg) tués en premier par le
    // noyau si la mémoire du NAS manque, avant les services du NAS.
    super::mem_guard::protect_host(pid, 1000);
    if nice == 0 {
        return;
    }
    // SAFETY: appel système sans pointeur ; un échec est ignoré (droits, plateforme).
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice);
    }
}

/// Message d'erreur de lancement comme Node (`spawn <commande> ENOENT`).
pub fn spawn_error_text(cmd: &str, e: &std::io::Error) -> String {
    let code = match e.kind() {
        std::io::ErrorKind::NotFound => "ENOENT".to_string(),
        std::io::ErrorKind::PermissionDenied => "EACCES".to_string(),
        _ => match e.raw_os_error() {
            Some(libc::ENOTDIR) => "ENOTDIR".into(),
            _ => e.to_string(),
        },
    };
    format!("spawn {cmd} {code}")
}

/// Nom d'un signal (`SIGTERM`…), comme `signalCode` de Node.
pub fn signal_name(sig: i32) -> String {
    match sig {
        libc::SIGHUP => "SIGHUP".into(),
        libc::SIGINT => "SIGINT".into(),
        libc::SIGQUIT => "SIGQUIT".into(),
        libc::SIGILL => "SIGILL".into(),
        libc::SIGABRT => "SIGABRT".into(),
        libc::SIGBUS => "SIGBUS".into(),
        libc::SIGFPE => "SIGFPE".into(),
        libc::SIGKILL => "SIGKILL".into(),
        libc::SIGSEGV => "SIGSEGV".into(),
        libc::SIGPIPE => "SIGPIPE".into(),
        libc::SIGALRM => "SIGALRM".into(),
        libc::SIGTERM => "SIGTERM".into(),
        libc::SIGUSR1 => "SIGUSR1".into(),
        libc::SIGUSR2 => "SIGUSR2".into(),
        n => format!("SIG{n}"),
    }
}

/// Fin d'un processus comme l'écrit Node : `SIGKILL`, sinon `code 1`.
pub fn exit_text(status: Option<&ExitStatus>) -> String {
    use std::os::unix::process::ExitStatusExt;
    match status {
        Some(s) => match (s.signal(), s.code()) {
            (Some(sig), _) => signal_name(sig),
            (None, Some(c)) => format!("code {c}"),
            (None, None) => "code null".into(),
        },
        None => "code null".into(),
    }
}

/// Code de sortie comme `close` de Node (`null` si tué par un signal).
pub fn exit_code_text(status: Option<&ExitStatus>) -> String {
    match status.and_then(ExitStatus::code) {
        Some(c) => c.to_string(),
        None => "null".into(),
    }
}

/// Garde la fin d'un texte (`(tail + s).slice(-max)`), à une frontière de caractère.
pub fn keep_tail(buf: &mut String, add: &str, max: usize) {
    buf.push_str(add);
    let n = buf.chars().count();
    if n > max {
        let cut = buf.char_indices().nth(n - max).map(|(i, _)| i).unwrap_or(0);
        buf.drain(..cut);
    }
}

/// Deux dernières lignes non vides d'une fin de journal, séparées par « | ».
pub fn last_two_lines(tail: &str) -> String {
    let lines: Vec<&str> = tail.split('\n').filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(2)..].join(" | ")
}

// ---------------------------------------------------------------- processus surveillé

/// Processus suivis encore vivants : à l'arrêt du serveur, aucun ne doit rester.
fn live_pids() -> &'static Mutex<std::collections::HashSet<u32>> {
    static P: std::sync::OnceLock<Mutex<std::collections::HashSet<u32>>> =
        std::sync::OnceLock::new();
    P.get_or_init(Mutex::default)
}

/// Arrêt du serveur : SIGTERM à tous les processus suivis, SIGKILL pour ceux
/// qui sont encore là au bout de `grace`. Rend le nombre de processus tués de force.
pub async fn terminate_all(grace: Duration) -> usize {
    let pids = live_pids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .copied()
        .collect();
    terminate_pids(pids, grace).await
}

/// [`terminate_all`] limité à `pids`.
async fn terminate_pids(pids: Vec<u32>, grace: Duration) -> usize {
    let alive = |pids: &[u32]| -> Vec<u32> {
        let live = live_pids().lock().unwrap_or_else(|e| e.into_inner());
        pids.iter().copied().filter(|p| live.contains(p)).collect()
    };
    for pid in &pids {
        // SAFETY: simple envoi de signal à un processus enfant encore suivi.
        unsafe {
            libc::kill(*pid as libc::pid_t, libc::SIGTERM);
        }
    }
    let deadline = tokio::time::Instant::now() + grace;
    while !alive(&pids).is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let rest = alive(&pids);
    for pid in &rest {
        // SAFETY: idem.
        unsafe {
            libc::kill(*pid as libc::pid_t, libc::SIGKILL);
        }
    }
    rest.len()
}

/// Processus enfant dont la fin est suivie par une tâche (qui le récupère).
#[derive(Clone)]
pub struct Supervised {
    pid: Option<u32>,
    exit: watch::Receiver<Option<Option<ExitStatus>>>,
}

impl Supervised {
    /// Prend en charge `child` : sa fin est publiée dès qu'il s'arrête.
    pub fn new(mut child: Child) -> Supervised {
        let pid = child.id();
        let (tx, rx) = watch::channel(None);
        if let Some(p) = pid {
            live_pids()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(p);
        }
        tokio::spawn(async move {
            let st = child.wait().await.ok();
            if let Some(p) = pid {
                live_pids()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&p);
            }
            let _ = tx.send(Some(st));
        });
        Supervised { pid, exit: rx }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Processus terminé (`exitCode !== null || signalCode !== null`).
    pub fn has_exited(&self) -> bool {
        self.exit.borrow().is_some()
    }

    /// Attend la fin ; rend le statut (absent s'il n'a pas pu être lu).
    pub async fn wait(&self) -> Option<ExitStatus> {
        let mut rx = self.exit.clone();
        loop {
            if let Some(st) = *rx.borrow() {
                return st;
            }
            if rx.changed().await.is_err() {
                return None;
            }
        }
    }

    /// Envoie un signal tant que le processus tourne.
    pub fn signal(&self, sig: i32) {
        if self.has_exited() {
            return;
        }
        if let Some(pid) = self.pid {
            // SAFETY: simple envoi de signal au processus enfant encore suivi.
            unsafe {
                libc::kill(pid as libc::pid_t, sig);
            }
        }
    }

    /// `stopChild` : SIGTERM, puis SIGKILL au bout de `grace`.
    pub async fn stop(&self, grace: Duration) {
        if self.has_exited() {
            return;
        }
        self.signal(libc::SIGTERM);
        if tokio::time::timeout(grace, self.wait()).await.is_err() {
            self.signal(libc::SIGKILL);
            self.wait().await;
        }
    }
}

// ---------------------------------------------------------------- processus de travail JSON

/// Description d'un processus de travail JSON.
pub struct WorkerSpec {
    pub program: String,
    pub args: Vec<String>,
    /// Variables ajoutées à l'environnement hérité.
    pub env: Vec<(String, String)>,
    /// Chaque morceau lu sur stderr (journaux du processus).
    pub on_stderr: Box<dyn FnMut(&str) + Send>,
    /// Fin de lecture de stderr (dernière ligne sans saut de ligne).
    pub on_stderr_end: Box<dyn FnOnce() + Send>,
    /// Message d'échec du chargement (`{"event":"error","error":…}`) → texte.
    pub ready_error: fn(Option<&Value>) -> String,
    /// Fin du processus (`SIGKILL` ou `code 1`, deux dernières lignes de stderr) → texte.
    pub exit_message: fn(&str, &str) -> String,
}

type Reply = Result<Map<String, Value>, String>;

struct WorkerInner {
    sup: Supervised,
    closing: AtomicBool,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    ready: Mutex<Option<oneshot::Sender<Reply>>>,
    /// Raison de la fin du processus, une fois arrêté.
    exit_error: Mutex<Option<String>>,
    stderr_tail: Mutex<String>,
    last_activity: Mutex<Instant>,
    next_id: AtomicU64,
}

/// Processus de travail : `{"event":"ready",…}` à l'ouverture, puis une
/// réponse `{"id":n,…}` par requête `{"id":n,…}`. Les lignes de stdout qui
/// ne sont pas du JSON sont ignorées.
#[derive(Clone)]
pub struct JsonWorker {
    inner: Arc<WorkerInner>,
    /// Partagé par les seules copies du `JsonWorker` (pas par ses tâches de
    /// lecture) : à la dernière copie lâchée, le processus est arrêté.
    _reaper: Arc<Reaper>,
}

/// Arrête (SIGTERM) un processus encore vivant quand plus personne ne le
/// tient : un travail annulé ou paniqué sans `close()` laissait sinon le
/// worker Python (1 à 3 Go de mémoire) tourner jusqu'à la fin du conteneur,
/// et le travail suivant en lançait un second.
pub struct Reaper(pub Supervised);

impl Drop for Reaper {
    fn drop(&mut self) {
        self.0.signal(libc::SIGTERM);
    }
}

impl JsonWorker {
    /// Lance le processus ; rend aussi l'attente de `ready` (message reçu, ou
    /// échec du chargement, ou fin du processus avant d'être prêt).
    pub fn spawn(mut spec: WorkerSpec) -> std::io::Result<(JsonWorker, oneshot::Receiver<Reply>)> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .envs(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        let mut child = cmd.spawn()?;
        lower_priority(child.id());
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (ready_tx, ready_rx) = oneshot::channel();
        let sup = Supervised::new(child);
        let reaper = Arc::new(Reaper(sup.clone()));
        let inner = Arc::new(WorkerInner {
            sup,
            closing: AtomicBool::new(false),
            stdin: tokio::sync::Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            ready: Mutex::new(Some(ready_tx)),
            exit_error: Mutex::new(None),
            stderr_tail: Mutex::new(String::new()),
            last_activity: Mutex::new(Instant::now()),
            next_id: AtomicU64::new(1),
        });

        let err_task = {
            let inner = inner.clone();
            let mut on_err = std::mem::replace(&mut spec.on_stderr, Box::new(|_| {}));
            let on_end = std::mem::replace(&mut spec.on_stderr_end, Box::new(|| {}));
            tokio::spawn(async move {
                if let Some(mut e) = stderr {
                    let mut buf = vec![0u8; 8192];
                    let mut carry: Vec<u8> = Vec::new();
                    while let Ok(n) = e.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        carry.extend_from_slice(&buf[..n]);
                        // Morceau décodé jusqu'au dernier caractère complet.
                        let cut = match std::str::from_utf8(&carry) {
                            Ok(_) => carry.len(),
                            Err(err) if err.error_len().is_none() => err.valid_up_to(),
                            Err(_) => carry.len(),
                        };
                        let text = String::from_utf8_lossy(&carry[..cut]).into_owned();
                        carry.drain(..cut);
                        *inner
                            .last_activity
                            .lock()
                            .unwrap_or_else(|p| p.into_inner()) = Instant::now();
                        keep_tail(
                            &mut inner.stderr_tail.lock().unwrap_or_else(|p| p.into_inner()),
                            &text,
                            2000,
                        );
                        on_err(&text);
                    }
                }
                on_end();
            })
        };

        let out_task = {
            let inner = inner.clone();
            let ready_error = spec.ready_error;
            tokio::spawn(async move {
                let Some(out) = stdout else { return };
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    match msg.get("event").and_then(Value::as_str) {
                        Some("ready") => {
                            if let Some(tx) =
                                inner.ready.lock().unwrap_or_else(|p| p.into_inner()).take()
                            {
                                let _ = tx.send(Ok(msg));
                            }
                            continue;
                        }
                        Some("error") => {
                            if let Some(tx) =
                                inner.ready.lock().unwrap_or_else(|p| p.into_inner()).take()
                            {
                                let _ = tx.send(Err(ready_error(msg.get("error"))));
                            }
                            continue;
                        }
                        _ => {}
                    }
                    let Some(id) = msg
                        .get("id")
                        .and_then(Value::as_f64)
                        .filter(|f| f.fract() == 0.0 && *f >= 0.0)
                    else {
                        continue;
                    };
                    let tx = inner
                        .pending
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(&(id as u64));
                    if let Some(tx) = tx {
                        let _ = tx.send(Ok(msg));
                    }
                }
            })
        };

        {
            let inner = inner.clone();
            let exit_message = spec.exit_message;
            tokio::spawn(async move {
                let st = inner.sup.wait().await;
                // Les dernières lignes (échec du chargement…) passent avant la fin.
                let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
                let _ = tokio::time::timeout(Duration::from_millis(500), err_task).await;
                let tail =
                    last_two_lines(&inner.stderr_tail.lock().unwrap_or_else(|p| p.into_inner()));
                let why = exit_message(&exit_text(st.as_ref()), &tail);
                *inner.exit_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(why.clone());
                if let Some(tx) = inner.ready.lock().unwrap_or_else(|p| p.into_inner()).take() {
                    let _ = tx.send(Err(why.clone()));
                }
                let pending: Vec<_> = inner
                    .pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .drain()
                    .collect();
                for (_, tx) in pending {
                    let _ = tx.send(Err(why.clone()));
                }
            });
        }
        Ok((
            JsonWorker {
                inner,
                _reaper: reaper,
            },
            ready_rx,
        ))
    }

    pub fn pid(&self) -> Option<u32> {
        self.inner.sup.pid()
    }

    pub fn has_exited(&self) -> bool {
        self.inner.sup.has_exited()
    }

    pub(super) fn is_closed(&self) -> bool {
        self.inner.closing.load(Ordering::SeqCst)
    }

    /// Raison de l'arrêt du processus, s'il s'est arrêté.
    pub fn exit_error(&self) -> Option<String> {
        self.inner
            .exit_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Dernière nouvelle du processus (lecture sur stderr).
    pub fn last_activity(&self) -> Instant {
        *self
            .inner
            .last_activity
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    /// Fin de stderr (2 000 caractères au plus).
    pub fn stderr_tail(&self) -> String {
        self.inner
            .stderr_tail
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Envoie `{"id": n, …fields}` ; rend l'identifiant et l'attente de la réponse.
    pub async fn request(&self, fields: Map<String, Value>) -> (u64, oneshot::Receiver<Reply>) {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, tx);
        // Processus arrêté (la raison est posée avant que les attentes soient
        // vidées) : la requête n'attendra jamais de réponse.
        if let Some(why) = self.exit_error() {
            let tx = self
                .inner
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
            if let Some(tx) = tx {
                let _ = tx.send(Err(why));
            }
            return (id, rx);
        }
        let mut msg = Map::new();
        msg.insert("id".into(), Value::from(id));
        msg.extend(fields);
        let line = format!("{}\n", Value::Object(msg));
        let mut stdin = self.inner.stdin.lock().await;
        // Une autre requête a pu fermer la session pendant l'attente de stdin.
        if self.is_closed() {
            self.forget(id);
            return (id, rx);
        }
        if let Some(s) = stdin.as_mut() {
            // Processus déjà mort : la réponse viendra de la fin du processus.
            let _ = s.write_all(line.as_bytes()).await;
            let _ = s.flush().await;
        }
        (id, rx)
    }

    /// Le délai de l'appelant doit couvrir aussi l'écriture. Un moteur
    /// bloqué peut cesser de vider le tube avant la fin d'un long message.
    pub(super) async fn reply(&self, fields: Map<String, Value>, closed: &str) -> Reply {
        let (_, rx) = self.request(fields).await;
        rx.await.unwrap_or_else(|_| Err(closed.to_owned()))
    }

    /// Oublie une requête en attente (interruption).
    pub fn forget(&self, id: u64) {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
    }

    /// Interdire immédiatement toute nouvelle requête, même depuis une
    /// copie de la session. Seul l'arrêt du processus est asynchrone.
    pub(super) fn spawn_close(&self, grace: Duration) {
        if self.inner.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        self.inner
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        let worker = self.clone();
        tokio::spawn(async move {
            // Une écriture qui attend de la place ne doit jamais empêcher
            // l'envoi du signal. L'arrêt du lecteur débloquera aussi le tube.
            if let Ok(mut stdin) = worker.inner.stdin.try_lock() {
                stdin.take();
            }
            worker.inner.sup.stop(grace).await;
            worker.inner.stdin.lock().await.take();
        });
    }

    /// Attendre aussi l'arrêt déjà engagé par une expiration ou une annulation.
    pub async fn close(&self, grace: Duration) {
        self.spawn_close(grace);
        self.inner.sup.wait().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textes_comme_node() {
        let mut t = String::new();
        keep_tail(&mut t, "abcdé", 3);
        assert_eq!(t, "cdé");
        assert_eq!(last_two_lines("a\n\nb\nc\n"), "b | c");
        assert_eq!(last_two_lines(""), "");
        let e = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(spawn_error_text("/x/python", &e), "spawn /x/python ENOENT");
        assert_eq!(signal_name(libc::SIGKILL), "SIGKILL");
    }

    #[tokio::test]
    async fn fermeture_pendant_une_ecriture_bloquee() {
        let spec = WorkerSpec {
            program: "sh".into(),
            args: vec![
                "-c".into(),
                "echo '{\"event\":\"ready\"}'; exec sleep 30".into(),
            ],
            env: Vec::new(),
            on_stderr: Box::new(|_| {}),
            on_stderr_end: Box::new(|| {}),
            ready_error: |_| String::new(),
            exit_message: |_, _| String::new(),
        };
        let (worker, ready) = JsonWorker::spawn(spec).unwrap();
        let limit = Duration::from_secs(5);
        tokio::time::timeout(limit, ready)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let copy = worker.clone();
        let mut fields = Map::new();
        fields.insert("text".into(), Value::from("a".repeat(2 * 1024 * 1024)));
        let pending = tokio::spawn(async move { copy.reply(fields, "fermée").await });
        tokio::time::timeout(limit, async {
            while worker.inner.stdin.try_lock().is_ok() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("le processus ne lit pas la requête");
        let grace = Duration::from_millis(100);
        worker.spawn_close(grace);
        assert!(worker.is_closed());
        assert!(worker.inner.pending.lock().unwrap().is_empty());
        tokio::time::timeout(limit, worker.close(grace))
            .await
            .unwrap();
        assert!(worker.has_exited());
        assert_eq!(pending.await.unwrap().unwrap_err(), "fermée");
    }

    #[tokio::test]
    async fn worker_lache_sans_close_arrete() {
        // Un travail annulé lâche sa session sans `close()` : le processus
        // (ici un `sleep` qui ne lit pas stdin) ne doit pas rester en vie.
        let spec = WorkerSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "sleep 30".into()],
            env: Vec::new(),
            on_stderr: Box::new(|_| {}),
            on_stderr_end: Box::new(|| {}),
            ready_error: |_| String::new(),
            exit_message: |_, _| String::new(),
        };
        let (w, _ready) = JsonWorker::spawn(spec).unwrap();
        let copy = w.clone();
        let sup = w.inner.sup.clone();
        drop(w);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!sup.has_exited(), "une copie tient encore le worker");
        drop(copy);
        let st = tokio::time::timeout(Duration::from_secs(5), sup.wait()).await;
        assert!(st.is_ok(), "processus toujours vivant");
        assert_eq!(exit_text(st.unwrap().as_ref()), "SIGTERM");
    }

    /// Shell qui ignore SIGTERM, rendu seulement une fois le `trap` posé
    /// (sous charge, 100 ms ne suffisaient pas : SIGTERM le tuait).
    async fn tetu() -> Child {
        let mut child = Command::new("sh")
            .args(["-c", "trap '' TERM; echo pret; exec sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .await
            .unwrap();
        assert_eq!(line.trim(), "pret");
        child
    }

    #[tokio::test]
    async fn arret_propre_puis_force() {
        // Un processus qui ignore SIGTERM est tué au bout du délai.
        let s = Supervised::new(tetu().await);
        let t0 = Instant::now();
        s.stop(Duration::from_millis(300)).await;
        assert!(s.has_exited());
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(exit_text(s.wait().await.as_ref()), "SIGKILL");
    }

    #[tokio::test]
    async fn arret_du_serveur_termine_les_processus_suivis() {
        let docile = Supervised::new(
            Command::new("sh")
                .args(["-c", "sleep 30"])
                .stdin(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let tetu = Supervised::new(tetu().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let t0 = Instant::now();
        let pids = vec![docile.pid().unwrap(), tetu.pid().unwrap()];
        let forced = terminate_pids(pids, Duration::from_millis(500)).await;
        assert_eq!(forced, 1);
        assert!(t0.elapsed() < Duration::from_secs(3));
        assert_eq!(exit_text(docile.wait().await.as_ref()), "SIGTERM");
        assert_eq!(exit_text(tetu.wait().await.as_ref()), "SIGKILL");
    }
}
