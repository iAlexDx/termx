//! Error de los comandos IPC: un código estable para que la UI reaccione
//! (pedir la contraseña maestra, pedir el password…) y un mensaje para mostrar.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CmdError {
    pub code: &'static str,
    pub message: String,
    /// Bastión en el que falló, si el error ocurrió en un salto (ProxyJump).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hop: Option<String>,
}

impl CmdError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hop: None,
        }
    }
    pub fn with_hop(mut self, hop: impl Into<String>) -> Self {
        self.hop.get_or_insert_with(|| hop.into());
        self
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }
    pub fn vault_locked() -> Self {
        Self::new("vaultLocked", "la bóveda está bloqueada")
    }
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<termx_vault::VaultError> for CmdError {
    fn from(e: termx_vault::VaultError) -> Self {
        use termx_vault::VaultError as E;
        let code = match e {
            E::WrongPassword => "wrongPassword",
            E::AlreadyExists(_) => "vaultExists",
            E::NotFound(_) => "vaultMissing",
            E::NoSuchCredential(_) => "credentialMissing",
            E::EmptyPassword => "invalid",
            E::NotAnExport => "notAnExport",
            _ => "vault",
        };
        Self::new(code, e.to_string())
    }
}

impl From<termx_profiles::ProfileError> for CmdError {
    fn from(e: termx_profiles::ProfileError) -> Self {
        use termx_profiles::ProfileError as E;
        let code = match e {
            E::NotFound(_) => "notFound",
            E::MissingHost => "missingHost",
            E::MissingSerialPort => "missingSerialPort",
            E::JumpMissing(_) => "jumpMissing",
            E::JumpCycle(_) => "jumpCycle",
            E::JumpNotSsh(_) => "jumpNotSsh",
            E::JumpTooDeep => "jumpTooDeep",
            E::InvalidTunnel(_) => "invalidTunnel",
            E::InvalidProxy => "invalidProxy",
            E::ParentNotFolder | E::Cycle | E::EmptyName => "invalid",
            _ => "profiles",
        };
        Self::new(code, e.to_string())
    }
}

impl From<termx_ssh::SshError> for CmdError {
    fn from(e: termx_ssh::SshError) -> Self {
        use termx_ssh::SecurityKeyError as K;
        use termx_ssh::SshError as E;
        // El código sale del error de fondo; el salto, del primer envoltorio.
        let code = match e.root() {
            E::AuthRejected => "authRejected",
            E::HostKeyRejected(_) | E::HostKeyMismatch(_) => "hostKeyRejected",
            E::Key(_) => "badKey",
            E::Forward(_) => "tunnel",
            E::AuthCancelled => "authCancelled",
            E::MoreAuthRequired(_) => "moreAuth",
            E::AgentUnavailable(_) => "agentUnavailable",
            E::AgentEmpty => "agentEmpty",
            E::AgentTooManyKeys(_) => "agentTooManyKeys",
            E::BadCertificate(_) => "badCertificate",
            E::CertificateExpired => "certificateExpired",
            E::SecurityKey(k) => match k {
                K::NoDevice => "skNoDevice",
                K::WrongDevice => "skWrongDevice",
                K::Timeout => "skTimeout",
                K::PinRequired | K::PinInvalid => "skPin",
                K::PinBlocked => "skPinBlocked",
                K::Cancelled => "authCancelled",
                K::Other(_) => "securityKey",
            },
            E::Proxy(termx_ssh::ProxyError::Auth(_)) => "proxyAuth",
            E::Proxy(_) => "proxy",
            _ => "ssh",
        };
        let hop = match &e {
            E::Jump { hop, .. } => Some(hop.clone()),
            _ => None,
        };
        let message = match &e {
            E::Jump { source, .. } => source.root().to_string(),
            other => other.to_string(),
        };
        Self { code, message, hop }
    }
}

impl From<termx_session::SessionError> for CmdError {
    fn from(e: termx_session::SessionError) -> Self {
        use termx_session::SessionError as E;
        match e {
            E::Ssh(e) => e.into(),
            E::Telnet(e) => Self::new("telnet", e.to_string()),
            E::Serial(e) => Self::new("serial", e.to_string()),
            E::Local(e) => Self::new("localShell", e.to_string()),
        }
    }
}

impl From<termx_sftp::SftpError> for CmdError {
    fn from(e: termx_sftp::SftpError) -> Self {
        use termx_sftp::SftpError as E;
        let code = match &e {
            E::NotFound(_) => "sftpNotFound",
            E::PermissionDenied(_) => "permissionDenied",
            E::Exists(_) => "exists",
            E::Cancelled => "cancelled",
            E::Unavailable(_) => "sftpUnavailable",
            _ => "sftp",
        };
        Self::new(code, e.to_string())
    }
}

impl From<std::io::Error> for CmdError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e.to_string())
    }
}
