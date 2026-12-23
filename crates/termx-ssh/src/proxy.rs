//! Salida por proxy: HTTP `CONNECT` y SOCKS5 (RFC 1928/1929).
//!
//! Solo cambia cómo se abre el primer TCP. El nombre del destino lo resuelve el proxy, así
//! que funciona con nombres que solo existen al otro lado.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Tiempo máximo hasta tener el túnel abierto (el proxy también espera al destino).
const TIMEOUT: Duration = Duration::from_secs(30);
/// Tope de la cabecera de respuesta de un proxy HTTP.
const MAX_HEADER: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    Http,
    Socks5,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProxyAuth {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for ProxyAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProxyAuth({}, ***)", self.username)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub auth: Option<ProxyAuth>,
}

impl ProxyConfig {
    pub fn label(&self) -> String {
        let scheme = match self.kind {
            ProxyKind::Http => "http",
            ProxyKind::Socks5 => "socks5",
        };
        format!("{scheme}://{}:{}", self.host, self.port)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    #[error("no se pudo conectar con el proxy {proxy}: {source}")]
    Unreachable {
        proxy: String,
        source: std::io::Error,
    },
    #[error("el proxy {0} no aceptó el usuario o la contraseña")]
    Auth(String),
    #[error("el proxy no pudo abrir la conexión: {0}")]
    Refused(String),
    #[error("respuesta inesperada del proxy: {0}")]
    Protocol(String),
    #[error("el proxy {0} no respondió a tiempo")]
    Timeout(String),
    #[error("error de E/S con el proxy: {0}")]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, ProxyError>;

/// Abre un TCP hacia `host:port` a través del proxy.
pub async fn connect(proxy: &ProxyConfig, host: &str, port: u16) -> Result<TcpStream> {
    tokio::time::timeout(TIMEOUT, open(proxy, host, port))
        .await
        .map_err(|_| ProxyError::Timeout(proxy.label()))?
}

async fn open(proxy: &ProxyConfig, host: &str, port: u16) -> Result<TcpStream> {
    // Un salto de línea en el host se colaría como otra cabecera HTTP.
    if host.is_empty() || host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ProxyError::Protocol("host de destino no válido".into()));
    }
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|source| ProxyError::Unreachable {
            proxy: proxy.label(),
            source,
        })?;
    stream.set_nodelay(true)?;
    match proxy.kind {
        ProxyKind::Http => http_connect(&mut stream, proxy, host, port).await?,
        ProxyKind::Socks5 => socks5_connect(&mut stream, proxy, host, port).await?,
    }
    Ok(stream)
}

async fn http_connect(
    stream: &mut TcpStream,
    proxy: &ProxyConfig,
    host: &str,
    port: u16,
) -> Result<()> {
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(a) = &proxy.auth {
        let token = base64(format!("{}:{}", a.username, a.password).as_bytes());
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await?;

    // Byte a byte: lo que venga tras la línea en blanco ya es del servidor SSH.
    let mut header = Vec::with_capacity(256);
    while !header.ends_with(b"\r\n\r\n") {
        if header.len() >= MAX_HEADER {
            return Err(ProxyError::Protocol("cabecera demasiado larga".into()));
        }
        match stream.read_u8().await {
            Ok(b) => header.push(b),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(ProxyError::Protocol("cerró la conexión".into()));
            }
            Err(e) => return Err(e.into()),
        }
    }
    let header = String::from_utf8_lossy(&header);
    let status_line = header.lines().next().unwrap_or_default().trim();
    let status = status_line
        .strip_prefix("HTTP/1.")
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok());
    match status {
        Some(200..=299) => Ok(()),
        Some(407) => Err(ProxyError::Auth(proxy.label())),
        Some(_) => Err(ProxyError::Refused(status_line.to_string())),
        None => Err(ProxyError::Protocol("no parece un proxy HTTP".into())),
    }
}

async fn socks5_connect(
    stream: &mut TcpStream,
    proxy: &ProxyConfig,
    host: &str,
    port: u16,
) -> Result<()> {
    const NO_AUTH: u8 = 0;
    const USER_PASS: u8 = 2;
    let too_long = || ProxyError::Protocol("usuario, contraseña o host demasiado largo".into());

    let methods: &[u8] = if proxy.auth.is_some() {
        &[NO_AUTH, USER_PASS]
    } else {
        &[NO_AUTH]
    };
    let mut hello = vec![5, methods.len() as u8];
    hello.extend_from_slice(methods);
    stream.write_all(&hello).await?;
    let mut choice = [0u8; 2];
    read_reply(stream, &mut choice).await?;
    if choice[0] != 5 {
        return Err(ProxyError::Protocol("no parece un proxy SOCKS5".into()));
    }
    match (choice[1], &proxy.auth) {
        (NO_AUTH, _) => {}
        (USER_PASS, Some(a)) => {
            let mut msg = vec![1];
            for field in [&a.username, &a.password] {
                msg.push(u8::try_from(field.len()).map_err(|_| too_long())?);
                msg.extend_from_slice(field.as_bytes());
            }
            stream.write_all(&msg).await?;
            let mut status = [0u8; 2];
            read_reply(stream, &mut status).await?;
            if status[1] != 0 {
                return Err(ProxyError::Auth(proxy.label()));
            }
        }
        // 0xFF = ningún método aceptable: pide usuario y contraseña.
        _ => return Err(ProxyError::Auth(proxy.label())),
    }

    let mut request = vec![5, 1, 0];
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            request.push(3);
            request.push(u8::try_from(host.len()).map_err(|_| too_long())?);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await?;

    let mut reply = [0u8; 4];
    read_reply(stream, &mut reply).await?;
    if reply[1] != 0 {
        return Err(ProxyError::Refused(
            match reply[1] {
                2 => "las reglas del proxy no lo permiten",
                3 => "red inalcanzable",
                4 => "equipo inalcanzable",
                5 => "conexión rechazada por el equipo",
                6 => "tiempo agotado",
                _ => "fallo general",
            }
            .into(),
        ));
    }
    // Dirección con la que salió el proxy: no interesa, pero hay que consumirla.
    let rest = match reply[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(stream.read_u8().await?),
        _ => return Err(ProxyError::Protocol("dirección desconocida".into())),
    };
    let mut skip = vec![0u8; rest + 2];
    read_reply(stream, &mut skip).await
}

async fn read_reply(stream: &mut TcpStream, buf: &mut [u8]) -> Result<()> {
    match stream.read_exact(buf).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            Err(ProxyError::Protocol("cerró la conexión".into()))
        }
        Err(e) => Err(e.into()),
    }
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .chain([0, 0].iter())
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(super::base64(plain.as_bytes()), encoded);
        }
    }
}
