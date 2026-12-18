use super::*;

fn feed(n: &mut Negotiator, input: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut d, mut r) = (Vec::new(), Vec::new());
    n.feed(input, &mut d, &mut r);
    (d, r)
}

#[test]
fn separates_data_and_negotiation() {
    let mut n = Negotiator::new("xterm-256color", 120, 32);
    let (data, reply) = feed(
        &mut n,
        &[
            b'H', IAC, WILL, OPT_ECHO, b'i', IAC, WILL, OPT_SGA, IAC, DO, OPT_NAWS, IAC, IAC, b'!',
        ],
    );
    assert_eq!(data, [b'H', b'i', IAC, b'!']);
    assert!(n.server_echo());
    assert!(n.naws_enabled());
    assert_eq!(
        reply,
        [
            IAC, DO, OPT_ECHO, IAC, DO, OPT_SGA, IAC, WILL, OPT_NAWS, IAC, SB, OPT_NAWS, 0, 120, 0,
            32, IAC, SE
        ]
    );
}

#[test]
fn no_negotiation_loops() {
    let mut n = Negotiator::new("vt100", 80, 24);
    let (_, r1) = feed(&mut n, &[IAC, WILL, OPT_ECHO, IAC, DO, 42]);
    assert_eq!(r1, [IAC, DO, OPT_ECHO, IAC, WONT, 42]);
    // Repetir lo mismo no genera respuestas nuevas.
    let (_, r2) = feed(&mut n, &[IAC, WILL, OPT_ECHO, IAC, DO, 42]);
    assert!(r2.is_empty(), "{r2:?}");
    // El servidor apaga el eco: se confirma una sola vez.
    let (_, r3) = feed(&mut n, &[IAC, WONT, OPT_ECHO, IAC, WONT, OPT_ECHO]);
    assert_eq!(r3, [IAC, DONT, OPT_ECHO]);
}

#[test]
fn terminal_type_and_naws_resize() {
    let mut n = Negotiator::new("xterm-256color", 80, 24);
    assert!(n.resize(100, 30).is_none(), "sin NAWS acordado no se envía");
    let (_, r) = feed(
        &mut n,
        &[IAC, DO, OPT_TTYPE, IAC, SB, OPT_TTYPE, 1, IAC, SE],
    );
    let mut expected = vec![IAC, WILL, OPT_TTYPE, IAC, SB, OPT_TTYPE, 0];
    expected.extend(b"XTERM-256COLOR");
    expected.extend([IAC, SE]);
    assert_eq!(r, expected);
    feed(&mut n, &[IAC, DO, OPT_NAWS]);
    // 255 columnas: el byte 0xFF se duplica dentro de la subnegociación.
    assert_eq!(
        n.resize(255, 40).unwrap(),
        [IAC, SB, OPT_NAWS, 0, 255, 255, 0, 40, IAC, SE]
    );
}

#[test]
fn split_commands_across_packets_and_cr_nul() {
    let mut n = Negotiator::new("vt100", 80, 24);
    let (d1, r1) = feed(&mut n, &[b'a', b'\r', IAC]);
    let (d2, r2) = feed(&mut n, &[WILL]);
    let (d3, r3) = feed(&mut n, &[OPT_SGA, 0, b'\r', 0, b'b']);
    assert_eq!(d1, b"a\r");
    assert!(r1.is_empty() && r2.is_empty() && d2.is_empty());
    assert_eq!(r3, [IAC, DO, OPT_SGA]);
    // El NUL tras el IAC no sigue a un CR: se conserva. El de "\r\0" se quita.
    assert_eq!(d3, [0, b'\r', b'b']);
}

#[test]
fn encodes_keyboard_input() {
    assert_eq!(encode_input(b"show run\r"), b"show run\r\0");
    assert_eq!(encode_input(b"a\r\nb"), b"a\r\nb");
    assert_eq!(encode_input(&[IAC]), [IAC, IAC]);
}

#[test]
fn autologin_types_credentials_once() {
    let mut al = AutoLogin::new(Login {
        username: Some("netops".into()),
        password: Some("s3creto".into()),
    });
    assert_eq!(al.observe(b"\r\nUser Access Verification\r\n\r\n"), None);
    assert_eq!(al.observe(b"Username: ").as_deref(), Some(&b"netops\r"[..]));
    assert_eq!(al.observe(b"netops\r\n"), None);
    assert_eq!(al.observe(b"Pass").as_deref(), None);
    assert_eq!(al.observe(b"word: ").as_deref(), Some(&b"s3creto\r"[..]));
    assert!(al.done());
    assert_eq!(al.observe(b"\r\nPassword: "), None, "no se reintenta");
}

#[test]
fn autologin_gives_up_after_window() {
    let mut al = AutoLogin::new(Login {
        username: None,
        password: Some("x".into()),
    });
    al.observe(&vec![b'.'; AUTOLOGIN_WINDOW + 1]);
    assert!(al.done());
    assert_eq!(al.observe(b"Password:"), None);
}

#[tokio::test]
async fn connects_and_negotiates_with_a_server() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(&[IAC, DO, OPT_NAWS, IAC, WILL, OPT_ECHO])
            .await
            .unwrap();
        s.write_all(b"Username: ").await.unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 256];
        while !got.ends_with(b"ops\r\0") {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0, "el cliente cerró: {got:?}");
            got.extend_from_slice(&buf[..n]);
        }
        s.write_all(b"\r\nR1>").await.unwrap();
        got
    });

    let mut cfg = TelnetConfig::new("127.0.0.1", port);
    cfg.login = Some(Login {
        username: Some("ops".into()),
        password: None,
    });
    let mut session = connect(&cfg, 132, 43).await.unwrap();
    let mut screen = Vec::new();
    while !screen.ends_with(b"R1>") {
        match session.events.recv().await.unwrap() {
            TermEvent::Data(d) => screen.extend_from_slice(&d),
            TermEvent::Closed { .. } => panic!("cerrada antes de tiempo"),
        }
    }
    let got = server.await.unwrap();
    // WILL NAWS + tamaño, DO ECHO y el usuario tecleado por el autologin.
    assert!(
        got.windows(10)
            .any(|w| w == [IAC, SB, OPT_NAWS, 0, 132, 0, 43, IAC, SE, IAC]
                || w[..9] == [IAC, SB, OPT_NAWS, 0, 132, 0, 43, IAC, SE]),
        "{got:?}"
    );
    assert!(got.windows(3).any(|w| w == [IAC, DO, OPT_ECHO]));
    assert!(screen.starts_with(b"Username: "));
    session.close().await;
}
