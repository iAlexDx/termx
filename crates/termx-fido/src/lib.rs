//! # termx-fido
//!
//! Firma con llaves físicas FIDO2 para las llaves SSH `ed25519-sk` y `ecdsa-sk`. Implementa
//! [`SecurityKey`] de `termx-ssh`:
//!
//! * **Linux y macOS**: habla CTAP2 por USB directamente con la llave.
//! * **Windows**: usa la API WebAuthn del sistema. Windows no deja que un programa sin
//!   permisos de administrador abra la llave por USB, y él mismo pide el PIN y el toque.
//!
//! Todas las llamadas bloquean hasta que se toca la llave.

#[cfg(not(windows))]
mod usb;
#[cfg(windows)]
mod webauthn;

use termx_ssh::{SecurityKey, SecurityKeyError, SecurityKeyRequest, SecurityKeySignature};

/// Las llaves físicas conectadas a este equipo.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSecurityKey;

impl SecurityKey for SystemSecurityKey {
    fn sign(&self, request: &SecurityKeyRequest) -> Result<SecurityKeySignature, SecurityKeyError> {
        #[cfg(not(windows))]
        return usb::sign(request);
        #[cfg(windows)]
        return webauthn::sign(request);
    }

    fn asks_pin_itself(&self) -> bool {
        cfg!(windows)
    }
}

/// `authenticatorData` de FIDO2: hash de la aplicación (32), flags (1), contador (4)…
fn parse_auth_data(data: &[u8]) -> Option<(u8, u32)> {
    let flags = *data.get(32)?;
    let counter = data.get(33..37)?.try_into().ok()?;
    Some((flags, u32::from_be_bytes(counter)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_data_gives_flags_and_counter() {
        let mut data = vec![7u8; 32];
        data.extend([0x05, 0, 0, 1, 2]);
        assert_eq!(parse_auth_data(&data), Some((0x05, 258)));
        assert_eq!(parse_auth_data(&data[..36]), None);
    }

    /// En CI no hay llaves conectadas: debe decirlo, no colgarse ni entrar en pánico.
    #[cfg(not(windows))]
    #[test]
    fn without_device_reports_it() {
        if !ctap_hid_fido2::get_fidokey_devices().is_empty() {
            return;
        }
        let request = SecurityKeyRequest {
            application: "ssh:".into(),
            key_handle: vec![1; 32],
            message: b"hola".to_vec(),
            pin: None,
            verify_user: false,
        };
        assert_eq!(
            SystemSecurityKey.sign(&request),
            Err(SecurityKeyError::NoDevice)
        );
    }
}
