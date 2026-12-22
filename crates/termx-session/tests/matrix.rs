//! Matriz de la Fase 2: cada fabricante objetivo por cada transporte (SSH directo,
//! SSH a través de dos bastiones, Telnet y consola serie). En cada celda la sesión se
//! abre, se entra en modo configuración, se provoca un error de sintaxis y el
//! fingerprinting debe acertar fabricante y modo.
//!
//! Todo contra el simulador: el criterio de salida con equipos reales sigue pendiente.

use std::time::Duration;

use termx_fingerprint::{ExecMode, Fingerprint, Vendor};
use termx_session::{SessionEvent, SessionOptions, SessionSink, Target};
use termx_ssh::{SshAuth, SshConfig};
use termx_telnet::{Login, TelnetConfig};
use termx_testkit::{self as sim, Persona};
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

/// Qué se espera de cada fabricante y cómo llevarlo a modo configuración.
fn expectation(p: Persona) -> (Vendor, ExecMode, &'static [&'static str]) {
    match p {
        Persona::Cisco => (Vendor::Cisco, ExecMode::Config, &["enable", "conf t"]),
        Persona::Aruba => (Vendor::HpAruba, ExecMode::Config, &["enable", "conf t"]),
        Persona::Huawei => (Vendor::Huawei, ExecMode::Config, &["system-view"]),
        Persona::Comware => (Vendor::HpComware, ExecMode::Config, &["system-view"]),
        Persona::Juniper => (Vendor::Juniper, ExecMode::Config, &["configure"]),
        Persona::Nokia => (Vendor::Nokia, ExecMode::Config, &["configure"]),
        Persona::FortiGate => (Vendor::Fortinet, ExecMode::Config, &["config global"]),
        // RouterOS no tiene modo configuración; el shell de Linux es de usuario.
        Persona::MikroTik => (Vendor::MikroTik, ExecMode::User, &[]),
        Persona::Linux => (Vendor::Linux, ExecMode::User, &[]),
    }
}

#[derive(Debug, Clone, Copy)]
enum Transport {
    Ssh,
    SshTwoJumps,
    Telnet,
    TelnetViaJump,
    #[cfg(target_os = "linux")]
    Serial,
}

const TRANSPORTS: &[Transport] = &[
    Transport::Ssh,
    Transport::SshTwoJumps,
    Transport::Telnet,
    Transport::TelnetViaJump,
    #[cfg(target_os = "linux")]
    Transport::Serial,
];

fn ssh(port: u16) -> SshConfig {
    SshConfig::new("127.0.0.1", port, "netops", SshAuth::Password("lab".into()))
}

/// Par PTY maestro/esclavo: el simulador atiende el maestro, TermX abre el esclavo
/// como si fuera `/dev/ttyUSB0`.
#[cfg(target_os = "linux")]
fn console_cable(persona: Persona) -> String {
    use std::os::fd::FromRawFd;
    let (mut master, mut slave) = (0, 0);
    let mut name = [0 as libc::c_char; 128];
    // SAFETY: openpty escribe dos descriptores y un nombre terminado en NUL en búferes
    // propios; los punteros nulos de termios/winsize son válidos.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            name.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(rc, 0, "openpty");
    // SAFETY: `name` lo llenó openpty con una cadena terminada en NUL.
    let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }
        .to_string_lossy()
        .to_string();
    // SAFETY: descriptores recién creados y de nuestra propiedad.
    let master = unsafe { std::fs::File::from_raw_fd(master) };
    // TermX abrirá el esclavo por su ruta (como un puerto real). Este descriptor se
    // mantiene abierto mientras dure la consola: sin ningún esclavo abierto, leer del
    // maestro da EIO y el simulador terminaría antes de que TermX llegue a abrirlo.
    // SAFETY: descriptor recién creado y de nuestra propiedad.
    let slave = unsafe { std::fs::File::from_raw_fd(slave) };
    let master = tokio::fs::File::from_std(master);
    tokio::spawn(async move {
        let _slave = slave;
        sim::serve_console(persona, master).await;
    });
    path
}

async fn open(
    persona: Persona,
    transport: Transport,
    sink: ChannelSink,
) -> termx_session::SessionHandle {
    let target = match transport {
        Transport::Ssh => Target::Ssh(ssh(sim::spawn(persona, 0).await.unwrap())),
        Transport::SshTwoJumps => {
            let b1 = sim::spawn(Persona::Linux, 0).await.unwrap();
            let b2 = sim::spawn(Persona::Linux, 0).await.unwrap();
            let mut cfg = ssh(sim::spawn(persona, 0).await.unwrap());
            cfg.jump = vec![ssh(b1), ssh(b2)];
            Target::Ssh(cfg)
        }
        Transport::Telnet | Transport::TelnetViaJump => {
            let t = sim::spawn_telnet(persona, 0).await.unwrap();
            let mut cfg = TelnetConfig::new("127.0.0.1", t.port);
            cfg.login = Some(Login {
                username: Some("netops".into()),
                password: Some("lab".into()),
            });
            let via = match transport {
                Transport::TelnetViaJump => Some(ssh(sim::spawn(Persona::Linux, 0).await.unwrap())),
                _ => None,
            };
            Target::Telnet {
                cfg,
                via,
                proxy: None,
            }
        }
        #[cfg(target_os = "linux")]
        Transport::Serial => Target::Serial(termx_serial::SerialConfig::new(
            console_cable(persona),
            9600,
        )),
    };
    termx_session::open_target(target, SessionOptions::default(), sink)
        .await
        .unwrap_or_else(|e| panic!("{persona:?} por {transport:?}: {e}"))
}

async fn run_cell(persona: Persona, transport: Transport) -> Result<Fingerprint, String> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let session = open(persona, transport, ChannelSink(tx)).await;
    let (vendor, mode, commands) = expectation(persona);
    let mut screen = String::new();
    let mut last: Option<Fingerprint> = None;

    // Esperar el primer prompt (en Telnet, tras el login automático).
    let ready = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Some(Out::Data(d)) => {
                    screen.push_str(&String::from_utf8_lossy(&d));
                    let t = screen.trim_end();
                    if t.ends_with(['>', '#', '$', ']']) {
                        return;
                    }
                }
                Some(Out::Event(SessionEvent::Fingerprint { fingerprint, .. })) => {
                    last = Some(fingerprint)
                }
                Some(Out::Event(SessionEvent::Closed { .. })) | None => return,
            }
        }
    })
    .await;
    if ready.is_err() {
        return Err(format!("sin prompt: {screen:?}"));
    }
    for cmd in commands {
        session
            .write(format!("{cmd}\r").into_bytes())
            .await
            .unwrap();
    }
    session
        .write(&b"termx-comando-invalido\r"[..])
        .await
        .unwrap();

    let found = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(fp) = &last
                && fp.vendor == vendor
                && fp.mode == mode
                && fp.confidence >= 0.95
            {
                return;
            }
            match rx.recv().await {
                Some(Out::Data(d)) => screen.push_str(&String::from_utf8_lossy(&d)),
                Some(Out::Event(SessionEvent::Fingerprint { fingerprint, .. })) => {
                    last = Some(fingerprint)
                }
                _ => return,
            }
        }
    })
    .await;
    session.close().await;
    match (found, last) {
        (Ok(()), Some(fp)) if fp.vendor == vendor && fp.mode == mode => Ok(fp),
        (_, fp) => Err(format!("fingerprint {fp:?}; pantalla {screen:?}")),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_vendor_over_every_transport() {
    let mut failures = Vec::new();
    let mut table = String::from("\nfabricante   ");
    for t in TRANSPORTS {
        table.push_str(&format!("{:<14}", format!("{t:?}")));
    }
    for persona in Persona::ALL {
        table.push_str(&format!("\n{:<13}", persona.name()));
        for &t in TRANSPORTS {
            match run_cell(persona, t).await {
                Ok(fp) => table.push_str(&format!(
                    "{:<14}",
                    format!("✓ {:.0}%", fp.confidence * 100.0)
                )),
                Err(e) => {
                    table.push_str(&format!("{:<14}", "✗"));
                    failures.push(format!("{persona:?} / {t:?}: {e}"));
                }
            }
        }
    }
    eprintln!("{table}\n");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn telnet_negotiates_window_term_and_autologin() {
    let t = sim::spawn_telnet(Persona::Cisco, 0).await.unwrap();
    let mut cfg = TelnetConfig::new("127.0.0.1", t.port);
    cfg.login = Some(Login {
        username: Some("netops".into()),
        password: Some("s3creto".into()),
    });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let opts = SessionOptions {
        cols: 132,
        rows: 40,
        ..Default::default()
    };
    let session = termx_session::open_target(
        Target::Telnet {
            cfg,
            via: None,
            proxy: None,
        },
        opts,
        ChannelSink(tx),
    )
    .await
    .unwrap();
    assert_eq!(session.info.protocol, "telnet");
    assert!(session.ssh().is_none(), "Telnet no ofrece SFTP ni túneles");
    let mut screen = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !screen.contains("LAB-RT01>") {
            if let Some(Out::Data(d)) = rx.recv().await {
                screen.push_str(&String::from_utf8_lossy(&d));
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{screen:?}"));
    assert!(!screen.contains("s3creto"), "la contraseña no tiene eco");
    session.resize(100, 30).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let seen = t.seen();
    assert_eq!(seen.username.as_deref(), Some("netops"));
    assert_eq!(seen.term.as_deref(), Some("XTERM-256COLOR"));
    assert_eq!(seen.window, Some((100, 30)), "NAWS sigue al redimensionado");
    session.close().await;
}
