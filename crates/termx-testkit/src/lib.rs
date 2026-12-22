//! Simulador de equipos de red para desarrollar y probar TermX sin hardware.
//!
//! * **SSH** (`spawn`, `spawn_with`): servidor `russh` con la CLI de cada fabricante,
//!   canales `direct-tcpip` (para ProxyJump y túneles `-L`/`-D`), `tcpip-forward`
//!   (túneles `-R`) y, si se pide, subsistema SFTP sobre una carpeta local.
//! * **Telnet** (`spawn_telnet`): negociación IAC real, pantalla de login y la misma CLI.
//! * **Serie** (`serve_console`): la CLI sobre cualquier flujo de bytes (un PTY en
//!   las pruebas, como si fuera un cable de consola).
//!
//! * **Proxy** (`proxy::spawn`): HTTP `CONNECT` y SOCKS5, con o sin contraseña.
//!
//! Acepta cualquier usuario y contraseña, salvo que se pida otra cosa con [`SimAuth`]. Solo escucha en loopback y solo abre
//! conexiones hacia loopback.

pub mod llm;
pub mod proxy;
mod sftp;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use russh::server::{Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId, MethodKind, SshId};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persona {
    Cisco,
    Huawei,
    Comware,
    /// HPE Aruba AOS-CX (sintaxis estilo Cisco).
    Aruba,
    Juniper,
    /// Nokia SR OS (CLI clásica).
    Nokia,
    MikroTik,
    FortiGate,
    Linux,
}

impl Persona {
    /// Los 9 perfiles: los 7 fabricantes objetivo (HP en sus dos sabores) y Linux.
    pub const ALL: [Persona; 9] = [
        Self::Cisco,
        Self::Huawei,
        Self::Comware,
        Self::Aruba,
        Self::Juniper,
        Self::Nokia,
        Self::MikroTik,
        Self::FortiGate,
        Self::Linux,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "cisco" => Self::Cisco,
            "huawei" => Self::Huawei,
            "comware" | "h3c" => Self::Comware,
            "aruba" | "aoscx" => Self::Aruba,
            "juniper" | "junos" => Self::Juniper,
            "nokia" | "sros" => Self::Nokia,
            "mikrotik" => Self::MikroTik,
            "fortigate" | "fortinet" => Self::FortiGate,
            "linux" => Self::Linux,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cisco => "cisco",
            Self::Huawei => "huawei",
            Self::Comware => "comware",
            Self::Aruba => "aruba",
            Self::Juniper => "juniper",
            Self::Nokia => "nokia",
            Self::MikroTik => "mikrotik",
            Self::FortiGate => "fortigate",
            Self::Linux => "linux",
        }
    }

    fn banner(self) -> &'static str {
        match self {
            Self::Cisco => "SSH-2.0-Cisco-1.25",
            Self::Huawei => "SSH-2.0-HUAWEI-1.5",
            Self::Comware => "SSH-2.0-Comware-7.1.064",
            Self::Juniper | Self::Linux | Self::Aruba => "SSH-2.0-OpenSSH_9.6",
            Self::Nokia => "SSH-2.0-OpenSSH_8.0",
            Self::MikroTik => "SSH-2.0-ROSSSH",
            // FortiOS 7 anuncia una cadena aleatoria: la detección sale del prompt.
            Self::FortiGate => "SSH-2.0-Kx7qP2mT",
        }
    }

    fn motd(self) -> &'static str {
        match self {
            Self::Huawei => "\r\nInfo: The max number of VTY users is 10.\r\n",
            Self::Juniper => "--- JUNOS 23.4R1.9 built 2024-01-01\r\n",
            Self::Nokia => {
                "\r\nSR OS Software\r\nCopyright (c) Nokia 2024. All Rights Reserved.\r\n\r\n"
            }
            Self::MikroTik => {
                "\r\n  MikroTik RouterOS 7.16 (c) 1999-2024       https://www.mikrotik.com/\r\n\r\n"
            }
            Self::Aruba => "\r\nAruba Operating System Software\r\n\r\n",
            Self::Linux => "Welcome to Ubuntu 24.04 LTS\r\n",
            _ => "\r\n",
        }
    }
}

/// Estado de la CLI simulada: nivel 0 = usuario, 1 = privilegiado/sistema, 2 = config.
#[derive(Clone)]
struct Device {
    persona: Persona,
    level: u8,
    line: String,
    last_cr: bool,
    /// Dentro de `pager` (pantalla alternativa, como `less` o `top`).
    pager: bool,
    /// Resto de una salida paginada (`--More--`): sale con la siguiente tecla.
    more: Option<String>,
}

/// Resultado de procesar bytes del teclado.
struct Fed {
    out: String,
    close: bool,
}

impl Device {
    fn new(persona: Persona) -> Self {
        Self {
            persona,
            level: 0,
            line: String::new(),
            last_cr: false,
            pager: false,
            more: None,
        }
    }

    fn prompt(&self) -> String {
        let (p, l) = (self.persona, self.level);
        match (p, l) {
            (Persona::Cisco, 0) => "LAB-RT01>".into(),
            (Persona::Cisco, 1) => "LAB-RT01#".into(),
            (Persona::Cisco, _) => "LAB-RT01(config)#".into(),
            (Persona::Aruba, 0) => "LAB-SW01>".into(),
            (Persona::Aruba, 1) => "LAB-SW01#".into(),
            (Persona::Aruba, _) => "LAB-SW01(config)#".into(),
            (Persona::Huawei, 0) => "<LAB-HW01>".into(),
            (Persona::Huawei, _) => "[LAB-HW01]".into(),
            (Persona::Comware, 0) => "<LAB-H3C01>".into(),
            (Persona::Comware, _) => "[LAB-H3C01]".into(),
            (Persona::Juniper, 0) => "netops@LAB-MX01> ".into(),
            (Persona::Juniper, _) => "[edit]\r\nnetops@LAB-MX01# ".into(),
            (Persona::Nokia, 0) => "A:LAB-PE01# ".into(),
            (Persona::Nokia, _) => "*A:LAB-PE01>config# ".into(),
            (Persona::MikroTik, _) => "[admin@LAB-MT01] > ".into(),
            (Persona::FortiGate, 0) => "LAB-FGT01 # ".into(),
            (Persona::FortiGate, _) => "LAB-FGT01 (global) # ".into(),
            (Persona::Linux, _) => "\x1b[01;32mops@lab-srv01\x1b[00m:\x1b[01;34m~\x1b[00m$ ".into(),
        }
    }

    /// Bytes del teclado → eco + salida. Acepta `\r`, `\r\n`, `\r\0` y `\n` como Enter.
    fn feed(&mut self, data: &[u8]) -> Fed {
        let mut out = String::new();
        for &b in data {
            // Paginador: cualquier tecla muestra el resto (como el espacio en IOS/VRP).
            if let Some(rest) = self.more.take() {
                out.push_str("\r                    \r");
                out.push_str(&rest);
                out.push_str(&self.prompt());
                continue;
            }
            let was_cr = std::mem::replace(&mut self.last_cr, b == b'\r');
            match b {
                b'\n' if was_cr => {}
                b'\r' | b'\n' => {
                    let cmd = std::mem::take(&mut self.line);
                    let (text, close) = self.run(&cmd);
                    out.push_str("\r\n");
                    out.push_str(&text);
                    if close {
                        return Fed { out, close: true };
                    }
                    if self.more.is_none() {
                        out.push_str(&self.prompt());
                    }
                }
                0x7f | 0x08 => {
                    if self.line.pop().is_some() {
                        out.push_str("\x08 \x08");
                    }
                }
                b if b >= 0x20 => {
                    self.line.push(b as char);
                    out.push(b as char);
                }
                _ => {}
            }
        }
        Fed { out, close: false }
    }

    /// Devuelve (salida, cerrar sesión).
    fn run(&mut self, cmd: &str) -> (String, bool) {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return (String::new(), false);
        }
        // `flood <KiB>`: volcado grande para probar backpressure y rendimiento.
        if let Some(kib) = cmd
            .strip_prefix("flood ")
            .and_then(|n| n.trim().parse::<usize>().ok())
        {
            let line = format!(
                "{:<79}\r\n",
                "interface GigabitEthernet0/0/1 description uplink"
            );
            let mut out = String::with_capacity(kib * 1024 + 81);
            while out.len() < kib * 1024 {
                out.push_str(&line);
            }
            return (out, false);
        }
        if let Some(text) = cmd.strip_prefix("echo ") {
            return (format!("{text}\r\n"), false);
        }
        // `pager`: entra en la pantalla alternativa (como less/top); la siguiente línea sale.
        if self.pager {
            self.pager = false;
            return ("\x1b[?1049l".into(), false);
        }
        if cmd == "pager" {
            self.pager = true;
            return (
                "\x1b[?1049h\x1b[H\x1b[2JPAGER Gi0/1 down 10.0.0.1 (q para salir)\r\n".into(),
                false,
            );
        }
        let p = self.persona;
        if let Some((page, rest, marker)) = paged_version(p, cmd) {
            self.more = Some(rest);
            return (format!("{page}{marker}"), false);
        }
        if let Some(table) = interface_table(p, cmd) {
            return (table, false);
        }
        let next = match (p, cmd) {
            (_, "exit" | "quit" | "logout" | "/quit") if self.level == 0 => {
                return (String::new(), true);
            }
            (Persona::Nokia, "exit all") => Some(0),
            (_, "exit" | "quit" | "end" | "return" | "/") => Some(self.level.saturating_sub(1)),
            (Persona::Cisco | Persona::Aruba, "enable") => Some(1),
            (Persona::Cisco | Persona::Aruba, "conf t" | "configure terminal")
                if self.level >= 1 =>
            {
                Some(2)
            }
            (Persona::Huawei | Persona::Comware, "system-view") => Some(1),
            (Persona::Juniper, "configure" | "edit") => Some(1),
            (Persona::Nokia, "configure") => Some(1),
            (Persona::FortiGate, "config global") => Some(1),
            _ => None,
        };
        if let Some(level) = next {
            self.level = level;
            let info = match (p, cmd) {
                (Persona::Huawei | Persona::Comware, "system-view") => {
                    "Enter system view, return user view with return command.\r\n"
                }
                (Persona::Juniper, "configure") => "Entering configuration mode\r\n",
                _ => "",
            };
            return (info.into(), false);
        }
        let caret = format!("{}^\r\n", " ".repeat(self.prompt().len()));
        let err = match p {
            Persona::Cisco => format!("{caret}% Invalid input detected at '^' marker.\r\n\r\n"),
            Persona::Huawei => {
                format!("{caret}Error: Unrecognized command found at '^' position.\r\n")
            }
            Persona::Comware => format!("{caret}% Unrecognized command found at '^' position.\r\n"),
            Persona::Aruba => format!("Invalid input: {cmd}\r\n"),
            Persona::Juniper => format!("{caret}unknown command.\r\n"),
            Persona::Nokia => "Error: Bad command.\r\n".to_string(),
            Persona::MikroTik => format!("bad command name {cmd} (line 1 column 1)\r\n"),
            Persona::FortiGate => {
                format!("Unknown action 0\r\ncommand parse error before '{cmd}'\r\n")
            }
            Persona::Linux => format!("{cmd}: command not found\r\n"),
        };
        (err, false)
    }
}

/// `show version` / `display version` en dos páginas, con el paginador de cada fabricante.
fn paged_version(p: Persona, cmd: &str) -> Option<(String, String, &'static str)> {
    let (page, rest, marker): (&[&str], &[&str], _) = match (p, cmd) {
        (Persona::Cisco, "show version" | "sh ver") => (
            &[
                "Cisco IOS XE Software, Version 17.09.04a",
                "Cisco IOS Software [Cupertino], Catalyst L3 Switch Software (CAT9K_IOSXE)",
                "ROM: IOS-XE ROMMON",
            ],
            &[
                "LAB-RT01 uptime is 12 weeks, 3 days, 4 hours, 7 minutes",
                "System image file is \"bootflash:packages.conf\"",
                "cisco C9300-48P (X86) processor with 1419044K/6147K bytes of memory.",
                "Processor board ID FOC2236X0AB",
            ],
            " --More-- ",
        ),
        (Persona::Huawei, "display version" | "dis ver") => (
            &[
                "Huawei Versatile Routing Platform Software",
                "VRP (R) software, Version 8.220 (NE40E V800R022C00SPC500)",
            ],
            &[
                "Copyright (C) 2012-2026 Huawei Technologies Co., Ltd.",
                "HUAWEI NE40E-X8A uptime is 35 days, 2 hours, 51 minutes",
            ],
            "  ---- More ----",
        ),
        _ => return None,
    };
    let lines = |l: &[&str]| l.iter().map(|r| format!("{r}\r\n")).collect::<String>();
    Some((lines(page), lines(rest), marker))
}

/// Salida de ejemplo de los comandos de interfaces de cada fabricante (para el resaltado).
fn interface_table(p: Persona, cmd: &str) -> Option<String> {
    let rows: &[&str] = match (p, cmd) {
        (Persona::Cisco | Persona::Aruba, "show ip interface brief" | "sh ip int br") => &[
            "Interface              IP-Address      OK? Method Status                Protocol",
            "GigabitEthernet0/0     10.0.0.1        YES NVRAM  up                    up",
            "GigabitEthernet0/1     192.168.10.1    YES NVRAM  up                    up",
            "GigabitEthernet0/2     unassigned      YES NVRAM  administratively down down",
            "Loopback0              192.0.2.1       YES NVRAM  up                    up",
        ],
        (Persona::Cisco, "show logging" | "sh log") => &[
            "*Dec 18 10:12:41.123: %LINK-3-UPDOWN: Interface GigabitEthernet0/2, changed state to down",
            "*Dec 18 10:12:42.130: %LINEPROTO-5-UPDOWN: Line protocol on Interface GigabitEthernet0/1, changed state to up",
            "*Dec 18 10:13:02.001: %SYS-4-CONFIG_RESOLVE_FAILURE: System config parse from (tftp://255.255.255.255/network-confg) failed",
            "*Dec 18 10:14:15.555: %BGP-5-ADJCHANGE: neighbor 10.0.0.2 Up",
        ],
        (Persona::Huawei | Persona::Comware, "display interface brief" | "dis int br") => &[
            "Interface                   PHY   Protocol  InUti OutUti   inErrors  outErrors",
            "GigabitEthernet0/0/1        up    up        0.01%  0.02%          0          0",
            "GigabitEthernet0/0/2        down  down         0%     0%          0          0",
            "Vlanif10                    up    up           --     --          0          0",
            "LoopBack0                   up    up(s)        0%     0%          0          0",
        ],
        (Persona::Juniper, "show interfaces terse") => &[
            "Interface               Admin Link Proto    Local                 Remote",
            "ge-0/0/0                up    up",
            "ge-0/0/0.0              up    up   inet     10.0.0.1/31",
            "ge-0/0/1                up    down",
            "lo0.0                   up    up   inet     192.0.2.7           --> 0/0",
        ],
        _ => return None,
    };
    Some(rows.iter().map(|r| format!("{r}\r\n")).collect())
}

// ─────────────────────────────── SSH ───────────────────────────────

/// Código de doble factor que espera el simulador.
pub const SIM_CODE: &str = "123456";

/// Cómo autentica el simulador.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SimAuth {
    /// Cualquier contraseña o llave.
    #[default]
    Any,
    /// Como PAM con doble factor: solo `keyboard-interactive`, contraseña y luego código.
    PasswordThenCode { password: String },
    /// Cualquier llave y después el código (`AuthenticationMethods publickey,keyboard-interactive`).
    KeyThenCode,
}

/// Opciones del simulador SSH.
#[derive(Clone)]
pub struct SimOptions {
    pub auth: SimAuth,
    pub persona: Persona,
    pub host_key: russh::keys::PrivateKey,
    /// Si se da, el subsistema SFTP sirve esta carpeta como `/`.
    pub sftp_root: Option<PathBuf>,
}

impl SimOptions {
    pub fn new(persona: Persona) -> anyhow::Result<Self> {
        Ok(Self {
            persona,
            host_key: random_host_key()?,
            sftp_root: None,
            auth: SimAuth::default(),
        })
    }
}

#[derive(Clone)]
struct Server {
    auth: SimAuth,
    persona: Persona,
    sftp_root: Option<PathBuf>,
}

impl russh::server::Server for Server {
    type Handler = Handler;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Handler {
        Handler {
            auth: self.auth.clone(),
            first_factor: false,
            asked: Asked::Nothing,
            device: Device::new(self.persona),
            sftp_root: self.sftp_root.clone(),
            pending: HashMap::new(),
            shell_channels: Vec::new(),
            forwards: Arc::default(),
        }
    }
}

/// Última pregunta enviada por `keyboard-interactive`.
#[derive(PartialEq)]
enum Asked {
    Nothing,
    Password,
    Code,
}

pub struct Handler {
    auth: SimAuth,
    /// La llave ya se aceptó: falta el código.
    first_factor: bool,
    asked: Asked,
    device: Device,
    sftp_root: Option<PathBuf>,
    /// Canales abiertos aún sin uso: pasan a SFTP o se sueltan al pedir el shell.
    pending: HashMap<ChannelId, Channel<Msg>>,
    /// Canales con la CLI. Los demás (SFTP, direct-tcpip) no pasan por `Device`.
    shell_channels: Vec<ChannelId>,
    /// Escuchas de `tcpip-forward`: (dirección, puerto) → tarea.
    forwards: Arc<Mutex<HashMap<(String, u32), tokio::task::AbortHandle>>>,
}

impl Drop for Handler {
    fn drop(&mut self) {
        if let Ok(map) = self.forwards.lock() {
            for task in map.values() {
                task.abort();
            }
        }
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl russh::server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        Ok(match self.auth {
            SimAuth::Any => Auth::Accept,
            _ => Auth::reject(),
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _user: &str,
        _submethods: &str,
        response: Option<russh::server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let ask = |prompt: &'static str| Auth::Partial {
            name: "".into(),
            instructions: "".into(),
            prompts: vec![(prompt.into(), false)].into(),
        };
        let answer = response
            .and_then(|mut r| r.next())
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let asked = std::mem::replace(&mut self.asked, Asked::Nothing);
        Ok(match (&self.auth, asked, answer) {
            (SimAuth::PasswordThenCode { password }, Asked::Password, Some(a)) => {
                if a != *password {
                    return Ok(Auth::reject());
                }
                self.asked = Asked::Code;
                ask("Verification code: ")
            }
            (_, Asked::Code, Some(a)) if a == SIM_CODE => Auth::Accept,
            (SimAuth::PasswordThenCode { .. }, Asked::Nothing, _) => {
                self.asked = Asked::Password;
                ask("Password: ")
            }
            (SimAuth::KeyThenCode, Asked::Nothing, _) if self.first_factor => {
                self.asked = Asked::Code;
                ask("Verification code: ")
            }
            _ => Auth::reject(),
        })
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(match self.auth {
            SimAuth::Any => Auth::Accept,
            SimAuth::PasswordThenCode { .. } => Auth::reject(),
            SimAuth::KeyThenCode => {
                self.first_factor = true;
                Auth::Reject {
                    proceed_with_methods: Some((&[MethodKind::KeyboardInteractive][..]).into()),
                    partial_success: true,
                }
            }
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.pending.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    /// Bastión / túnel local: abre la conexión pedida (solo a loopback) y la empalma.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let port = u16::try_from(port_to_connect).unwrap_or(0);
        if !is_loopback(host_to_connect) || port == 0 {
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }
        match TcpStream::connect((host_to_connect, port)).await {
            Ok(mut tcp) => {
                reply.accept().await;
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                });
            }
            Err(_) => {
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    /// Túnel remoto: el simulador escucha en loopback y devuelve cada conexión al cliente.
    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut Session,
    ) -> Result<bool, Self::Error> {
        if !is_loopback(address) && !address.is_empty() {
            return Ok(false);
        }
        let Ok(listener) =
            TcpListener::bind(("127.0.0.1", u16::try_from(*port).unwrap_or(0))).await
        else {
            return Ok(false);
        };
        let bound = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        *port = bound.into();
        let handle = session.handle();
        let addr = address.to_string();
        let reported = addr.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, peer)) = listener.accept().await {
                let Ok(channel) = handle
                    .channel_open_forwarded_tcpip(
                        reported.clone(),
                        bound.into(),
                        peer.ip().to_string(),
                        peer.port().into(),
                    )
                    .await
                else {
                    continue;
                };
                tokio::spawn(async move {
                    let mut stream = channel.into_stream();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut tcp).await;
                });
            }
        });
        if let Ok(mut map) = self.forwards.lock() {
            map.insert((addr, bound.into()), task.abort_handle());
        }
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _session: &mut Session,
    ) -> Result<bool, Self::Error> {
        let task = self
            .forwards
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&(address.to_string(), port)));
        Ok(task.map(|t| t.abort()).is_some())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match (name, &self.sftp_root, self.pending.remove(&channel)) {
            ("sftp", Some(root), Some(ch)) => {
                session.channel_success(channel)?;
                russh_sftp::server::run(ch.into_stream(), sftp::RootedFs::new(root.clone())).await;
            }
            _ => session.channel_failure(channel)?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _w: u32,
        _h: u32,
        _pw: u32,
        _ph: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        // El shell se atiende con `data`: el objeto canal no hace falta.
        self.pending.remove(&channel);
        self.shell_channels.push(channel);
        session.channel_success(channel)?;
        let hello = format!("{}{}", self.device.persona.motd(), self.device.prompt());
        session.data(channel, hello.into_bytes())?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.shell_channels.contains(&channel) {
            return Ok(());
        }
        let fed = self.device.feed(data);
        if !fed.out.is_empty() {
            session.data(channel, fed.out.into_bytes())?;
        }
        if fed.close {
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
        }
        Ok(())
    }
}

/// Arranca el simulador en `127.0.0.1:port` (0 = puerto libre). Devuelve el puerto real.
pub async fn spawn(persona: Persona, port: u16) -> anyhow::Result<u16> {
    spawn_with_key(persona, port, random_host_key()?).await
}

/// Llave de host Ed25519 nueva.
pub fn random_host_key() -> anyhow::Result<russh::keys::PrivateKey> {
    Ok(russh::keys::PrivateKey::random(
        &mut rand::rng(),
        russh::keys::Algorithm::Ed25519,
    )?)
}

/// Como [`spawn`], con una llave de host fija (tests de `known_hosts`).
pub async fn spawn_with_key(
    persona: Persona,
    port: u16,
    host_key: russh::keys::PrivateKey,
) -> anyhow::Result<u16> {
    spawn_with(
        SimOptions {
            persona,
            host_key,
            sftp_root: None,
            auth: SimAuth::default(),
        },
        port,
    )
    .await
}

/// Simulador SSH con todas las opciones.
pub async fn spawn_with(opts: SimOptions, port: u16) -> anyhow::Result<u16> {
    let methods: &[MethodKind] = match opts.auth {
        SimAuth::Any => &[MethodKind::Password, MethodKind::PublicKey],
        SimAuth::PasswordThenCode { .. } => &[MethodKind::KeyboardInteractive],
        SimAuth::KeyThenCode => &[MethodKind::PublicKey],
    };
    let config = Arc::new(russh::server::Config {
        methods: methods.into(),
        server_id: SshId::Standard(opts.persona.banner().into()),
        keys: vec![opts.host_key],
        auth_rejection_time: std::time::Duration::from_millis(0),
        auth_rejection_time_initial: Some(std::time::Duration::from_millis(0)),
        ..Default::default()
    });
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let mut server = Server {
        auth: opts.auth,
        persona: opts.persona,
        sftp_root: opts.sftp_root,
    };
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    Ok(port)
}

// ─────────────────────────────── Telnet ───────────────────────────────

const IAC: u8 = 255;
const SB: u8 = 250;
const SE: u8 = 240;
const WILL: u8 = 251;
const DO: u8 = 253;

/// Lo que el cliente negoció con el simulador Telnet (para las pruebas).
#[derive(Debug, Default, Clone)]
pub struct TelnetSeen {
    /// Tamaño recibido por NAWS (columnas, filas).
    pub window: Option<(u16, u16)>,
    /// Tipo de terminal recibido por TTYPE.
    pub term: Option<String>,
    /// Usuario tecleado en el login.
    pub username: Option<String>,
}

/// Simulador Telnet en marcha.
pub struct TelnetSim {
    pub port: u16,
    seen: Arc<Mutex<TelnetSeen>>,
}

impl TelnetSim {
    pub fn seen(&self) -> TelnetSeen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Arranca un servidor Telnet en loopback con login (`Username:` / `Password:`).
pub async fn spawn_telnet(persona: Persona, port: u16) -> anyhow::Result<TelnetSim> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let seen = Arc::new(Mutex::new(TelnetSeen::default()));
    let shared = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(telnet_client(persona, tcp, shared.clone()));
        }
    });
    Ok(TelnetSim { port, seen })
}

#[derive(PartialEq)]
enum Login {
    User,
    Pass,
    Shell,
}

async fn telnet_client(persona: Persona, mut tcp: TcpStream, seen: Arc<Mutex<TelnetSeen>>) {
    let _ = tcp.set_nodelay(true);
    // Eco y supresión de GA del lado del servidor; pedir tamaño y tipo de terminal.
    let hello = [
        IAC, WILL, 1, IAC, WILL, 3, IAC, DO, 31, IAC, DO, 24, IAC, SB, 24, 1, IAC, SE,
    ];
    if tcp.write_all(&hello).await.is_err() {
        return;
    }
    let _ = tcp
        .write_all(b"\r\nUser Access Verification\r\n\r\nUsername: ")
        .await;
    let mut device = Device::new(persona);
    let mut state = Login::User;
    let mut field = String::new();
    let mut iac = IacStrip::default();
    let mut buf = [0u8; 4096];
    loop {
        let n = match tcp.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let data = iac.strip(&buf[..n], &seen);
        if data.is_empty() {
            continue;
        }
        if state == Login::Shell {
            let fed = device.feed(&data);
            if tcp.write_all(fed.out.as_bytes()).await.is_err() || fed.close {
                return;
            }
            continue;
        }
        let mut out = Vec::new();
        for &b in &data {
            match b {
                b'\r' | b'\n' => {
                    if field.is_empty() && b == b'\n' {
                        continue;
                    }
                    let value = std::mem::take(&mut field);
                    out.extend(b"\r\n");
                    match state {
                        Login::User => {
                            if let Ok(mut s) = seen.lock() {
                                s.username = Some(value);
                            }
                            out.extend(b"Password: ");
                            state = Login::Pass;
                        }
                        Login::Pass => {
                            out.extend(persona.motd().as_bytes());
                            out.extend(device.prompt().as_bytes());
                            state = Login::Shell;
                            break;
                        }
                        Login::Shell => {}
                    }
                }
                b if b >= 0x20 => {
                    field.push(b as char);
                    if state == Login::User {
                        out.push(b); // la contraseña no tiene eco
                    }
                }
                _ => {}
            }
        }
        if tcp.write_all(&out).await.is_err() {
            return;
        }
    }
}

/// Quita los comandos IAC del flujo del cliente y anota NAWS/TTYPE.
#[derive(Default)]
struct IacStrip {
    state: u8, // 0 datos, 1 IAC, 2 comando, 3 SB, 4 SB+IAC
    sb: Vec<u8>,
}

impl IacStrip {
    fn strip(&mut self, input: &[u8], seen: &Mutex<TelnetSeen>) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        for &b in input {
            self.state = match (self.state, b) {
                (0, IAC) => 1,
                (0, _) => {
                    out.push(b);
                    0
                }
                (1, IAC) => {
                    out.push(IAC);
                    0
                }
                (1, 251..=254) => 2,
                (1, SB) => {
                    self.sb.clear();
                    3
                }
                (1, _) | (2, _) => 0,
                (3, IAC) => 4,
                (3, _) => {
                    self.sb.push(b);
                    3
                }
                (4, SE) => {
                    if let Ok(mut s) = seen.lock() {
                        match self.sb.as_slice() {
                            [31, c1, c0, r1, r0] => {
                                s.window = Some((
                                    u16::from_be_bytes([*c1, *c0]),
                                    u16::from_be_bytes([*r1, *r0]),
                                ))
                            }
                            [24, 0, name @ ..] => {
                                s.term = Some(String::from_utf8_lossy(name).to_string())
                            }
                            _ => {}
                        }
                    }
                    0
                }
                (4, _) => {
                    self.sb.push(b);
                    3
                }
                _ => 0,
            };
        }
        out
    }
}

// ─────────────────────────────── Serie ───────────────────────────────

/// Atiende la CLI sobre un flujo de bytes, como un equipo al otro lado de un cable de
/// consola: no saluda; muestra el prompt al recibir Enter.
pub async fn serve_console<S>(persona: Persona, stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut rd, mut wr) = tokio::io::split(stream);
    let mut device = Device::new(persona);
    let mut buf = [0u8; 1024];
    loop {
        let n = match rd.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let fed = device.feed(&buf[..n]);
        if wr.write_all(fed.out.as_bytes()).await.is_err() {
            return;
        }
        let _ = wr.flush().await;
        if fed.close {
            // En una consola "salir" solo vuelve al login: se muestra de nuevo el prompt.
            device = Device::new(persona);
            let _ = wr.write_all(device.prompt().as_bytes()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_handles_every_enter_style() {
        let mut d = Device::new(Persona::Cisco);
        let fed = d.feed(b"enable\r\n");
        assert!(fed.out.ends_with("LAB-RT01#"), "{}", fed.out);
        assert_eq!(fed.out.matches("LAB-RT01").count(), 1, "\\r\\n = un Enter");
        let fed = d.feed(b"conf t\r\0");
        assert!(fed.out.ends_with("LAB-RT01(config)#"));
        let fed = d.feed(b"end\n");
        assert!(fed.out.ends_with("LAB-RT01#"));
    }

    #[test]
    fn every_persona_has_modes_and_errors() {
        for p in Persona::ALL {
            let mut d = Device::new(p);
            assert_eq!(Persona::parse(p.name()), Some(p));
            let user = d.prompt();
            let fed = d.feed(b"termx-bad\r");
            assert!(fed.out.contains("\r\n"), "{p:?}");
            let _ = user;
        }
    }
}
