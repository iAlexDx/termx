use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::{broadcast, mpsc};

use crate::ops::clean_output_for_test;
use crate::*;

/// Equipo de juguete: devuelve eco y responde a unas pocas líneas.
struct Toy {
    tx: broadcast::Sender<Bytes>,
    sent: Mutex<Vec<String>>,
}

impl Toy {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            tx: broadcast::channel(64).0,
            sent: Mutex::default(),
        })
    }
    fn emit(&self, s: &str) {
        let _ = self.tx.send(Bytes::copy_from_slice(s.as_bytes()));
    }
}

#[async_trait::async_trait]
impl ScriptHost for Toy {
    async fn send(&self, data: Bytes) -> Result<(), String> {
        let text = String::from_utf8_lossy(&data).to_string();
        self.sent.lock().unwrap().push(text.clone());
        let reply = match text.as_str() {
            "show clock\r" => {
                "show clock\r\n\x1b[1m10:42:01.123 UTC Fri Dec 18 2026\x1b[0m\r\nR1#".into()
            }
            "slow\r" => String::new(),
            other => other.to_string(),
        };
        if !reply.is_empty() {
            self.emit(&reply);
        }
        Ok(())
    }
    fn subscribe(&self) -> broadcast::Receiver<Bytes> {
        self.tx.subscribe()
    }
    fn info(&self) -> SessionInfo {
        SessionInfo {
            name: "R1".into(),
            protocol: "ssh".into(),
            vendor: Some("cisco".into()),
            mode: Some("privileged".into()),
            hostname: Some("R1".into()),
        }
    }
}

async fn exec(lang: Language, src: &str, host: Arc<Toy>) -> (Vec<ScriptEvent>, ScriptEvent) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let run = run(lang, src.into(), host, Limits::default(), tx);
    tokio::time::timeout(Duration::from_secs(20), run.wait())
        .await
        .expect("el script no terminó");
    let mut events = Vec::new();
    while let Ok(e) = rx.try_recv() {
        events.push(e);
    }
    let last = events.pop().expect("sin eventos");
    (events, last)
}

fn logs(events: &[ScriptEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ScriptEvent::Log { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn ok(last: &ScriptEvent) -> bool {
    matches!(last, ScriptEvent::Finished { ok: true, .. })
}

fn error_of(last: &ScriptEvent) -> String {
    match last {
        ScriptEvent::Finished { error, .. } => error.clone().unwrap_or_default(),
        _ => panic!("no terminó"),
    }
}

#[tokio::test]
async fn lua_cmd_expect_log_y_sesion() {
    let host = Toy::new();
    let src = r#"
        local s = termx.session()
        print("equipo", s.vendor, s.mode)
        local out = termx.cmd("show clock")
        termx.log("hora=" .. out)
        termx.send("eco 42\r")
        local m = termx.expect("eco (\\d+)", 2)
        termx.log("grupo=" .. m.groups[1])
        local none = termx.expect("nunca", 0.2)
        termx.log(tostring(none))
    "#;
    let (events, last) = exec(Language::Lua, src, host.clone()).await;
    assert!(ok(&last), "{last:?}");
    assert_eq!(
        logs(&events),
        vec![
            "equipo\tcisco\tprivileged",
            "hora=10:42:01.123 UTC Fri Dec 18 2026",
            "grupo=42",
            "nil",
        ]
    );
    assert_eq!(
        *host.sent.lock().unwrap(),
        vec!["show clock\r".to_string(), "eco 42\r".into()]
    );
}

#[tokio::test]
async fn lua_aislado_sin_io_ni_os() {
    for src in [
        "io.open('/etc/passwd')",
        "os.execute('ls')",
        "require('socket')",
        "debug.getinfo(1)",
    ] {
        let (_, last) = exec(Language::Lua, src, Toy::new()).await;
        assert!(!ok(&last), "{src} debería fallar");
        assert!(
            error_of(&last).contains("nil"),
            "{src}: {}",
            error_of(&last)
        );
    }
    let (_, last) = exec(
        Language::Lua,
        "local t = {} while true do t[#t+1] = string.rep('x', 1e6) end",
        Toy::new(),
    )
    .await;
    assert!(error_of(&last).contains("memoria"), "{}", error_of(&last));
    let (_, last) = exec(Language::Lua, "termx.log(", Toy::new()).await;
    assert!(error_of(&last).contains("sintaxis"), "{}", error_of(&last));
}

#[tokio::test]
async fn lua_cancelar_bucle_infinito_y_espera() {
    for src in [
        "while true do end",
        "termx.wait(3600)",
        "termx.expect('nunca', 3600)",
    ] {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let run = run(Language::Lua, src.into(), Toy::new(), Limits::default(), tx);
        tokio::time::sleep(Duration::from_millis(150)).await;
        run.cancel();
        tokio::time::timeout(Duration::from_secs(5), run.wait())
            .await
            .unwrap_or_else(|_| panic!("{src}: no se canceló"));
        let mut last = None;
        while let Ok(e) = rx.try_recv() {
            last = Some(e);
        }
        assert!(
            matches!(
                last,
                Some(ScriptEvent::Finished {
                    cancelled: true,
                    ok: false,
                    error: None,
                    ..
                })
            ),
            "{src}: {last:?}"
        );
    }
}

#[tokio::test]
async fn regex_invalida_es_error_claro() {
    let (_, last) = exec(Language::Lua, "termx.expect('(', 1)", Toy::new()).await;
    assert!(
        error_of(&last).contains("regex inválida"),
        "{}",
        error_of(&last)
    );
}

fn has_python() -> bool {
    std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[tokio::test]
async fn python_misma_api() {
    if !has_python() {
        eprintln!("sin Python 3: se omite");
        return;
    }
    let host = Toy::new();
    let src = r#"
import termx
s = termx.session()
print("equipo", s["vendor"], s["hostname"])
out = termx.cmd("show clock")
termx.log("hora=" + out)
termx.send("eco 7\r")
m = termx.expect(r"eco (\d+)", 2)
print("grupo=" + m["groups"][0])
print(termx.expect("nunca", 0.2))
try:
    termx.expect("(", 1)
except termx.TermxError as e:
    print("error:", "regex" in str(e))
"#;
    let (events, last) = exec(Language::Python, src, host.clone()).await;
    assert!(ok(&last), "{last:?} {events:?}");
    assert_eq!(
        logs(&events),
        vec![
            "equipo cisco R1",
            "hora=10:42:01.123 UTC Fri Dec 18 2026",
            "grupo=7",
            "None",
            "error: True",
        ]
    );
}

#[tokio::test]
async fn python_excepcion_y_cancelar() {
    if !has_python() {
        return;
    }
    let (events, last) = exec(
        Language::Python,
        "raise ValueError('falló el paso 3')",
        Toy::new(),
    )
    .await;
    assert!(error_of(&last).contains("falló el paso 3"), "{last:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ScriptEvent::Stderr { text } if text.contains("Traceback")))
    );

    let (tx, mut rx) = mpsc::unbounded_channel();
    let run = run(
        Language::Python,
        "import termx\ntermx.wait(3600)".into(),
        Toy::new(),
        Limits::default(),
        tx,
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    run.cancel();
    tokio::time::timeout(Duration::from_secs(5), run.wait())
        .await
        .expect("no se canceló");
    let mut last = None;
    while let Ok(e) = rx.try_recv() {
        last = Some(e);
    }
    assert!(
        matches!(
            last,
            Some(ScriptEvent::Finished {
                cancelled: true,
                ..
            })
        ),
        "{last:?}"
    );
}

#[test]
fn limpia_ansi_y_eco() {
    assert_eq!(
        strip_ansi("\x1b[01;32mops\x1b[00m:~$ ab\x08c\r\n"),
        "ops:~$ ac\n"
    );
    assert_eq!(
        clean_output_for_test("show clock\n10:42\n\n", "show clock"),
        "10:42"
    );
    assert_eq!(
        clean_output_for_test("R1#show clock\nA\nB", "show clock"),
        "A\nB"
    );
}
