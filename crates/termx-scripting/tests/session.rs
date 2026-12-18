//! Scripts contra sesiones SSH reales (simulador de equipos): paginación, prompts de
//! cada fabricante y modo configuración.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use termx_scripting::{Language, Limits, ScriptEvent, ScriptHost, SessionInfo};
use termx_session::{SessionEvent, SessionHandle, SessionOptions, SessionSink};
use termx_ssh::{SshAuth, SshConfig};
use termx_testkit::Persona;
use tokio::sync::{broadcast, mpsc};

struct Discard;
impl SessionSink for Discard {
    fn data(&mut self, _: Vec<u8>) {}
    fn event(&mut self, _: SessionEvent) {}
}

struct Host(SessionHandle);

#[async_trait::async_trait]
impl ScriptHost for Host {
    async fn send(&self, data: Bytes) -> Result<(), String> {
        self.0.write(data).await.map_err(|e| e.to_string())
    }
    fn subscribe(&self) -> broadcast::Receiver<Bytes> {
        self.0.subscribe_output()
    }
    fn info(&self) -> SessionInfo {
        let fp = self.0.fingerprint();
        SessionInfo {
            name: "lab".into(),
            protocol: "ssh".into(),
            vendor: Some(format!("{:?}", fp.vendor).to_lowercase()),
            mode: Some(format!("{:?}", fp.mode).to_lowercase()),
            hostname: fp.hostname,
        }
    }
}

async fn session(persona: Persona) -> Arc<Host> {
    let port = termx_testkit::spawn(persona, 0).await.unwrap();
    let cfg = SshConfig::new("127.0.0.1", port, "netops", SshAuth::Password("lab".into()));
    let handle = termx_session::open(&cfg, SessionOptions::default(), Discard)
        .await
        .unwrap();
    // Que el prompt inicial llegue antes de empezar.
    tokio::time::sleep(Duration::from_millis(300)).await;
    Arc::new(Host(handle))
}

async fn exec(host: Arc<Host>, lang: Language, src: &str) -> Vec<String> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let run = termx_scripting::run(lang, src.into(), host, Limits::default(), tx);
    tokio::time::timeout(Duration::from_secs(20), run.wait())
        .await
        .expect("el script no terminó");
    let mut logs = Vec::new();
    while let Ok(e) = rx.try_recv() {
        match e {
            ScriptEvent::Log { text } => logs.push(text),
            ScriptEvent::Finished { ok, error, .. } => assert!(ok, "falló: {error:?} {logs:?}"),
            _ => {}
        }
    }
    logs
}

#[tokio::test]
async fn cisco_paginacion_y_modos_en_lua() {
    let host = session(Persona::Cisco).await;
    let logs = exec(
        host.clone(),
        Language::Lua,
        r#"
        termx.cmd("enable")
        local ver = termx.cmd("show version")
        termx.log(ver)
        termx.cmd("conf t")
        termx.log("modo=" .. termx.session().mode)
        termx.cmd("end")
        local br = termx.cmd("show ip interface brief")
        for line in br:gmatch("[^\n]+") do
            local ifname, ip = line:match("^(%S+)%s+(%d+%.%d+%.%d+%.%d+)")
            if ifname then termx.log(ifname .. "=" .. ip) end
        end
    "#,
    )
    .await;
    let ver = &logs[0];
    assert!(ver.starts_with("Cisco IOS XE Software"), "{ver}");
    assert!(
        ver.contains("Processor board ID FOC2236X0AB"),
        "falta la 2.ª página: {ver}"
    );
    assert!(!ver.contains("More"), "quedó el paginador: {ver}");
    assert!(!ver.contains("LAB-RT01#"), "quedó el prompt: {ver}");
    assert!(
        ver.lines().all(|l| !l.starts_with(' ')),
        "quedaron los espacios que borran el paginador: {ver:?}"
    );
    assert_eq!(logs[1], "modo=config");
    assert_eq!(
        &logs[2..],
        [
            "GigabitEthernet0/0=10.0.0.1",
            "GigabitEthernet0/1=192.168.10.1",
            "Loopback0=192.0.2.1"
        ]
    );
}

#[tokio::test]
async fn huawei_y_juniper_en_python() {
    if std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
        .arg("--version")
        .output()
        .map_or(true, |o| !o.status.success())
    {
        return;
    }
    let host = session(Persona::Huawei).await;
    let logs = exec(
        host,
        Language::Python,
        r#"
import termx
ver = termx.cmd("display version")
print(ver.splitlines()[-1])
print("More" in ver)
"#,
    )
    .await;
    assert_eq!(
        logs,
        [
            "HUAWEI NE40E-X8A uptime is 35 days, 2 hours, 51 minutes",
            "False"
        ]
    );

    let host = session(Persona::Juniper).await;
    let logs = exec(
        host,
        Language::Python,
        r#"
import termx
out = termx.cmd("show interfaces terse")
down = [l.split()[0] for l in out.splitlines() if l.split()[1:3] == ["up", "down"]]
print(",".join(down))
"#,
    )
    .await;
    assert_eq!(logs, ["ge-0/0/1"]);
}
