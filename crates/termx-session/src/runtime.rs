//! Ciclo de vida de una sesión interactiva (SSH, Telnet, Serial o terminal local).

use bytes::Bytes;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use termx_core::{Protocol, TermEvent};
use termx_fingerprint::{Fingerprint, ManualHint};
use termx_serial::{SerialCloser, SerialConfig, SerialError, SerialWriter};
use termx_ssh::{ProxyConfig, PtyWriter, SshConfig, SshConnection, SshError};
use termx_telnet::{TelnetCloser, TelnetConfig, TelnetError, TelnetWriter};

use termx_highlight::{Highlighter, RuleSet};
use termx_local::{LocalCloser, LocalConfig, LocalError, LocalWriter};
use tokio::sync::{Notify, broadcast, oneshot, watch};
use tokio::task::JoinHandle;

use crate::fingerprint::{FingerprintHandle, status_line};
use crate::log::{LogOptions, SessionLogger};

/// Tope de un lote de salida hacia la UI. Agrupar reduce mucho el número de
/// mensajes IPC cuando llega un volcado grande (`show run`, `cat` de un log).
pub const MAX_BATCH_BYTES: usize = 64 * 1024;

/// Control de flujo con la UI: si hay más de `HIGH_WATERMARK` bytes enviados que
/// xterm.js aún no confirmó haber pintado, la sesión deja de leer del socket hasta
/// bajar de `LOW_WATERMARK`. El servidor SSH frena por la ventana del canal.
pub const HIGH_WATERMARK: usize = 2 * 1024 * 1024;
pub const LOW_WATERMARK: usize = 512 * 1024;

/// Fragmentos que un suscriptor de la salida (un script) puede tener sin leer antes de perderlos.
const OUTPUT_TAP_CAPACITY: usize = 4096;

/// Destino de la salida de una sesión. Se llama siempre desde la tarea de la
/// sesión, nunca desde la UI, así que las implementaciones no deben bloquear.
pub trait SessionSink: Send + 'static {
    /// Bytes crudos del PTY, ya agrupados (≤ `MAX_BATCH_BYTES` salvo un único fragmento mayor).
    fn data(&mut self, batch: Vec<u8>);
    /// Eventos de estado: fingerprint nuevo o cierre.
    fn event(&mut self, event: SessionEvent);
}

/// Eventos de estado de una sesión. Serializa como `{"type": "...", ...}` para la UI.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionEvent {
    #[serde(rename_all = "camelCase")]
    Fingerprint {
        fingerprint: Fingerprint,
        /// Texto listo para mostrar: `TermX · Cisco CiscoIos · modo Config · R1 · 95%`.
        status: String,
    },
    #[serde(rename_all = "camelCase")]
    Closed {
        exit_status: Option<u32>,
        reason: CloseReason,
    },
}

/// Por qué terminó la sesión. La UI solo ofrece reconexión automática en `ConnectionLost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseReason {
    /// El equipo cerró el canal (`exit`, `logout`, `quit`).
    Exited,
    /// La conexión se cayó sin cierre del canal (red, keepalive agotado, equipo reiniciado).
    ConnectionLost,
    /// La cerró el usuario desde TermX.
    Local,
}

/// Parámetros del PTY y pista manual de fabricante.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub cols: u32,
    pub rows: u32,
    pub manual_hint: Option<ManualHint>,
    /// Registrar la salida en disco.
    pub log: Option<LogOptions>,
    /// Esperar a [`SessionHandle::ack`] (la UI) antes de seguir leyendo. Sin UI, `false`.
    pub flow_control: bool,
    /// Reglas de resaltado (compartidas por todas las sesiones; cambian en caliente).
    /// `None` = la salida llega a la UI tal cual.
    pub highlight: Option<watch::Receiver<Arc<RuleSet>>>,
}

/// Cuánto se espera a que llegue el resto de una palabra partida antes de enviarla.
const HOLD_FLUSH: std::time::Duration = std::time::Duration::from_millis(10);

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            cols: 120,
            rows: 32,
            manual_hint: None,
            log: None,
            flow_control: false,
            highlight: None,
        }
    }
}

/// Bytes en vuelo hacia la UI.
#[derive(Default)]
struct Flow {
    unacked: AtomicUsize,
    drained: Notify,
}

/// A qué conectar.
#[derive(Debug, Clone)]
pub enum Target {
    Ssh(SshConfig),
    /// `via`: bastión SSH (con sus propios saltos) desde el que se abre el Telnet.
    Telnet {
        cfg: TelnetConfig,
        via: Option<SshConfig>,
        /// Proxy de salida. Con bastión no se usa: cuenta el del primer salto.
        proxy: Option<ProxyConfig>,
    },
    Serial(SerialConfig),
    /// Shell del propio equipo.
    Local(LocalConfig),
}

impl Target {
    pub fn protocol(&self) -> Protocol {
        match self {
            Self::Ssh(_) => Protocol::Ssh,
            Self::Telnet { .. } => Protocol::Telnet,
            Self::Serial(_) => Protocol::Serial,
            Self::Local(_) => Protocol::Local,
        }
    }
}

/// Error al abrir o usar una sesión, según el transporte.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Ssh(#[from] SshError),
    #[error(transparent)]
    Telnet(#[from] TelnetError),
    #[error(transparent)]
    Serial(#[from] SerialError),
    #[error(transparent)]
    Local(#[from] LocalError),
}

/// Datos de la conexión que la UI muestra al abrir la pestaña.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedInfo {
    /// `ssh`, `telnet` o `serial`.
    pub protocol: &'static str,
    /// Banner SSH, o descripción del transporte (`Telnet 10.0.0.1:23`, `/dev/ttyUSB0 · 9600 8N1`).
    pub banner: String,
    /// Bastiones atravesados (ProxyJump).
    pub jumps: usize,
    pub host_fingerprint: Option<String>,
    /// Archivo de log, si se pidió y se pudo abrir.
    pub log_path: Option<String>,
    /// Error al abrir el log (la sesión sigue sin log).
    pub log_error: Option<String>,
}

/// Handle de una sesión abierta. Soltarlo sin `close` también la termina.
pub struct SessionHandle {
    pub info: ConnectedInfo,
    protocol: Protocol,
    ssh: Option<Arc<SshConnection>>,
    writer: Writer,
    fingerprint: FingerprintHandle,
    flow: Arc<Flow>,
    /// Copia de la salida cruda para quien la pida (scripts). Débil: al terminar el bucle de
    /// salida los suscriptores reciben `Closed`.
    output: broadcast::WeakSender<Bytes>,
    /// Log en disco; se puede empezar o parar con la sesión abierta ([`Self::set_log`]).
    logger: Arc<Mutex<Option<SessionLogger>>>,
    /// Primera línea del log (`--- TermX: conectado a …`), también al empezar a mitad.
    log_header: String,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// Escritura según el transporte.
#[derive(Clone)]
enum Writer {
    Ssh(PtyWriter),
    Telnet(TelnetWriter),
    Serial(SerialWriter),
    Local(LocalWriter),
}

/// Cierre según el transporte.
enum Closer {
    Ssh(Arc<SshConnection>),
    /// La conexión al bastión, si el Telnet va por SSH.
    Telnet(TelnetCloser, Option<Arc<SshConnection>>),
    Serial(SerialCloser),
    Local(LocalCloser),
}

impl Closer {
    async fn close(&self) {
        match self {
            Self::Ssh(conn) => {
                let _ = conn.disconnect().await;
            }
            Self::Telnet(t, bastion) => {
                t.close().await;
                if let Some(conn) = bastion {
                    let _ = conn.disconnect().await;
                }
            }
            Self::Serial(s) => s.close(),
            Self::Local(l) => l.close(),
        }
    }
}

/// Conecta por SSH, autentica, abre el PTY y arranca el bucle de salida hacia `sink`.
pub async fn open(
    cfg: &SshConfig,
    opts: SessionOptions,
    sink: impl SessionSink,
) -> Result<SessionHandle, SshError> {
    match open_target(Target::Ssh(cfg.clone()), opts, sink).await {
        Ok(h) => Ok(h),
        Err(SessionError::Ssh(e)) => Err(e),
        Err(other) => unreachable!("una sesión SSH no produce {other}"),
    }
}

/// Abre una sesión por cualquier transporte y arranca el bucle de salida hacia `sink`.
pub async fn open_target(
    target: Target,
    opts: SessionOptions,
    sink: impl SessionSink,
) -> Result<SessionHandle, SessionError> {
    let protocol = target.protocol();
    let (events, writer, closer, ssh, banner, host_fingerprint, jumps, header) = match &target {
        Target::Ssh(cfg) => {
            let conn = Arc::new(SshConnection::connect(cfg).await?);
            let pty = conn.open_pty(&cfg.term, opts.cols, opts.rows).await?;
            let banner = conn.server_banner().to_string();
            let fp = conn.host_fingerprint().map(str::to_string);
            let via = cfg
                .jump
                .iter()
                .map(SshConfig::label)
                .collect::<Vec<_>>()
                .join(" → ");
            let header = format!(
                "--- TermX: {}{} · {} · llave del host {}",
                cfg.label(),
                if via.is_empty() {
                    String::new()
                } else {
                    format!(" (vía {via})")
                },
                banner,
                fp.as_deref().unwrap_or("?")
            );
            (
                pty.events,
                Writer::Ssh(pty.writer),
                Closer::Ssh(conn.clone()),
                Some(conn.clone()),
                banner,
                fp,
                conn.jump_count(),
                header,
            )
        }
        Target::Telnet { cfg, via, proxy } => {
            let mut banner = format!("Telnet {}:{}", cfg.host, cfg.port);
            let (t, bastion) = match (via, proxy) {
                (None, Some(proxy)) => {
                    let stream = termx_ssh::proxy::connect(proxy, &cfg.host, cfg.port)
                        .await
                        .map_err(SshError::from)?;
                    banner = format!("{banner} (vía {})", proxy.label());
                    (
                        termx_telnet::connect_stream(stream, cfg, opts.cols, opts.rows),
                        None,
                    )
                }
                (None, None) => (
                    termx_telnet::connect(cfg, opts.cols, opts.rows).await?,
                    None,
                ),
                (Some(ssh), _) => {
                    let conn = Arc::new(SshConnection::connect(ssh).await?);
                    let local = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
                    let stream = conn
                        .open_direct_tcpip(&cfg.host, cfg.port, local)
                        .await
                        .map_err(|e| SshError::Jump {
                            hop: ssh.label(),
                            source: Box::new(e),
                        })?;
                    banner = format!("{banner} (vía {})", ssh.label());
                    (
                        termx_telnet::connect_stream(stream, cfg, opts.cols, opts.rows),
                        Some(conn),
                    )
                }
            };
            let jumps = bastion.as_ref().map_or(0, |c| c.jump_count() + 1);
            let header = format!("--- TermX: {banner}");
            let closer = t.closer();
            (
                t.events,
                Writer::Telnet(t.writer),
                Closer::Telnet(closer, bastion),
                None,
                banner,
                None,
                jumps,
                header,
            )
        }
        Target::Serial(cfg) => {
            let s = termx_serial::open(cfg, true)?;
            let closer = s.closer();
            let banner = cfg.describe();
            let header = format!("--- TermX: serie {banner}");
            (
                s.events,
                Writer::Serial(s.writer),
                Closer::Serial(closer),
                None,
                banner,
                None,
                0,
                header,
            )
        }
        Target::Local(cfg) => {
            let l = termx_local::open(cfg, opts.cols, opts.rows)?;
            let closer = l.closer();
            let banner = cfg.describe();
            let header = format!("--- TermX: terminal local {}", cfg.name);
            (
                l.events,
                Writer::Local(l.writer),
                Closer::Local(closer),
                None,
                banner,
                None,
                0,
                header,
            )
        }
    };
    let (logger, log_error) = match &opts.log {
        Some(log) => match SessionLogger::start(log) {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(format!("{}: {e}", log.path.display()))),
        },
        None => (None, None),
    };
    let info = ConnectedInfo {
        protocol: protocol.as_str(),
        banner,
        jumps,
        host_fingerprint,
        log_path: logger.as_ref().map(|l| l.path().display().to_string()),
        log_error,
    };
    if let Some(l) = &logger {
        l.note(header.clone());
    }
    let logger = Arc::new(Mutex::new(logger));
    let fingerprint = FingerprintHandle::spawn(opts.manual_hint);
    if protocol == Protocol::Ssh {
        fingerprint.set_banner(&info.banner).await;
    }

    let (stop_tx, stop_rx) = oneshot::channel();
    let flow = Arc::new(Flow::default());
    let (output, _) = broadcast::channel(OUTPUT_TAP_CAPACITY);
    let output_weak = output.downgrade();
    let task = tokio::spawn(output_loop(
        closer,
        events,
        Taps {
            fp: fingerprint.clone(),
            logger: logger.clone(),
            flow: opts.flow_control.then(|| flow.clone()),
            output,
        },
        opts.highlight,
        sink,
        stop_rx,
    ));

    Ok(SessionHandle {
        info,
        protocol,
        ssh,
        writer,
        fingerprint,
        flow,
        output: output_weak,
        logger,
        log_header: header,
        stop: Mutex::new(Some(stop_tx)),
        task: Mutex::new(Some(task)),
    })
}

/// Copias de la salida fuera del camino a pantalla, y control de flujo.
struct Taps {
    fp: FingerprintHandle,
    /// Sin contención: solo lo toma el bucle de salida, salvo al empezar o parar el log.
    logger: Arc<Mutex<Option<SessionLogger>>>,
    flow: Option<Arc<Flow>>,
    /// Sin suscriptores no cuesta nada más que comprobar un contador.
    output: broadcast::Sender<Bytes>,
}

impl Taps {
    fn push(&self, batch: &mut Vec<u8>, chunk: Bytes) {
        batch.extend_from_slice(&chunk);
        self.fp.observe(&chunk);
        if let Ok(l) = self.logger.lock()
            && let Some(l) = l.as_ref()
        {
            l.record(&chunk);
        }
        if self.output.receiver_count() > 0 {
            let _ = self.output.send(chunk);
        }
    }
}

/// Resaltado de la salida, si la sesión lo usa.
struct Paint {
    hl: Highlighter,
    rules: watch::Receiver<Arc<RuleSet>>,
}

impl Paint {
    fn new(mut rules: watch::Receiver<Arc<RuleSet>>) -> Self {
        let hl = Highlighter::new(rules.borrow_and_update().clone());
        Self { hl, rules }
    }
}

/// Entrega un lote a la UI (resaltado si toca) y lo cuenta para el control de flujo.
fn deliver(batch: Vec<u8>, paint: &mut Option<Paint>, taps: &Taps, sink: &mut impl SessionSink) {
    let batch = match paint {
        Some(p) => {
            let mut out = Vec::with_capacity(batch.len() + batch.len() / 8);
            p.hl.process(&batch, &mut out);
            out
        }
        None => batch,
    };
    if batch.is_empty() {
        return;
    }
    if let Some(flow) = &taps.flow {
        flow.unacked.fetch_add(batch.len(), Ordering::AcqRel);
    }
    sink.data(batch);
}

fn flush_paint(paint: &mut Option<Paint>, taps: &Taps, sink: &mut impl SessionSink) {
    if let Some(p) = paint
        && p.hl.has_pending()
    {
        let mut out = Vec::new();
        p.hl.flush(&mut out);
        if let Some(flow) = &taps.flow {
            flow.unacked.fetch_add(out.len(), Ordering::AcqRel);
        }
        sink.data(out);
    }
}

async fn output_loop(
    closer: Closer,
    mut events: tokio::sync::mpsc::Receiver<TermEvent>,
    taps: Taps,
    highlight: Option<watch::Receiver<Arc<RuleSet>>>,
    mut sink: impl SessionSink,
    mut stop: oneshot::Receiver<()>,
) {
    let mut updates = taps.fp.subscribe();
    let mut paint = highlight.map(Paint::new);
    let (exit_status, reason) = loop {
        let pending = paint.as_ref().is_some_and(|p| p.hl.has_pending());
        // Backpressure: con demasiados bytes sin confirmar, no se lee más del PTY.
        if let Some(flow) = &taps.flow
            && flow.unacked.load(Ordering::Acquire) > HIGH_WATERMARK
        {
            tokio::select! {
                _ = wait_drained(flow) => continue,
                _ = &mut stop => break (None, CloseReason::Local),
            }
        }
        tokio::select! {
            ev = events.recv() => match ev {
                Some(TermEvent::Data(first)) => {
                    // Agrupar todo lo que ya esté en cola, sin esperar a más.
                    let mut pending_close = None;
                    let mut batch = Vec::with_capacity(first.len());
                    taps.push(&mut batch, first);
                    while batch.len() < MAX_BATCH_BYTES {
                        match events.try_recv() {
                            Ok(TermEvent::Data(chunk)) => taps.push(&mut batch, chunk),
                            Ok(TermEvent::Closed { exit_status, clean }) => {
                                pending_close = Some((exit_status, close_reason(clean)));
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    deliver(batch, &mut paint, &taps, &mut sink);
                    if let Some(closed) = pending_close {
                        break closed;
                    }
                }
                Some(TermEvent::Closed { exit_status, clean }) => break (exit_status, close_reason(clean)),
                None => break (None, CloseReason::ConnectionLost),
            },
            Ok(()) = updates.changed() => {
                let fingerprint = updates.borrow_and_update().clone();
                if let Some(p) = &mut paint {
                    p.hl.set_vendor(fingerprint.vendor);
                }
                let status = status_line(&fingerprint);
                sink.event(SessionEvent::Fingerprint { fingerprint, status });
            }
            Ok(()) = async {
                match &mut paint {
                    Some(p) => p.rules.changed().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Some(p) = &mut paint {
                    let rules = p.rules.borrow_and_update().clone();
                    p.hl.set_rules(rules);
                }
            }
            // La palabra retenida no tuvo continuación a tiempo: se envía ya.
            _ = tokio::time::sleep(HOLD_FLUSH), if pending => {
                flush_paint(&mut paint, &taps, &mut sink);
            }
            _ = &mut stop => break (None, CloseReason::Local),
        }
    };
    flush_paint(&mut paint, &taps, &mut sink);
    closer.close().await;
    if let Ok(mut l) = taps.logger.lock()
        && let Some(l) = l.take()
    {
        l.note(format!(
            "--- sesión cerrada ({reason:?}, exit {exit_status:?})"
        ));
    }
    sink.event(SessionEvent::Closed {
        exit_status,
        reason,
    });
}

fn close_reason(clean: bool) -> CloseReason {
    if clean {
        CloseReason::Exited
    } else {
        CloseReason::ConnectionLost
    }
}

async fn wait_drained(flow: &Flow) {
    loop {
        let notified = flow.drained.notified();
        if flow.unacked.load(Ordering::Acquire) <= LOW_WATERMARK {
            return;
        }
        notified.await;
    }
}

impl SessionHandle {
    /// Empieza (`Some`) o para (`None`) el log con la sesión abierta. Devuelve la ruta del
    /// archivo nuevo. Parar suelta el escritor, que vacía su cola y cierra el archivo.
    pub fn set_log(&self, opts: Option<&LogOptions>) -> std::io::Result<Option<PathBuf>> {
        let next = match opts {
            Some(o) => {
                let l = SessionLogger::start(o)?;
                l.note(format!("{} (log iniciado)", self.log_header));
                Some(l)
            }
            None => None,
        };
        let path = next.as_ref().map(|l| l.path().to_path_buf());
        let mut cur = self
            .logger
            .lock()
            .map_err(|_| std::io::Error::other("lock envenenado"))?;
        if let Some(old) = cur.take() {
            old.note("--- log detenido");
        }
        *cur = next;
        Ok(path)
    }

    /// Ruta del log activo, si se está grabando.
    pub fn log_path(&self) -> Option<PathBuf> {
        self.logger
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|l| l.path().to_path_buf()))
    }

    /// Teclado, pegado o snippet → PTY / socket / puerto.
    pub async fn write(&self, data: impl Into<Bytes>) -> Result<(), SessionError> {
        let data: Bytes = data.into();
        match &self.writer {
            Writer::Ssh(w) => w.write(data).await?,
            Writer::Telnet(w) => w.write(&data).await?,
            Writer::Serial(w) => w.write(&data).await?,
            Writer::Local(w) => w.write(&data).await?,
        }
        Ok(())
    }

    /// Lo llama la UI cuando el addon `fit` de xterm.js recalcula columnas y filas.
    /// En serie no hay forma de avisar al equipo: no hace nada.
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SessionError> {
        match &self.writer {
            Writer::Ssh(w) => w.resize(cols, rows).await?,
            Writer::Telnet(w) => w.resize(cols, rows).await?,
            Writer::Serial(_) => {}
            Writer::Local(w) => w.resize(cols, rows)?,
        }
        Ok(())
    }

    pub fn protocol(&self) -> Protocol {
        self.protocol
    }

    /// Conexión SSH de la sesión, para abrir SFTP o túneles sobre ella.
    pub fn ssh(&self) -> Option<Arc<SshConnection>> {
        self.ssh.clone()
    }

    /// La UI confirma que xterm.js pintó `bytes` (callback de `write`).
    pub fn ack(&self, bytes: usize) {
        // Resta con saturación (bucle CAS: `fetch_update` está obsoleto en Rust reciente).
        let unacked = &self.flow.unacked;
        let mut prev = unacked.load(Ordering::Acquire);
        while let Err(actual) = unacked.compare_exchange_weak(
            prev,
            prev.saturating_sub(bytes),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            prev = actual;
        }
        if prev.saturating_sub(bytes) <= LOW_WATERMARK {
            self.flow.drained.notify_waiters();
        }
    }

    /// Bytes enviados a la UI y aún sin confirmar.
    pub fn unacked(&self) -> usize {
        self.flow.unacked.load(Ordering::Acquire)
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint.current()
    }

    /// Salida cruda (sin resaltado de TermX) desde este momento. Si la sesión ya terminó,
    /// el receptor devuelve `Closed` al primer `recv`.
    pub fn subscribe_output(&self) -> broadcast::Receiver<Bytes> {
        match self.output.upgrade() {
            Some(tx) => tx.subscribe(),
            None => broadcast::channel(1).1,
        }
    }

    pub async fn set_manual_hint(&self, hint: Option<ManualHint>) {
        self.fingerprint.set_manual_hint(hint).await;
    }

    /// Fingerprint y últimas `lines` líneas de texto plano, al día. Solo lo pide el copiloto.
    pub async fn snapshot(&self, lines: usize) -> Option<crate::fingerprint::SessionSnapshot> {
        self.fingerprint.snapshot(lines).await
    }

    /// Cierra el canal, desconecta y espera a que el sink reciba `Closed`.
    /// Llamarlo dos veces, o tras un cierre del servidor, no hace nada.
    pub async fn close(&self) {
        self.signal_stop();
        let task = self.task.lock().ok().and_then(|mut t| t.take());
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    fn signal_stop(&self) {
        if let Some(stop) = self.stop.lock().ok().and_then(|mut s| s.take()) {
            let _ = stop.send(());
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.signal_stop();
    }
}
