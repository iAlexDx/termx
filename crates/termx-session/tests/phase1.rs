//! Fase 1 contra el simulador SSH: known_hosts (TOFU), motivo de cierre (para
//! reconectar), log con marcas de tiempo y control de flujo con la UI.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use termx_session::{
    CloseReason, HIGH_WATERMARK, LogOptions, SessionEvent, SessionOptions, SessionSink,
};
use termx_ssh::known_hosts::{
    HostKeyDecision, HostKeyPrompt, HostKeyQuestion, KnownHosts, TofuVerifier,
};
use termx_ssh::{HostKeyPolicy, SshAuth, SshConfig, SshError};
use termx_testkit::{self as fake_device, Persona};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

enum Out {
    Data(Vec<u8>),
    Event(SessionEvent),
}

struct ChannelSink(mpsc::UnboundedSender<Out>);

impl SessionSink for ChannelSink {
    fn data(&mut self, batch: Vec<u8>) {
        let _ = self.0.send(Out::Data(batch));
    }
    fn event(&mut self, event: SessionEvent) {
        let _ = self.0.send(Out::Event(event));
    }
}

fn sink() -> (ChannelSink, mpsc::UnboundedReceiver<Out>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (ChannelSink(tx), rx)
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!(
        "termx-phase1-{}-{}",
        std::process::id(),
        rand_suffix()
    ))
}

fn rand_suffix() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}

fn cfg(port: u16) -> SshConfig {
    SshConfig::new("127.0.0.1", port, "admin", SshAuth::Password("lab".into()))
}

async fn wait_text(rx: &mut mpsc::UnboundedReceiver<Out>, screen: &mut String, needle: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !screen.contains(needle) {
            match rx.recv().await.expect("la sesión terminó antes de tiempo") {
                Out::Data(b) => screen.push_str(&String::from_utf8_lossy(&b)),
                Out::Event(_) => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no apareció {needle:?} en: {screen:?}"));
}

async fn wait_closed(rx: &mut mpsc::UnboundedReceiver<Out>) -> (Option<u32>, CloseReason) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Out::Event(SessionEvent::Closed {
                exit_status,
                reason,
            }) = rx.recv().await.expect("canal cerrado sin evento Closed")
            {
                return (exit_status, reason);
            }
        }
    })
    .await
    .expect("no llegó Closed")
}

/// Responde siempre lo mismo y guarda las preguntas.
struct FixedPrompt {
    answer: HostKeyDecision,
    asked: Arc<Mutex<Vec<HostKeyQuestion>>>,
}

#[async_trait::async_trait]
impl HostKeyPrompt for FixedPrompt {
    async fn ask(&self, q: HostKeyQuestion) -> HostKeyDecision {
        self.asked.lock().unwrap().push(q);
        self.answer
    }
}

fn tofu(
    kh: &Arc<KnownHosts>,
    answer: HostKeyDecision,
) -> (HostKeyPolicy, Arc<Mutex<Vec<HostKeyQuestion>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let verifier = TofuVerifier::new(
        kh.clone(),
        FixedPrompt {
            answer,
            asked: asked.clone(),
        },
    );
    (HostKeyPolicy::Verify(Arc::new(verifier)), asked)
}

#[tokio::test]
async fn tofu_asks_once_then_trusts_and_detects_changed_key() {
    let host_key = fake_device::random_host_key().unwrap();
    let expected_fp = termx_ssh::known_hosts::fingerprint(host_key.public_key());
    let port = fake_device::spawn_with_key(Persona::Cisco, 0, host_key)
        .await
        .unwrap();
    let kh = Arc::new(KnownHosts::new(temp_dir().join("known_hosts")));

    // 1) Primera vez: se pregunta; "rechazar" corta la conexión antes de autenticar.
    let (policy, asked) = tofu(&kh, HostKeyDecision::Reject);
    let mut c = cfg(port);
    c.host_key = policy;
    let (s, _rx) = sink();
    let err = termx_session::open(&c, SessionOptions::default(), s)
        .await
        .err()
        .expect("debía rechazarse");
    assert!(
        matches!(err, SshError::HostKeyRejected(ref fp) if *fp == expected_fp),
        "{err}"
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(kh.entries().unwrap().is_empty());

    // 2) Aceptar y guardar.
    let (policy, asked) = tofu(&kh, HostKeyDecision::AcceptAndSave);
    c.host_key = policy;
    let (s, _rx) = sink();
    let session = termx_session::open(&c, SessionOptions::default(), s)
        .await
        .unwrap();
    session.close().await;
    let q = asked.lock().unwrap()[0].clone();
    assert_eq!(q.fingerprint, expected_fp);
    assert_eq!(q.port, port);
    assert!(q.previous_fingerprint.is_none());
    assert_eq!(
        kh.entries().unwrap()[0].hosts,
        format!("[127.0.0.1]:{port}")
    );

    // 3) Ya conocida: no se pregunta aunque la respuesta fuera "rechazar".
    let (policy, asked) = tofu(&kh, HostKeyDecision::Reject);
    c.host_key = policy;
    let (s, _rx) = sink();
    termx_session::open(&c, SessionOptions::default(), s)
        .await
        .unwrap()
        .close()
        .await;
    assert!(asked.lock().unwrap().is_empty());

    // 4) Otro equipo responde en la misma dirección: se avisa con la huella anterior.
    let impostor = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let other = fake_device::random_host_key().unwrap();
    kh.forget("127.0.0.1", impostor).unwrap();
    kh.learn("127.0.0.1", impostor, other.public_key()).unwrap();
    let (policy, asked) = tofu(&kh, HostKeyDecision::Reject);
    let mut c2 = cfg(impostor);
    c2.host_key = policy;
    let (s, _rx) = sink();
    assert!(
        termx_session::open(&c2, SessionOptions::default(), s)
            .await
            .is_err()
    );
    let q = asked.lock().unwrap()[0].clone();
    assert_eq!(
        q.previous_fingerprint.as_deref(),
        Some(termx_ssh::known_hosts::fingerprint(other.public_key()).as_str())
    );
}

#[tokio::test]
async fn exit_is_clean_close() {
    let port = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), SessionOptions::default(), s)
        .await
        .unwrap();
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, "LAB-RT01>").await;
    session.write("exit\r").await.unwrap();
    let (code, reason) = wait_closed(&mut rx).await;
    assert_eq!((code, reason), (Some(0), CloseReason::Exited));
}

#[tokio::test]
async fn user_close_is_local() {
    let port = fake_device::spawn(Persona::Linux, 0).await.unwrap();
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), SessionOptions::default(), s)
        .await
        .unwrap();
    session.close().await;
    assert_eq!(wait_closed(&mut rx).await.1, CloseReason::Local);
}

/// Proxy TCP que se puede "desenchufar" para simular una caída de red.
async fn cuttable_proxy(target: u16) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut server = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
    });
    (port, task)
}

#[tokio::test]
async fn dropped_connection_is_reported_as_lost() {
    let device = fake_device::spawn(Persona::Huawei, 0).await.unwrap();
    let (port, proxy) = cuttable_proxy(device).await;
    let (s, mut rx) = sink();
    let _session = termx_session::open(&cfg(port), SessionOptions::default(), s)
        .await
        .unwrap();
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, "<LAB-HW01>").await;
    proxy.abort(); // cierra los dos sockets sin cerrar el canal SSH
    let (code, reason) = wait_closed(&mut rx).await;
    assert_eq!((code, reason), (None, CloseReason::ConnectionLost));
}

#[tokio::test]
async fn log_has_timestamps_and_no_ansi() {
    let port = fake_device::spawn(Persona::Linux, 0).await.unwrap();
    let dir = temp_dir();
    let opts = SessionOptions {
        log: Some(LogOptions::in_dir(&dir, "lab srv/01", true)),
        ..Default::default()
    };
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), opts, s).await.unwrap();
    let log_path = PathBuf::from(session.info.log_path.clone().expect("log abierto"));
    assert!(
        log_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("lab_srv_01_")
    );
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, "$ ").await;
    session.write("uptime\r").await.unwrap();
    wait_text(&mut rx, &mut screen, "command not found").await;
    session.close().await;
    drop(session);

    // El escritor vacía la cola en su hilo; esperar a que aparezca el cierre.
    let text = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let t = std::fs::read_to_string(&log_path).unwrap_or_default();
            if t.contains("--- sesión cerrada") {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("el log no se cerró");

    assert!(!text.contains('\x1b'), "sin secuencias ANSI: {text:?}");
    assert!(!text.contains('\r'));
    assert!(text.contains("--- TermX: admin@127.0.0.1"));
    assert!(text.contains("uptime: command not found"));
    let ts = regex_lite_timestamp();
    for line in text.lines().filter(|l| !l.is_empty()) {
        assert!(ts(line), "línea sin marca de tiempo: {line:?}");
    }
}

/// Botón Log de la UI: el log empieza y para con la sesión abierta; solo guarda lo que
/// llegó mientras grababa.
#[tokio::test]
async fn log_can_start_and_stop_mid_session() {
    let port = fake_device::spawn(Persona::Linux, 0).await.unwrap();
    let dir = temp_dir();
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), SessionOptions::default(), s)
        .await
        .unwrap();
    assert!(session.info.log_path.is_none() && session.log_path().is_none());
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, "$ ").await;
    session.write("antes-del-log\r").await.unwrap();
    wait_text(&mut rx, &mut screen, "antes-del-log: command not found").await;

    let path = session
        .set_log(Some(&LogOptions::in_dir(&dir, "a mitad", true)))
        .unwrap()
        .expect("ruta del log");
    assert_eq!(session.log_path().as_deref(), Some(path.as_path()));
    session.write("durante-el-log\r").await.unwrap();
    wait_text(&mut rx, &mut screen, "durante-el-log: command not found").await;
    assert_eq!(session.set_log(None).unwrap(), None);
    assert!(session.log_path().is_none());
    session.write("despues-del-log\r").await.unwrap();
    wait_text(&mut rx, &mut screen, "despues-del-log: command not found").await;

    let text = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let t = std::fs::read_to_string(&path).unwrap_or_default();
            if t.contains("--- log detenido") {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("el log no se cerró");
    assert!(text.contains("--- TermX: admin@127.0.0.1"), "{text}");
    assert!(text.contains("(log iniciado)"));
    assert!(text.contains("durante-el-log"));
    assert!(
        !text.contains("antes-del-log") && !text.contains("despues-del-log"),
        "{text}"
    );
    session.close().await;
}

/// `[AAAA-MM-DD HH:MM:SS.mmm] ` sin depender de regex.
fn regex_lite_timestamp() -> impl Fn(&str) -> bool {
    |line: &str| {
        let b = line.as_bytes();
        b.len() >= 26
            && b[0] == b'['
            && b[5] == b'-'
            && b[8] == b'-'
            && b[11] == b' '
            && b[14] == b':'
            && b[17] == b':'
            && b[20] == b'.'
            && b[24] == b']'
    }
}

#[tokio::test]
async fn two_sessions_never_share_a_log_file() {
    let port = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let opts = LogOptions::in_dir(&temp_dir(), "rt", true);
    let open = || {
        let (s, rx) = sink();
        let opts = SessionOptions {
            log: Some(opts.clone()),
            ..Default::default()
        };
        async move { (termx_session::open(&cfg(port), opts, s).await.unwrap(), rx) }
    };
    let ((a, _ra), (b, _rb)) = tokio::join!(open(), open());
    let (pa, pb) = (
        a.info.log_path.clone().unwrap(),
        b.info.log_path.clone().unwrap(),
    );
    assert_ne!(pa, pb);
    assert!(pa.ends_with(".log") && pb.ends_with(".log"));
}

#[tokio::test]
async fn flow_control_pauses_until_ui_acks() {
    let port = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let opts = SessionOptions {
        flow_control: true,
        ..Default::default()
    };
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), opts, s).await.unwrap();
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, "LAB-RT01>").await;
    session.ack(screen.len());

    // 8 MiB de salida y una UI que no confirma nada.
    let total = 8 * 1024 * 1024;
    session
        .write(format!("flood {}\r", total / 1024))
        .await
        .unwrap();
    let mut received = 0usize;
    loop {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(Out::Data(b))) => received += b.len(),
            Ok(Some(Out::Event(_))) => {}
            Ok(None) => panic!("sesión cerrada"),
            Err(_) => break, // medio segundo sin datos: la sesión se detuvo
        }
    }
    assert!(
        received > HIGH_WATERMARK && received < HIGH_WATERMARK + 512 * 1024,
        "debía pararse poco después de {HIGH_WATERMARK} bytes; recibidos {received}"
    );
    assert_eq!(session.unacked(), received);

    // La UI confirma y la salida continúa hasta el final.
    session.ack(received);
    let rest = tokio::time::timeout(Duration::from_secs(20), async {
        let mut tail = Vec::new();
        loop {
            match rx.recv().await.unwrap() {
                Out::Data(b) => {
                    received += b.len();
                    session.ack(b.len());
                    tail.extend_from_slice(&b);
                    if tail.len() > 64 {
                        tail.drain(..tail.len() - 64);
                    }
                    if String::from_utf8_lossy(&tail).ends_with("LAB-RT01>") {
                        return received;
                    }
                }
                Out::Event(_) => {}
            }
        }
    })
    .await
    .expect("la salida no se reanudó");
    assert!(rest >= total);
    session.close().await;
}

#[tokio::test]
async fn highlight_paints_the_screen_but_not_the_log() {
    use termx_highlight::{RuleSet, builtin_rules};

    let port = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let dir = temp_dir();
    let (rules_tx, rules_rx) = tokio::sync::watch::channel(Arc::new(RuleSet::new(builtin_rules())));
    let opts = SessionOptions {
        log: Some(LogOptions::in_dir(&dir, "hl", false)),
        highlight: Some(rules_rx),
        ..Default::default()
    };
    let (s, mut rx) = sink();
    let session = termx_session::open(&cfg(port), opts, s).await.unwrap();
    let log_path = PathBuf::from(session.info.log_path.clone().expect("log abierto"));
    let mut screen = String::new();
    wait_text(&mut rx, &mut screen, ">").await;
    session.write("show ip interface brief\r").await.unwrap();
    wait_text(&mut rx, &mut screen, "Loopback0").await;
    wait_text(&mut rx, &mut screen, "LAB-RT01>").await;
    assert!(screen.contains("\x1b[96m10.0.0.1\x1b[0m"), "{screen:?}");
    assert!(screen.contains("\x1b[31madministratively down\x1b[0m"));

    // Apagar en caliente: las sesiones abiertas dejan de pintar al momento.
    rules_tx.send(Arc::new(RuleSet::empty())).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut after = String::new();
    session.write("show ip interface brief\r").await.unwrap();
    wait_text(&mut rx, &mut after, "Loopback0").await;
    assert!(!after.contains("\x1b[96m"), "{after:?}");

    // En la pantalla alternativa (vim, top…) no se pinta nada.
    rules_tx
        .send(Arc::new(RuleSet::new(builtin_rules())))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut alt = String::new();
    session.write("pager\r").await.unwrap();
    wait_text(&mut rx, &mut alt, "q para salir").await;
    assert!(alt.contains("Gi0/1 down 10.0.0.1"), "{alt:?}");

    session.close().await;
    drop(session);
    let text = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let t = std::fs::read_to_string(&log_path).unwrap_or_default();
            if t.contains("--- sesión cerrada") {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("el log no se cerró");
    assert!(text.contains("10.0.0.1"));
    assert!(
        !text.contains('\x1b'),
        "el log no lleva los colores de TermX"
    );
}
