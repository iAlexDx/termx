//! La sesión completa contra el simulador SSH: lo mismo que hará la pestaña de la app.

use std::time::Duration;

use termx_fingerprint::{ExecMode, Vendor};
use termx_session::{CloseReason, SessionEvent, SessionOptions, SessionSink};
use termx_ssh::{SshAuth, SshConfig};
use termx_testkit::{self as fake_device, Persona};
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

async fn wait_for(
    rx: &mut mpsc::UnboundedReceiver<Out>,
    screen: &mut String,
    mut pred: impl FnMut(&str, Option<&SessionEvent>) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await.expect("la sesión terminó antes de tiempo") {
                Out::Data(b) => {
                    screen.push_str(&String::from_utf8_lossy(&b));
                    if pred(screen, None) {
                        return;
                    }
                }
                Out::Event(ev) => {
                    if pred(screen, Some(&ev)) {
                        return;
                    }
                }
            }
        }
    })
    .await
    .expect("tiempo agotado esperando la condición");
}

#[tokio::test]
async fn open_write_fingerprint_and_close() {
    let port = fake_device::spawn(Persona::Cisco, 0).await.unwrap();
    let cfg = SshConfig::new("127.0.0.1", port, "admin", SshAuth::Password("lab".into()));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let session = termx_session::open(&cfg, SessionOptions::default(), ChannelSink(tx))
        .await
        .unwrap();
    assert!(!session.info.banner.is_empty());
    assert!(session.info.host_fingerprint.is_some());

    let mut screen = String::new();
    wait_for(&mut rx, &mut screen, |s, _| s.trim_end().ends_with('>')).await;

    session.write(&b"enable\r"[..]).await.unwrap();
    session.write(&b"configure terminal\r"[..]).await.unwrap();
    wait_for(&mut rx, &mut screen, |_, ev| {
        matches!(ev, Some(SessionEvent::Fingerprint { fingerprint, .. })
            if fingerprint.vendor == Vendor::Cisco && fingerprint.mode == ExecMode::Config)
    })
    .await;
    assert_eq!(session.fingerprint().mode, ExecMode::Config);

    session.resize(200, 50).await.unwrap();
    session.close().await;
    let mut closed = false;
    while let Ok(out) = rx.try_recv() {
        if let Out::Event(SessionEvent::Closed { .. }) = out {
            closed = true;
        }
    }
    assert!(closed, "el sink debe recibir Closed al cerrar");
}

#[test]
fn events_serialize_for_the_ui() {
    let ev = SessionEvent::Closed {
        exit_status: Some(0),
        reason: CloseReason::Exited,
    };
    assert_eq!(
        serde_json::to_string(&ev).unwrap(),
        r#"{"type":"closed","exitStatus":0,"reason":"exited"}"#
    );
}
