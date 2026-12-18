//! # termx-telnet
//!
//! Cliente Telnet (RFC 854) para equipos que todavía no tienen SSH o que solo
//! exponen la consola por un servidor de terminales.
//!
//! * [`Negotiator`]: máquina de estados pura (sin E/S) que separa los datos de los
//!   comandos `IAC` y decide las respuestas. Acepta `ECHO` y `SGA` del servidor,
//!   ofrece `NAWS` (tamaño de ventana) y `TTYPE` (tipo de terminal), y rechaza el
//!   resto. Recuerda lo ya acordado para no entrar en bucles de negociación.
//! * [`AutoLogin`]: si el perfil trae usuario y contraseña, los escribe cuando el
//!   equipo muestra `Username:` / `login:` y `Password:`. Solo una vez cada uno.
//! * [`connect`]: socket Tokio con una tarea lectora y otra escritora. La salida
//!   llega como [`TermEvent`], igual que en SSH y Serial.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use termx_core::TermEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

pub const IAC: u8 = 255;
pub const DONT: u8 = 254;
pub const DO: u8 = 253;
pub const WONT: u8 = 252;
pub const WILL: u8 = 251;
pub const SB: u8 = 250;
pub const SE: u8 = 240;

pub const OPT_ECHO: u8 = 1;
pub const OPT_SGA: u8 = 3;
pub const OPT_TTYPE: u8 = 24;
pub const OPT_NAWS: u8 = 31;

const TTYPE_IS: u8 = 0;
const TTYPE_SEND: u8 = 1;

#[derive(Debug, thiserror::Error)]
pub enum TelnetError {
    #[error("no se pudo conectar a {host}:{port}: {source}")]
    Connect {
        host: String,
        port: u16,
        source: std::io::Error,
    },
    #[error("tiempo de espera agotado al conectar a {0}")]
    Timeout(String),
    #[error("la conexión Telnet está cerrada")]
    Closed,
}

pub type Result<T> = std::result::Result<T, TelnetError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Data,
    Iac,
    Cmd(u8),
    Sb,
    SbIac,
}

/// Negociación Telnet sin E/S. `feed` separa datos y respuestas.
#[derive(Debug)]
pub struct Negotiator {
    state: State,
    sb: Vec<u8>,
    term: String,
    cols: u16,
    rows: u16,
    /// Opciones activas en el servidor (él dijo WILL y respondimos DO).
    him: [bool; 256],
    /// Opciones activas en nuestro lado (él dijo DO y respondimos WILL).
    us: [bool; 256],
    /// Ya rechazadas una vez: no volver a responder (evita bucles con servidores tercos).
    refused_him: [bool; 256],
    refused_us: [bool; 256],
    prev_cr: bool,
}

impl Negotiator {
    pub fn new(term: &str, cols: u16, rows: u16) -> Self {
        Self {
            state: State::Data,
            sb: Vec::new(),
            term: term.to_ascii_uppercase(),
            cols,
            rows,
            him: [false; 256],
            us: [false; 256],
            refused_him: [false; 256],
            refused_us: [false; 256],
            prev_cr: false,
        }
    }

    /// ¿El servidor hace el eco? (si no, el equipo espera eco local; ninguno de los
    /// objetivos de TermX lo necesita, pero se expone para la UI).
    pub fn server_echo(&self) -> bool {
        self.him[OPT_ECHO as usize]
    }

    pub fn naws_enabled(&self) -> bool {
        self.us[OPT_NAWS as usize]
    }

    /// Procesa bytes del socket: los datos para la pantalla van a `data` y las
    /// respuestas para el servidor a `reply`.
    pub fn feed(&mut self, input: &[u8], data: &mut Vec<u8>, reply: &mut Vec<u8>) {
        for &b in input {
            self.state = match self.state {
                State::Data => {
                    if b == IAC {
                        self.prev_cr = false;
                        State::Iac
                    } else {
                        // CR NUL = retorno de carro sin salto (RFC 854): el NUL sobra.
                        if !(self.prev_cr && b == 0) {
                            data.push(b);
                        }
                        self.prev_cr = b == b'\r';
                        State::Data
                    }
                }
                State::Iac => match b {
                    IAC => {
                        data.push(IAC);
                        self.prev_cr = false;
                        State::Data
                    }
                    WILL | WONT | DO | DONT => State::Cmd(b),
                    SB => {
                        self.sb.clear();
                        State::Sb
                    }
                    _ => State::Data, // NOP, GA, AYT…: se ignoran
                },
                State::Cmd(cmd) => {
                    self.negotiate(cmd, b, reply);
                    State::Data
                }
                State::Sb => {
                    if b == IAC {
                        State::SbIac
                    } else {
                        if self.sb.len() < 1024 {
                            self.sb.push(b);
                        }
                        State::Sb
                    }
                }
                State::SbIac => match b {
                    SE => {
                        self.subnegotiation(reply);
                        State::Data
                    }
                    IAC => {
                        self.sb.push(IAC);
                        State::Sb
                    }
                    _ => State::Data,
                },
            };
        }
    }

    fn negotiate(&mut self, cmd: u8, opt: u8, reply: &mut Vec<u8>) {
        let i = opt as usize;
        match cmd {
            WILL => {
                if matches!(opt, OPT_ECHO | OPT_SGA) {
                    if !self.him[i] {
                        self.him[i] = true;
                        reply.extend([IAC, DO, opt]);
                    }
                } else if !self.refused_him[i] {
                    self.refused_him[i] = true;
                    reply.extend([IAC, DONT, opt]);
                }
            }
            WONT if self.him[i] => {
                self.him[i] = false;
                reply.extend([IAC, DONT, opt]);
            }
            DO => {
                if matches!(opt, OPT_TTYPE | OPT_NAWS | OPT_SGA) {
                    if !self.us[i] {
                        self.us[i] = true;
                        reply.extend([IAC, WILL, opt]);
                        if opt == OPT_NAWS {
                            reply.extend(self.naws());
                        }
                    }
                } else if !self.refused_us[i] {
                    self.refused_us[i] = true;
                    reply.extend([IAC, WONT, opt]);
                }
            }
            DONT if self.us[i] => {
                self.us[i] = false;
                reply.extend([IAC, WONT, opt]);
            }
            _ => {}
        }
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        if self.sb.first() == Some(&OPT_TTYPE) && self.sb.get(1) == Some(&TTYPE_SEND) {
            reply.extend([IAC, SB, OPT_TTYPE, TTYPE_IS]);
            reply.extend(self.term.as_bytes());
            reply.extend([IAC, SE]);
        }
    }

    /// Mensaje NAWS con el tamaño actual (los 0xFF se duplican).
    fn naws(&self) -> Vec<u8> {
        let mut out = vec![IAC, SB, OPT_NAWS];
        for b in self
            .cols
            .to_be_bytes()
            .into_iter()
            .chain(self.rows.to_be_bytes())
        {
            out.push(b);
            if b == IAC {
                out.push(IAC);
            }
        }
        out.extend([IAC, SE]);
        out
    }

    /// Nuevo tamaño. Devuelve el mensaje NAWS a enviar si el servidor lo pidió.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Option<Vec<u8>> {
        self.cols = cols;
        self.rows = rows;
        self.naws_enabled().then(|| self.naws())
    }
}

/// Teclado → bytes Telnet: `IAC` se duplica y un `CR` suelto va como `CR NUL`.
pub fn encode_input(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 2);
    for (i, &b) in input.iter().enumerate() {
        match b {
            IAC => out.extend([IAC, IAC]),
            b'\r' if input.get(i + 1) != Some(&b'\n') => out.extend([b'\r', 0]),
            _ => out.push(b),
        }
    }
    out
}

/// Usuario y contraseña para escribir solos en el login del equipo.
#[derive(Clone, Default)]
pub struct Login {
    pub username: Option<String>,
    pub password: Option<String>,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

/// Detecta los avisos de login y devuelve lo que hay que escribir.
#[derive(Debug)]
pub struct AutoLogin {
    login: Login,
    tail: String,
    seen: usize,
    user_sent: bool,
    pass_sent: bool,
}

/// Pasado este volumen sin ver el aviso, se deja de mirar (ya hay sesión).
const AUTOLOGIN_WINDOW: usize = 16 * 1024;

impl AutoLogin {
    pub fn new(login: Login) -> Self {
        Self {
            login,
            tail: String::new(),
            seen: 0,
            user_sent: false,
            pass_sent: false,
        }
    }

    pub fn done(&self) -> bool {
        self.pass_sent
            || self.seen > AUTOLOGIN_WINDOW
            || (self.login.password.is_none() && (self.user_sent || self.login.username.is_none()))
    }

    /// Observa la salida; devuelve la respuesta a teclear, si toca.
    pub fn observe(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if self.done() {
            return None;
        }
        self.seen += data.len();
        self.tail.push_str(&String::from_utf8_lossy(data));
        if self.tail.len() > 256 {
            let cut = self.tail.len() - 256;
            let cut = (cut..self.tail.len())
                .find(|&i| self.tail.is_char_boundary(i))
                .unwrap_or(0);
            self.tail.drain(..cut);
        }
        let last = self
            .tail
            .rsplit(['\n', '\r'])
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_lowercase();
        let ask_user = ["username:", "user name:", "login:", "user:"]
            .iter()
            .any(|p| last.ends_with(p));
        if ask_user
            && !self.user_sent
            && let Some(user) = &self.login.username
        {
            self.user_sent = true;
            self.tail.clear();
            return Some(format!("{user}\r").into_bytes());
        }
        if last.ends_with("password:")
            && !self.pass_sent
            && let Some(pass) = &self.login.password
        {
            self.pass_sent = true;
            self.tail.clear();
            return Some(format!("{pass}\r").into_bytes());
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct TelnetConfig {
    pub host: String,
    pub port: u16,
    pub term: String,
    pub login: Option<Login>,
    pub connect_timeout: Duration,
}

impl TelnetConfig {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            term: "xterm-256color".into(),
            login: None,
            connect_timeout: Duration::from_secs(10),
        }
    }
}

enum Out {
    Bytes(Vec<u8>),
    Shutdown,
}

/// Escritor clonable: teclado, snippets y redimensionado.
#[derive(Clone)]
pub struct TelnetWriter {
    tx: mpsc::Sender<Out>,
    neg: Arc<Mutex<Negotiator>>,
}

impl TelnetWriter {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.tx
            .send(Out::Bytes(encode_input(data)))
            .await
            .map_err(|_| TelnetError::Closed)
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        let msg = self.neg.lock().ok().and_then(|mut n| {
            n.resize(
                cols.min(u16::MAX.into()) as u16,
                rows.min(u16::MAX.into()) as u16,
            )
        });
        match msg {
            Some(m) => self
                .tx
                .send(Out::Bytes(m))
                .await
                .map_err(|_| TelnetError::Closed),
            None => Ok(()),
        }
    }

    /// Cierra el lado de escritura del socket (el servidor suele cerrar después).
    pub async fn shutdown(&self) {
        let _ = self.tx.send(Out::Shutdown).await;
    }
}

/// Sesión Telnet abierta.
pub struct TelnetSession {
    pub events: mpsc::Receiver<TermEvent>,
    pub writer: TelnetWriter,
    reader: AbortHandle,
}

impl TelnetSession {
    /// Corta la sesión sin esperar al servidor.
    pub async fn close(&self) {
        self.writer.shutdown().await;
        self.reader.abort();
    }

    pub fn closer(&self) -> TelnetCloser {
        TelnetCloser {
            writer: self.writer.clone(),
            reader: self.reader.clone(),
        }
    }
}

/// Permite cerrar la sesión desde otra tarea.
#[derive(Clone)]
pub struct TelnetCloser {
    writer: TelnetWriter,
    reader: AbortHandle,
}

impl TelnetCloser {
    pub async fn close(&self) {
        self.writer.shutdown().await;
        self.reader.abort();
    }
}

/// Conecta y arranca las tareas de lectura y escritura.
pub async fn connect(cfg: &TelnetConfig, cols: u32, rows: u32) -> Result<TelnetSession> {
    let target = format!("{}:{}", cfg.host, cfg.port);
    let stream = tokio::time::timeout(
        cfg.connect_timeout,
        TcpStream::connect((cfg.host.as_str(), cfg.port)),
    )
    .await
    .map_err(|_| TelnetError::Timeout(target.clone()))?
    .map_err(|source| TelnetError::Connect {
        host: cfg.host.clone(),
        port: cfg.port,
        source,
    })?;
    let _ = stream.set_nodelay(true);
    Ok(connect_stream(stream, cfg, cols, rows))
}

/// Telnet sobre cualquier flujo ya abierto, p. ej. un canal `direct-tcpip` de un
/// bastión SSH (equipos viejos solo accesibles por Telnet desde la red de gestión).
pub fn connect_stream<S>(stream: S, cfg: &TelnetConfig, cols: u32, rows: u32) -> TelnetSession
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let (mut rd, mut wr) = tokio::io::split(stream);

    let neg = Arc::new(Mutex::new(Negotiator::new(
        &cfg.term,
        cols.min(u16::MAX.into()) as u16,
        rows.min(u16::MAX.into()) as u16,
    )));
    let (out_tx, mut out_rx) = mpsc::channel::<Out>(64);
    let (ev_tx, ev_rx) = mpsc::channel::<TermEvent>(256);

    tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            match msg {
                Out::Bytes(b) => {
                    if wr.write_all(&b).await.is_err() {
                        break;
                    }
                }
                Out::Shutdown => {
                    let _ = wr.shutdown().await;
                    break;
                }
            }
        }
    });

    let reader_neg = neg.clone();
    let reader_out = out_tx.clone();
    let mut autologin = cfg.login.clone().map(AutoLogin::new);
    let reader = tokio::spawn(async move {
        let mut buf = vec![0u8; 16 * 1024];
        let clean = loop {
            let n = match rd.read(&mut buf).await {
                Ok(0) => break true,
                Ok(n) => n,
                Err(_) => break false,
            };
            let (mut data, mut reply) = (Vec::with_capacity(n), Vec::new());
            if let Ok(mut neg) = reader_neg.lock() {
                neg.feed(&buf[..n], &mut data, &mut reply);
            }
            if !reply.is_empty() && reader_out.send(Out::Bytes(reply)).await.is_err() {
                break false;
            }
            if data.is_empty() {
                continue;
            }
            if let Some(al) = autologin.as_mut()
                && let Some(answer) = al.observe(&data)
            {
                let _ = reader_out.send(Out::Bytes(encode_input(&answer))).await;
            }
            // Cola acotada: si la UI se retrasa, se deja de leer y TCP frena al servidor.
            if ev_tx
                .send(TermEvent::Data(Bytes::from(data)))
                .await
                .is_err()
            {
                return;
            }
        };
        let _ = ev_tx
            .send(TermEvent::Closed {
                exit_status: None,
                clean,
            })
            .await;
    });

    TelnetSession {
        events: ev_rx,
        writer: TelnetWriter { tx: out_tx, neg },
        reader: reader.abort_handle(),
    }
}

#[cfg(test)]
mod tests;
