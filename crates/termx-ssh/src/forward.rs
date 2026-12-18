//! Túneles sobre una conexión SSH abierta, como `ssh -L`, `-R` y `-D`.
//!
//! * **Local** (`-L`): TermX escucha en `bind` (por defecto `127.0.0.1`) y cada
//!   conexión entrante viaja por un canal `direct-tcpip` hasta `destino` visto desde
//!   el servidor.
//! * **Remoto** (`-R`): el servidor escucha (`tcpip-forward`) y cada conexión que
//!   recibe llega como canal `forwarded-tcpip`; TermX la reenvía a `destino` visto
//!   desde este equipo.
//! * **Dinámico** (`-D`): proxy SOCKS5 local (sin autenticación, solo `CONNECT`);
//!   el destino lo elige cada cliente.
//!
//! Cada túnel es un par de tareas Tokio por conexión (una copia bidireccional). Se
//! cierra con [`Forward::stop`] o al soltarlo; también muere con la conexión SSH.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::{Result, SshConnection, SshError};

/// Qué túnel abrir. Las direcciones son texto tal como las escribe el usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardSpec {
    /// `-L bind_addr:bind_port:dest_host:dest_port`
    Local {
        bind_addr: String,
        bind_port: u16,
        dest_host: String,
        dest_port: u16,
    },
    /// `-R bind_addr:bind_port:dest_host:dest_port` (escucha el servidor)
    Remote {
        bind_addr: String,
        bind_port: u16,
        dest_host: String,
        dest_port: u16,
    },
    /// `-D bind_addr:bind_port` (SOCKS5)
    Dynamic { bind_addr: String, bind_port: u16 },
}

impl ForwardSpec {
    /// Forma corta estilo OpenSSH: `L 127.0.0.1:8080 → 10.0.0.5:80`.
    pub fn describe(&self) -> String {
        match self {
            Self::Local {
                bind_addr,
                bind_port,
                dest_host,
                dest_port,
            } => format!("L {bind_addr}:{bind_port} → {dest_host}:{dest_port}"),
            Self::Remote {
                bind_addr,
                bind_port,
                dest_host,
                dest_port,
            } => format!("R {bind_addr}:{bind_port} → {dest_host}:{dest_port}"),
            Self::Dynamic {
                bind_addr,
                bind_port,
            } => format!("D {bind_addr}:{bind_port} (SOCKS5)"),
        }
    }
}

/// Contadores de un túnel, para mostrarlos en la UI.
#[derive(Debug, Default)]
pub struct ForwardStats {
    pub active: AtomicUsize,
    pub total: AtomicU64,
    /// Bytes del cliente hacia el destino.
    pub bytes_out: AtomicU64,
    /// Bytes del destino hacia el cliente.
    pub bytes_in: AtomicU64,
}

/// Instantánea de [`ForwardStats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ForwardCounters {
    pub active: usize,
    pub total: u64,
    pub bytes_out: u64,
    pub bytes_in: u64,
}

impl ForwardStats {
    pub fn snapshot(&self) -> ForwardCounters {
        ForwardCounters {
            active: self.active.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            bytes_in: self.bytes_in.load(Ordering::Relaxed),
        }
    }
}

/// Destino local de un túnel remoto.
#[derive(Debug, Clone)]
pub(crate) struct RemoteTarget {
    host: String,
    port: u16,
    stats: Arc<ForwardStats>,
}

/// Túnel en marcha.
pub struct Forward {
    pub spec: ForwardSpec,
    /// Puerto real de escucha (útil si se pidió el 0).
    pub bound_port: u16,
    stats: Arc<ForwardStats>,
    listener: Option<JoinHandle<()>>,
    remote: Option<(Arc<SshConnection>, String, u32)>,
}

impl Forward {
    pub fn counters(&self) -> ForwardCounters {
        self.stats.snapshot()
    }

    /// Deja de aceptar conexiones (las abiertas siguen hasta que terminen). En los
    /// remotos, además, se cancela la escucha en el servidor.
    pub async fn stop(mut self) {
        self.shutdown_listener();
        if let Some((conn, addr, port)) = self.remote.take() {
            if let Ok(mut map) = conn.remote_forwards.lock() {
                map.remove(&(addr.clone(), port));
            }
            let _ = conn.handle.cancel_tcpip_forward(addr, port).await;
        }
    }

    fn shutdown_listener(&mut self) {
        if let Some(task) = self.listener.take() {
            task.abort();
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.shutdown_listener();
        if let Some((conn, addr, port)) = self.remote.take()
            && let Ok(mut map) = conn.remote_forwards.lock()
        {
            map.remove(&(addr, port));
        }
    }
}

impl SshConnection {
    /// Abre un túnel sobre esta conexión.
    pub async fn forward(self: &Arc<Self>, spec: ForwardSpec) -> Result<Forward> {
        let stats = Arc::new(ForwardStats::default());
        match &spec {
            ForwardSpec::Local {
                bind_addr,
                bind_port,
                dest_host,
                dest_port,
            } => {
                let listener = bind(bind_addr, *bind_port).await?;
                let bound_port = listener.local_addr()?.port();
                let conn = Arc::downgrade(self);
                let (host, port) = (dest_host.clone(), *dest_port);
                let st = stats.clone();
                let task = tokio::spawn(async move {
                    while let Ok((tcp, peer)) = listener.accept().await {
                        let Some(conn) = conn.upgrade() else { break };
                        let (host, st) = (host.clone(), st.clone());
                        let _ = tcp.set_nodelay(true);
                        tokio::spawn(async move {
                            match conn.open_direct_tcpip(&host, port, peer).await {
                                Ok(ch) => pipe(tcp, ch, &st).await,
                                Err(e) => {
                                    tracing::warn!(%host, port, error = %e, "túnel local: el servidor no abrió el canal")
                                }
                            }
                        });
                    }
                });
                Ok(Forward {
                    spec,
                    bound_port,
                    stats,
                    listener: Some(task),
                    remote: None,
                })
            }
            ForwardSpec::Dynamic {
                bind_addr,
                bind_port,
            } => {
                let listener = bind(bind_addr, *bind_port).await?;
                let bound_port = listener.local_addr()?.port();
                let conn = Arc::downgrade(self);
                let st = stats.clone();
                let task = tokio::spawn(async move {
                    while let Ok((tcp, peer)) = listener.accept().await {
                        let Some(conn) = conn.upgrade() else { break };
                        let st = st.clone();
                        tokio::spawn(async move {
                            if let Err(e) = socks5(tcp, peer, &conn, &st).await {
                                tracing::debug!(error = %e, "SOCKS5: petición descartada");
                            }
                        });
                    }
                });
                Ok(Forward {
                    spec,
                    bound_port,
                    stats,
                    listener: Some(task),
                    remote: None,
                })
            }
            ForwardSpec::Remote {
                bind_addr,
                bind_port,
                dest_host,
                dest_port,
            } => {
                let addr = if bind_addr.trim().is_empty() {
                    "127.0.0.1".to_string()
                } else {
                    bind_addr.trim().to_string()
                };
                let target = RemoteTarget {
                    host: dest_host.clone(),
                    port: *dest_port,
                    stats: stats.clone(),
                };
                // Registrar antes de pedirlo: la primera conexión puede llegar enseguida.
                let requested = u32::from(*bind_port);
                if requested != 0 {
                    self.remote_forwards
                        .lock()
                        .map_err(|_| SshError::Forward("estado de túneles envenenado".into()))?
                        .insert((addr.clone(), requested), target.clone());
                }
                let port = match self.handle.tcpip_forward(addr.clone(), requested).await {
                    Ok(p) if requested == 0 => p,
                    Ok(_) => requested,
                    Err(e) => {
                        if let Ok(mut map) = self.remote_forwards.lock() {
                            map.remove(&(addr.clone(), requested));
                        }
                        return Err(match e {
                            russh::Error::RequestDenied => SshError::Forward(format!(
                                "el servidor rechazó escuchar en {addr}:{bind_port}"
                            )),
                            other => other.into(),
                        });
                    }
                };
                if requested == 0 {
                    self.remote_forwards
                        .lock()
                        .map_err(|_| SshError::Forward("estado de túneles envenenado".into()))?
                        .insert((addr.clone(), port), target);
                }
                Ok(Forward {
                    spec,
                    bound_port: port as u16,
                    stats,
                    listener: None,
                    remote: Some((self.clone(), addr, port)),
                })
            }
        }
    }
}

async fn bind(addr: &str, port: u16) -> Result<TcpListener> {
    let addr = match addr.trim() {
        "" | "localhost" => "127.0.0.1",
        "*" => "0.0.0.0",
        a => a,
    };
    // Al reconectar, el túnel de la sesión anterior puede tardar unos ms en soltar el
    // puerto: se reintenta un momento antes de dar el puerto por ocupado.
    let mut tries = 0;
    loop {
        match TcpListener::bind((addr, port)).await {
            Ok(l) => return Ok(l),
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrInUse
                    && port != 0
                    && tries < BIND_RETRIES =>
            {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            Err(e) => {
                return Err(SshError::Forward(format!(
                    "no se pudo escuchar en {addr}:{port}: {e}"
                )));
            }
        }
    }
}

/// 15 × 100 ms.
const BIND_RETRIES: u32 = 15;

/// Conexión que llegó por un túnel remoto → destino local.
pub(crate) async fn serve_remote(
    channel: russh::Channel<russh::client::Msg>,
    target: RemoteTarget,
) {
    match TcpStream::connect((target.host.as_str(), target.port)).await {
        Ok(tcp) => pipe(tcp, channel.into_stream(), &target.stats).await,
        Err(e) => {
            tracing::warn!(host = %target.host, port = target.port, error = %e, "túnel remoto: destino local inalcanzable");
        }
    }
}

/// Copia en los dos sentidos hasta que uno cierre, con contadores.
async fn pipe<A, B>(a: A, b: B, stats: &ForwardStats)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    stats.active.fetch_add(1, Ordering::Relaxed);
    stats.total.fetch_add(1, Ordering::Relaxed);
    let mut a = a;
    let mut b = b;
    if let Ok((out, inn)) = tokio::io::copy_bidirectional(&mut a, &mut b).await {
        stats.bytes_out.fetch_add(out, Ordering::Relaxed);
        stats.bytes_in.fetch_add(inn, Ordering::Relaxed);
    }
    stats.active.fetch_sub(1, Ordering::Relaxed);
}

/// Servidor SOCKS5 mínimo (RFC 1928): sin autenticación, solo `CONNECT`.
async fn socks5(
    mut tcp: TcpStream,
    peer: SocketAddr,
    conn: &SshConnection,
    stats: &ForwardStats,
) -> std::io::Result<()> {
    let _ = tcp.set_nodelay(true);
    let mut head = [0u8; 2];
    tcp.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(invalid("solo SOCKS5"));
    }
    let mut methods = vec![0u8; head[1] as usize];
    tcp.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        tcp.write_all(&[5, 0xff]).await?;
        return Err(invalid("el cliente exige autenticación"));
    }
    tcp.write_all(&[5, 0]).await?;

    let mut req = [0u8; 4];
    tcp.read_exact(&mut req).await?;
    if req[0] != 5 {
        return Err(invalid("versión"));
    }
    let host = match req[3] {
        1 => {
            let mut ip = [0u8; 4];
            tcp.read_exact(&mut ip).await?;
            IpAddr::V4(Ipv4Addr::from(ip)).to_string()
        }
        3 => {
            let len = tcp.read_u8().await? as usize;
            let mut name = vec![0u8; len];
            tcp.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| invalid("nombre no UTF-8"))?
        }
        4 => {
            let mut ip = [0u8; 16];
            tcp.read_exact(&mut ip).await?;
            IpAddr::V6(Ipv6Addr::from(ip)).to_string()
        }
        _ => {
            reply(&mut tcp, 8).await?;
            return Err(invalid("tipo de dirección"));
        }
    };
    let port = tcp.read_u16().await?;
    if req[1] != 1 {
        reply(&mut tcp, 7).await?; // comando no soportado (BIND / UDP)
        return Err(invalid("solo CONNECT"));
    }
    match conn.open_direct_tcpip(&host, port, peer).await {
        Ok(channel) => {
            reply(&mut tcp, 0).await?;
            pipe(tcp, channel, stats).await;
            Ok(())
        }
        Err(e) => {
            // 5 = conexión rechazada por el destino.
            reply(&mut tcp, 5).await?;
            Err(std::io::Error::other(e.to_string()))
        }
    }
}

async fn reply(tcp: &mut TcpStream, code: u8) -> std::io::Result<()> {
    tcp.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

fn invalid(msg: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, msg.to_string())
}
