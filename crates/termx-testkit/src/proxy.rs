//! Proxy HTTP `CONNECT` / SOCKS5 de pruebas. Solo escucha en loopback y, sea cual sea el
//! nombre pedido, solo conecta a loopback: así se comprueba que el nombre lo resuelve el proxy.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Http,
    Socks5,
}

pub struct ProxySim {
    pub port: u16,
    targets: Arc<Mutex<Vec<String>>>,
}

impl ProxySim {
    /// Destinos pedidos (`host:puerto`), en orden.
    pub fn targets(&self) -> Vec<String> {
        self.targets.lock().map(|t| t.clone()).unwrap_or_default()
    }
}

/// `auth`: usuario y contraseña que exige.
pub async fn spawn(kind: Kind, auth: Option<(&str, &str)>, port: u16) -> anyhow::Result<ProxySim> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let targets = Arc::new(Mutex::new(Vec::new()));
    let seen = targets.clone();
    let auth = auth.map(|(u, p)| (u.to_string(), p.to_string()));
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (auth, seen) = (auth.clone(), seen.clone());
            tokio::spawn(async move {
                let _ = match kind {
                    Kind::Http => http(tcp, auth, seen).await,
                    Kind::Socks5 => socks5(tcp, auth, seen).await,
                };
            });
        }
    });
    Ok(ProxySim { port, targets })
}

type Seen = Arc<Mutex<Vec<String>>>;
type Credentials = Option<(String, String)>;

fn note(seen: &Seen, target: String) {
    if let Ok(mut s) = seen.lock() {
        s.push(target);
    }
}

async fn http(mut tcp: TcpStream, auth: Credentials, seen: Seen) -> std::io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(tcp.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    // Solo se admite `proxy:secreta`, cuyo Basic es fijo: evita otro codificador base64 aquí.
    if auth.is_some() && !head.contains("Proxy-Authorization: Basic cHJveHk6c2VjcmV0YQ==\r\n") {
        return tcp
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
            .await;
    }
    let target = head.split_whitespace().nth(1).unwrap_or_default();
    note(&seen, target.to_string());
    let port = target.rsplit(':').next().and_then(|p| p.parse().ok());
    match TcpStream::connect(("127.0.0.1", port.unwrap_or(0))).await {
        Ok(mut out) => {
            tcp.write_all(b"HTTP/1.1 200 Connection established\r\nVia: sim\r\n\r\n")
                .await?;
            tokio::io::copy_bidirectional(&mut tcp, &mut out).await?;
            Ok(())
        }
        Err(_) => tcp.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await,
    }
}

async fn socks5(mut tcp: TcpStream, auth: Credentials, seen: Seen) -> std::io::Result<()> {
    async fn field(tcp: &mut TcpStream) -> std::io::Result<Vec<u8>> {
        let mut buf = vec![0; tcp.read_u8().await?.into()];
        tcp.read_exact(&mut buf).await?;
        Ok(buf)
    }
    tcp.read_u8().await?;
    let methods = field(&mut tcp).await?;
    match &auth {
        Some((user, pass)) if methods.contains(&2) => {
            tcp.write_all(&[5, 2]).await?;
            tcp.read_u8().await?;
            let (u, p) = (field(&mut tcp).await?, field(&mut tcp).await?);
            let ok = u == user.as_bytes() && p == pass.as_bytes();
            tcp.write_all(&[1, u8::from(!ok)]).await?;
            if !ok {
                return Ok(());
            }
        }
        Some(_) => return tcp.write_all(&[5, 0xFF]).await,
        None => tcp.write_all(&[5, 0]).await?,
    }
    let mut request = [0u8; 4];
    tcp.read_exact(&mut request).await?;
    let host = match request[3] {
        1 => {
            let mut ip = [0u8; 4];
            tcp.read_exact(&mut ip).await?;
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => String::from_utf8_lossy(&field(&mut tcp).await?).into_owned(),
        _ => return tcp.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await,
    };
    let port = tcp.read_u16().await?;
    note(&seen, format!("{host}:{port}"));
    match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(mut out) => {
            tcp.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await?;
            tokio::io::copy_bidirectional(&mut tcp, &mut out).await?;
            Ok(())
        }
        Err(_) => tcp.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await,
    }
}
