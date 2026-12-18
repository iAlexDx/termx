//! Error de los comandos IPC: un código estable para que la UI reaccione
//! (pedir la contraseña maestra, pedir el password…) y un mensaje para mostrar.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CmdError {
    pub code: &'static str,
    pub message: String,
}

impl CmdError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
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
            E::ParentNotFolder | E::Cycle | E::EmptyName => "invalid",
            _ => "profiles",
        };
        Self::new(code, e.to_string())
    }
}

impl From<termx_ssh::SshError> for CmdError {
    fn from(e: termx_ssh::SshError) -> Self {
        use termx_ssh::SshError as E;
        let code = match e {
            E::AuthRejected => "authRejected",
            E::HostKeyRejected(_) | E::HostKeyMismatch(_) => "hostKeyRejected",
            E::Key(_) => "badKey",
            _ => "ssh",
        };
        Self::new(code, e.to_string())
    }
}

impl From<std::io::Error> for CmdError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e.to_string())
    }
}
