//! Prueba de punta a punta: cliente russh real ↔ simulador SSH local.
//! Verifica las capas 1 (banner), 2 (prompt/modo) y 3 (errores) sobre una sesión PTY real.

use std::time::Duration;

use termx_fingerprint::{ExecMode, Fingerprint, Layer, NetOs, Vendor};
use termx_poc::fake_device::{self, Persona};
use termx_poc::pipeline::FingerprintHandle;
use termx_ssh::{PtyEvent, PtySession, SshAuth, SshConfig, SshConnection};
use tokio::sync::watch;

async fn session(persona: Persona) -> (SshConnection, PtySession, FingerprintHandle) {
    let port = fake_device::spawn(persona, 0).await.unwrap();
    let cfg = SshConfig::new("127.0.0.1", port, "admin", SshAuth::Password("lab".into()));
    let conn = SshConnection::connect(&cfg).await.unwrap();
    let fp = FingerprintHandle::spawn(None);
    fp.set_banner(conn.server_banner()).await;
    let pty = conn.open_pty("xterm-256color", 120, 32).await.unwrap();
    (conn, pty, fp)
}

/// Bombea la salida del PTY hacia el actor hasta que se cumpla `pred`.
async fn pump_until(
    pty: &mut PtySession,
    fp: &FingerprintHandle,
    updates: &mut watch::Receiver<Fingerprint>,
    pred: impl Fn(&Fingerprint) -> bool,
) -> Fingerprint {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if pred(&updates.borrow()) {
                return updates.borrow().clone();
            }
            tokio::select! {
                Some(PtyEvent::Data(chunk)) = pty.events.recv() => fp.observe(&chunk),
                _ = updates.changed() => {}
            }
        }
    })
    .await
    .expect("timeout esperando el fingerprint")
}

#[tokio::test]
async fn huawei_banner_prompt_and_mode_change() {
    let (conn, mut pty, fp) = session(Persona::Huawei).await;
    assert_eq!(conn.server_banner(), "SSH-2.0-HUAWEI-1.5");
    let mut updates = fp.subscribe();

    let got = pump_until(&mut pty, &fp, &mut updates, |f| f.mode == ExecMode::User).await;
    assert_eq!((got.vendor, got.os), (Vendor::Huawei, NetOs::HuaweiVrp));
    assert_eq!(got.hostname.as_deref(), Some("LAB-HW01"));
    // El MOTD de VRP («Info: The max number of VTY users…») decide dentro de la familia;
    // el banner HUAWEI dice lo mismo.
    assert_eq!(got.vendor_source, Some(Layer::Prompt));

    pty.writer.write(&b"system-view\r"[..]).await.unwrap();
    let got = pump_until(&mut pty, &fp, &mut updates, |f| f.mode == ExecMode::Config).await;
    assert_eq!(got.vendor, Vendor::Huawei);

    let snap = fp.snapshot(5).await.unwrap();
    assert_eq!(
        snap.recent_lines.last().map(String::as_str),
        Some("[LAB-HW01]")
    );
}

#[tokio::test]
async fn comware_is_told_apart_from_huawei_by_banner() {
    let (_conn, mut pty, fp) = session(Persona::Comware).await;
    let mut updates = fp.subscribe();
    let got = pump_until(&mut pty, &fp, &mut updates, |f| f.mode == ExecMode::User).await;
    assert_eq!((got.vendor, got.os), (Vendor::HpComware, NetOs::Comware));
}

#[tokio::test]
async fn cisco_modes_and_error_layer() {
    let (_conn, mut pty, fp) = session(Persona::Cisco).await;
    let mut updates = fp.subscribe();
    pump_until(&mut pty, &fp, &mut updates, |f| {
        f.vendor == Vendor::Cisco && f.mode == ExecMode::User
    })
    .await;
    pty.writer.write(&b"enable\r"[..]).await.unwrap();
    pump_until(&mut pty, &fp, &mut updates, |f| {
        f.mode == ExecMode::Privileged
    })
    .await;
    pty.writer.write(&b"conf t\r"[..]).await.unwrap();
    pump_until(&mut pty, &fp, &mut updates, |f| f.mode == ExecMode::Config).await;
    pty.writer.write(&b"foo\r"[..]).await.unwrap();
    let got = pump_until(&mut pty, &fp, &mut updates, |f| {
        f.vendor_source == Some(Layer::ErrorHeuristic)
    })
    .await;
    assert_eq!(got.vendor, Vendor::Cisco);
}

#[tokio::test]
async fn linux_and_mikrotik_and_juniper() {
    for (persona, vendor, mode) in [
        (Persona::Linux, Vendor::Linux, ExecMode::User),
        (Persona::MikroTik, Vendor::MikroTik, ExecMode::User),
        (Persona::Juniper, Vendor::Juniper, ExecMode::User),
    ] {
        let (_conn, mut pty, fp) = session(persona).await;
        let mut updates = fp.subscribe();
        let got = pump_until(&mut pty, &fp, &mut updates, |f| {
            f.vendor == vendor && f.mode == mode
        })
        .await;
        assert!(got.confidence > 0.0, "{persona:?}");
    }
}
