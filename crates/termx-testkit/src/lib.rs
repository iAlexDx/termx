//! Simulador mínimo de equipos de red sobre SSH (servidor `russh`).
//! Sirve para desarrollar y probar el motor de fingerprinting sin hardware real.
//! Acepta cualquier usuario/contraseña. Solo escucha en loopback.

use std::sync::Arc;

use russh::server::{Auth, Msg, Server as _, Session};
use russh::{Channel, ChannelId, SshId};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persona {
    Cisco,
    Huawei,
    Comware,
    Juniper,
    MikroTik,
    Linux,
}

impl Persona {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "cisco" => Self::Cisco,
            "huawei" => Self::Huawei,
            "comware" | "h3c" => Self::Comware,
            "juniper" | "junos" => Self::Juniper,
            "mikrotik" => Self::MikroTik,
            "linux" => Self::Linux,
            _ => return None,
        })
    }

    fn banner(self) -> &'static str {
        match self {
            Self::Cisco => "SSH-2.0-Cisco-1.25",
            Self::Huawei => "SSH-2.0-HUAWEI-1.5",
            Self::Comware => "SSH-2.0-Comware-7.1.064",
            Self::Juniper | Self::Linux => "SSH-2.0-OpenSSH_9.6",
            Self::MikroTik => "SSH-2.0-ROSSSH",
        }
    }

    fn motd(self) -> &'static str {
        match self {
            Self::Huawei => "\r\nInfo: The max number of VTY users is 10.\r\n",
            Self::Juniper => "--- JUNOS 23.4R1.9 built 2024-01-01\r\n",
            Self::MikroTik => {
                "\r\n  MikroTik RouterOS 7.16 (c) 1999-2024       https://www.mikrotik.com/\r\n\r\n"
            }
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
}

impl Device {
    fn prompt(&self) -> String {
        let (p, l) = (self.persona, self.level);
        match (p, l) {
            (Persona::Cisco, 0) => "LAB-RT01>".into(),
            (Persona::Cisco, 1) => "LAB-RT01#".into(),
            (Persona::Cisco, _) => "LAB-RT01(config)#".into(),
            (Persona::Huawei, 0) => "<LAB-HW01>".into(),
            (Persona::Huawei, _) => "[LAB-HW01]".into(),
            (Persona::Comware, 0) => "<LAB-H3C01>".into(),
            (Persona::Comware, _) => "[LAB-H3C01]".into(),
            (Persona::Juniper, 0) => "netops@LAB-MX01> ".into(),
            (Persona::Juniper, _) => "[edit]\r\nnetops@LAB-MX01# ".into(),
            (Persona::MikroTik, _) => "[admin@LAB-MT01] > ".into(),
            (Persona::Linux, _) => "\x1b[01;32mops@lab-srv01\x1b[00m:\x1b[01;34m~\x1b[00m$ ".into(),
        }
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
        let p = self.persona;
        let next = match (p, cmd) {
            (_, "exit" | "quit" | "logout" | "/quit") if self.level == 0 => {
                return (String::new(), true);
            }
            (_, "exit" | "quit" | "end" | "return" | "/") => Some(self.level.saturating_sub(1)),
            (Persona::Cisco, "enable") => Some(1),
            (Persona::Cisco, "conf t" | "configure terminal") if self.level >= 1 => Some(2),
            (Persona::Huawei | Persona::Comware, "system-view") => Some(1),
            (Persona::Juniper, "configure" | "edit") => Some(1),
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
            Persona::Juniper => format!("{caret}unknown command.\r\n"),
            Persona::MikroTik => format!("bad command name {cmd} (line 1 column 1)\r\n"),
            Persona::Linux => format!("{cmd}: command not found\r\n"),
        };
        (err, false)
    }
}

#[derive(Clone)]
struct Server {
    persona: Persona,
}

impl russh::server::Server for Server {
    type Handler = Handler;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Handler {
        Handler {
            device: Device {
                persona: self.persona,
                level: 0,
                line: String::new(),
            },
        }
    }
}

pub struct Handler {
    device: Device,
}

impl russh::server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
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
        let mut out = String::new();
        for &b in data {
            match b {
                b'\r' | b'\n' => {
                    let cmd = std::mem::take(&mut self.device.line);
                    let (text, close) = self.device.run(&cmd);
                    out.push_str("\r\n");
                    out.push_str(&text);
                    if close {
                        session.data(channel, out.into_bytes())?;
                        session.exit_status_request(channel, 0)?;
                        session.eof(channel)?;
                        session.close(channel)?;
                        return Ok(());
                    }
                    out.push_str(&self.device.prompt());
                }
                0x7f | 0x08 => {
                    if self.device.line.pop().is_some() {
                        out.push_str("\x08 \x08");
                    }
                }
                b if b >= 0x20 => {
                    self.device.line.push(b as char);
                    out.push(b as char);
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            session.data(channel, out.into_bytes())?;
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
    let config = Arc::new(russh::server::Config {
        server_id: SshId::Standard(persona.banner().into()),
        keys: vec![host_key],
        auth_rejection_time: std::time::Duration::from_millis(0),
        auth_rejection_time_initial: Some(std::time::Duration::from_millis(0)),
        ..Default::default()
    });
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let mut server = Server { persona };
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    Ok(port)
}
