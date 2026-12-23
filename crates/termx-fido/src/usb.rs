//! CTAP2 por USB (Linux y macOS).

use ctap_hid_fido2::fidokey::GetAssertionArgsBuilder;
use ctap_hid_fido2::{FidoKeyHid, FidoKeyHidFactory, LibCfg};
use termx_ssh::{SecurityKeyError, SecurityKeyRequest, SecurityKeySignature};

pub fn sign(request: &SecurityKeyRequest) -> Result<SecurityKeySignature, SecurityKeyError> {
    let device = pick_device(request)?;
    // La biblioteca resume el mensaje con SHA-256, que es justo lo que firma OpenSSH.
    let args = GetAssertionArgsBuilder::new(&request.application, &request.message)
        .credential_id(&request.key_handle);
    let args = match &request.pin {
        Some(pin) => args.pin(pin),
        None => args.without_pin_and_uv(),
    };
    let assertion = device
        .get_assertion_with_args(&args.build())
        .map_err(|e| classify(&e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| SecurityKeyError::Other("respuesta vacía".into()))?;
    let (flags, counter) = crate::parse_auth_data(&assertion.auth_data)
        .ok_or_else(|| SecurityKeyError::Other("respuesta ilegible".into()))?;
    Ok(SecurityKeySignature {
        flags,
        counter,
        signature: assertion.signature,
    })
}

/// Con varias llaves conectadas, la que reconoce la credencial (se pregunta sin pedir toque).
fn pick_device(request: &SecurityKeyRequest) -> Result<FidoKeyHid, SecurityKeyError> {
    let mut cfg = LibCfg::init();
    cfg.enable_keep_alive_msg = false;
    let found = ctap_hid_fido2::get_fidokey_devices();
    if found.is_empty() {
        return Err(SecurityKeyError::NoDevice);
    }
    let mut last_error = None;
    let mut devices = Vec::new();
    for info in found {
        match FidoKeyHidFactory::create_by_params(&[info.param], &cfg) {
            Ok(d) => devices.push(d),
            Err(e) => last_error = Some(SecurityKeyError::Other(e.to_string())),
        }
    }
    if devices.len() > 1 {
        let probe = || {
            GetAssertionArgsBuilder::new(&request.application, &request.message)
                .credential_id(&request.key_handle)
                .without_pin_and_uv()
                .without_up()
                .build()
        };
        let owner = devices
            .iter()
            .position(|d| d.get_assertion_with_args(&probe()).is_ok());
        match owner {
            Some(i) => return Ok(devices.swap_remove(i)),
            // Las creadas con `verify-required` no se dejan ver sin PIN: no se puede saber cuál es.
            None if request.verify_user => {
                return Err(SecurityKeyError::Other(
                    "hay varias llaves conectadas; deja solo la de esta credencial".into(),
                ));
            }
            None => return Err(SecurityKeyError::WrongDevice),
        }
    }
    devices
        .pop()
        .ok_or_else(|| last_error.unwrap_or(SecurityKeyError::NoDevice))
}

/// La biblioteca entrega el estado CTAP2 como texto (`0x2E CTAP2_ERR_NO_CREDENTIALS …`).
fn classify(error: &str) -> SecurityKeyError {
    const CODES: [(&str, SecurityKeyError); 11] = [
        ("CTAP2_ERR_NO_CREDENTIALS", SecurityKeyError::WrongDevice),
        (
            "CTAP2_ERR_INVALID_CREDENTIAL",
            SecurityKeyError::WrongDevice,
        ),
        ("CTAP2_ERR_USER_ACTION_TIMEOUT", SecurityKeyError::Timeout),
        ("CTAP2_ERR_ACTION_TIMEOUT", SecurityKeyError::Timeout),
        ("CTAP2_ERR_OPERATION_DENIED", SecurityKeyError::Cancelled),
        ("CTAP2_ERR_KEEPALIVE_CANCEL", SecurityKeyError::Cancelled),
        ("CTAP2_ERR_PIN_REQUIRED", SecurityKeyError::PinRequired),
        ("CTAP2_ERR_PUAT_REQUIRED", SecurityKeyError::PinRequired),
        ("CTAP2_ERR_PIN_INVALID", SecurityKeyError::PinInvalid),
        ("CTAP2_ERR_PIN_AUTH_BLOCKED", SecurityKeyError::PinBlocked),
        ("CTAP2_ERR_PIN_BLOCKED", SecurityKeyError::PinBlocked),
    ];
    CODES
        .into_iter()
        .find(|(code, _)| error.contains(code))
        .map(|(_, e)| e)
        .unwrap_or_else(|| SecurityKeyError::Other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctap_status_becomes_a_clear_error() {
        assert_eq!(
            classify("0x2E CTAP2_ERR_NO_CREDENTIALS   No valid credentials provided."),
            SecurityKeyError::WrongDevice
        );
        assert_eq!(
            classify("0x31 CTAP2_ERR_PIN_INVALID  PIN Invalid."),
            SecurityKeyError::PinInvalid
        );
        assert!(matches!(
            classify("write error"),
            SecurityKeyError::Other(_)
        ));
    }
}
