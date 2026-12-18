//! Fase 2 contra el simulador: ProxyJump encadenado y túneles L / R / D.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use termx_ssh::forward::ForwardSpec;
use termx_ssh::{
    HostKeyPolicy, HostKeyVerifier, PtyEvent, SshAuth, SshConfig, SshConnection, SshError,
};
use termx_testkit::{self as sim, Persona};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn cfg(port: u16) -> SshConfig {
    SshConfig::new("127.0.0.1", port, "ops", SshAuth::Password("lab".into()))
}

/// Anota qué hosts se verificaron (uno por salto).
#[derive(Default)]
struct Recorder(Mutex<Vec<u16>>);

#[async_trait::async_trait]
impl HostKeyVerifier for Recorder {
    async fn verify(&self, _host: &str, port: u16, _key: &russh::keys::PublicKey) -> bool {
        self.0.lock().unwrap().push(port);
        true
    }
}

/// Servidor TCP de eco en loopback.
async fn echo_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    port
}

async fn roundtrip(stream: &mut TcpStream, msg: &[u8]) -> Vec<u8> {
    stream.write_all(msg).await.unwrap();
    let mut got = vec![0u8; msg.len()];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut got))
        .await
        .expect("sin respuesta por el túnel")
        .unwrap();
    got
}

async fn screen_until(pty: &mut termx_ssh::PtySession, needle: &str) -> String {
    let mut screen = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !screen.contains(needle) {
            match pty.events.recv().await.unwrap() {
                PtyEvent::Data(d) => screen.push_str(&String::from_utf8_lossy(&d)),
                PtyEvent::Closed { .. } => panic!("cerrada: {screen:?}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no apareció {needle:?} en {screen:?}"));
    screen
}

#[tokio::test]
async fn proxyjump_through_two_bastions_verifies_every_hop() {
    let b1 = sim::spawn(Persona::Linux, 0).await.unwrap();
    let b2 = sim::spawn(Persona::Linux, 0).await.unwrap();
    let target = sim::spawn(Persona::Cisco, 0).await.unwrap();
    let rec = Arc::new(Recorder::default());
    let policy = HostKeyPolicy::Verify(rec.clone());

    let mut c = cfg(target);
    c.host_key = policy.clone();
    c.jump = vec![cfg(b1), cfg(b2)];
    for hop in &mut c.jump {
        hop.host_key = policy.clone();
    }
    let conn = SshConnection::connect(&c).await.unwrap();
    assert_eq!(conn.jump_count(), 2);
    assert_eq!(
        conn.server_banner(),
        "SSH-2.0-Cisco-1.25",
        "el banner es el del destino"
    );
    assert_eq!(*rec.0.lock().unwrap(), vec![b1, b2, target]);

    let mut pty = conn.open_pty("xterm", 80, 24).await.unwrap();
    screen_until(&mut pty, "LAB-RT01>").await;
    pty.writer.write(&b"enable\r"[..]).await.unwrap();
    screen_until(&mut pty, "LAB-RT01#").await;
    conn.disconnect().await.unwrap();
}

#[tokio::test]
async fn proxyjump_errors_name_the_failing_hop() {
    let bastion = sim::spawn(Persona::Linux, 0).await.unwrap();
    // Puerto sin nadie escuchando (se libera enseguida).
    let dead = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    // El destino no responde detrás del bastión.
    let mut c = cfg(dead);
    c.jump = vec![cfg(bastion)];
    let err = SshConnection::connect(&c).await.err().unwrap();
    match &err {
        SshError::Jump { hop, .. } => assert!(hop.ends_with(&format!(":{bastion}")), "{hop}"),
        other => panic!("se esperaba un error de salto: {other:?}"),
    }
    assert!(err.to_string().contains("bastión no pudo abrir"), "{err}");

    // El propio bastión no existe.
    let mut c = cfg(bastion);
    c.jump = vec![cfg(dead)];
    let err = SshConnection::connect(&c).await.err().unwrap();
    assert!(matches!(err, SshError::Jump { .. }), "{err:?}");
    assert!(
        matches!(err.root(), SshError::Io(_) | SshError::Russh(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn local_forward_reaches_destination_through_the_server() {
    let echo = echo_server().await;
    let port = sim::spawn(Persona::Linux, 0).await.unwrap();
    let conn = Arc::new(SshConnection::connect(&cfg(port)).await.unwrap());
    let fwd = conn
        .forward(ForwardSpec::Local {
            bind_addr: "127.0.0.1".into(),
            bind_port: 0,
            dest_host: "127.0.0.1".into(),
            dest_port: echo,
        })
        .await
        .unwrap();
    assert_ne!(fwd.bound_port, 0);
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    assert_eq!(roundtrip(&mut s, b"show version").await, b"show version");
    assert_eq!(fwd.counters().active, 1);
    drop(s);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let c = fwd.counters();
    assert_eq!((c.active, c.total), (0, 1));
    assert_eq!((c.bytes_out, c.bytes_in), (12, 12));

    let bound = fwd.bound_port;
    fwd.stop().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        TcpStream::connect(("127.0.0.1", bound)).await.is_err(),
        "tras parar, el puerto local se libera"
    );
}

#[tokio::test]
async fn local_forward_refuses_busy_port() {
    let port = sim::spawn(Persona::Linux, 0).await.unwrap();
    let conn = Arc::new(SshConnection::connect(&cfg(port)).await.unwrap());
    let busy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let err = conn
        .forward(ForwardSpec::Local {
            bind_addr: "127.0.0.1".into(),
            bind_port: busy.local_addr().unwrap().port(),
            dest_host: "127.0.0.1".into(),
            dest_port: 1,
        })
        .await
        .err()
        .unwrap();
    assert!(matches!(err, SshError::Forward(_)), "{err:?}");
}

#[tokio::test]
async fn dynamic_forward_is_a_socks5_proxy() {
    let echo = echo_server().await;
    let port = sim::spawn(Persona::Linux, 0).await.unwrap();
    let conn = Arc::new(SshConnection::connect(&cfg(port)).await.unwrap());
    let fwd = conn
        .forward(ForwardSpec::Dynamic {
            bind_addr: "localhost".into(),
            bind_port: 0,
        })
        .await
        .unwrap();

    // IPv4
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await.unwrap();
    assert_eq!(r, [5, 0]);
    let mut req = vec![5, 1, 0, 1, 127, 0, 0, 1];
    req.extend(echo.to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut rep = [0u8; 10];
    s.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep[1], 0, "CONNECT aceptado");
    assert_eq!(roundtrip(&mut s, b"via socks").await, b"via socks");

    // Nombre de dominio
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    s.read_exact(&mut r).await.unwrap();
    let mut req = vec![5, 1, 0, 3, 9];
    req.extend(b"localhost");
    req.extend(echo.to_be_bytes());
    s.write_all(&req).await.unwrap();
    s.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep[1], 0);
    assert_eq!(roundtrip(&mut s, b"dns").await, b"dns");

    // Destino que el servidor no abre (el simulador solo conecta a loopback).
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    s.read_exact(&mut r).await.unwrap();
    s.write_all(&[5, 1, 0, 1, 10, 255, 255, 1, 0, 80])
        .await
        .unwrap();
    s.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep[1], 5, "conexión rechazada");

    // Sin "sin autenticación" entre los métodos ofrecidos.
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    s.write_all(&[5, 1, 2]).await.unwrap();
    s.read_exact(&mut r).await.unwrap();
    assert_eq!(r, [5, 0xff]);
    assert_eq!(fwd.counters().total, 2);
}

#[tokio::test]
async fn remote_forward_brings_server_connections_back_home() {
    let echo = echo_server().await;
    let port = sim::spawn(Persona::Linux, 0).await.unwrap();
    let conn = Arc::new(SshConnection::connect(&cfg(port)).await.unwrap());
    let fwd = conn
        .forward(ForwardSpec::Remote {
            bind_addr: "127.0.0.1".into(),
            bind_port: 0,
            dest_host: "127.0.0.1".into(),
            dest_port: echo,
        })
        .await
        .unwrap();
    assert_ne!(fwd.bound_port, 0, "el servidor eligió un puerto");
    // El simulador escucha en ese puerto, en "su" loopback.
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    assert_eq!(
        roundtrip(&mut s, b"desde el servidor").await,
        b"desde el servidor"
    );
    drop(s);
    let bound = fwd.bound_port;
    fwd.stop().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let gone = match TcpStream::connect(("127.0.0.1", bound)).await {
        Err(_) => true,
        Ok(mut s) => {
            let mut b = [0u8; 1];
            let _ = s.write_all(b"x").await;
            matches!(
                tokio::time::timeout(Duration::from_secs(1), s.read(&mut b)).await,
                Ok(Ok(0)) | Ok(Err(_))
            )
        }
    };
    assert!(gone, "tras parar el túnel el servidor deja de reenviar");
}

#[tokio::test]
async fn forwards_work_through_a_bastion() {
    let echo = echo_server().await;
    let bastion = sim::spawn(Persona::Linux, 0).await.unwrap();
    let target = sim::spawn(Persona::Linux, 0).await.unwrap();
    let mut c = cfg(target);
    c.jump = vec![cfg(bastion)];
    let conn = Arc::new(SshConnection::connect(&c).await.unwrap());
    let fwd = conn
        .forward(ForwardSpec::Local {
            bind_addr: String::new(),
            bind_port: 0,
            dest_host: "localhost".into(),
            dest_port: echo,
        })
        .await
        .unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", fwd.bound_port))
        .await
        .unwrap();
    assert_eq!(roundtrip(&mut s, b"2 saltos").await, b"2 saltos");
}
