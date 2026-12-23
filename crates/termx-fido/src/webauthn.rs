//! API WebAuthn de Windows (`webauthn.dll`, Windows 10 1903 o posterior).
//!
//! La biblioteca se carga al usarla: enlazarla haría que TermX no arrancara en un Windows que
//! no la trae.

use termx_ssh::{SecurityKeyError, SecurityKeyRequest, SecurityKeySignature};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND};
use windows::Win32::Networking::WindowsWebServices::{
    WEBAUTHN_ASSERTION, WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS, WEBAUTHN_CLIENT_DATA,
    WEBAUTHN_CREDENTIAL_EX, WEBAUTHN_CREDENTIAL_LIST,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{HRESULT, HSTRING, PCWSTR, s, w};

type GetAssertion = unsafe extern "system" fn(
    HWND,
    PCWSTR,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    *mut *mut WEBAUTHN_ASSERTION,
) -> HRESULT;
type FreeAssertion = unsafe extern "system" fn(*const WEBAUTHN_ASSERTION);

const TIMEOUT_MS: u32 = 60_000;
/// Versiones de las estructuras: la 4 de las opciones es la primera con lista de credenciales.
const OPTIONS_VERSION: u32 = 4;
const UV_REQUIRED: u32 = 1;
const UV_DISCOURAGED: u32 = 3;

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: el módulo lo cargó `LoadLibraryExW` y no queda ninguna función suya en uso.
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

pub fn sign(request: &SecurityKeyRequest) -> Result<SecurityKeySignature, SecurityKeyError> {
    let missing = |_| {
        SecurityKeyError::Other("este Windows no admite llaves físicas (hace falta 1903)".into())
    };
    // SAFETY: carga una DLL del sistema, solo desde System32.
    let library = Library(
        unsafe { LoadLibraryExW(w!("webauthn.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(missing)?,
    );
    // SAFETY: los tipos son los que declara webauthn.h para esas funciones.
    let (get_assertion, free_assertion) = unsafe {
        let get = GetProcAddress(library.0, s!("WebAuthNAuthenticatorGetAssertion"));
        let free = GetProcAddress(library.0, s!("WebAuthNFreeAssertion"));
        match (get, free) {
            (Some(g), Some(f)) => (
                std::mem::transmute::<unsafe extern "system" fn() -> isize, GetAssertion>(g),
                std::mem::transmute::<unsafe extern "system" fn() -> isize, FreeAssertion>(f),
            ),
            _ => return Err(missing(windows::core::Error::empty())),
        }
    };

    let application = HSTRING::from(&request.application);
    let mut message = request.message.clone();
    let mut key_handle = request.key_handle.clone();
    let too_long = |_| SecurityKeyError::Other("mensaje demasiado largo".into());
    // Windows firma el SHA-256 de este bloque: para SSH es el mensaje tal cual.
    let client_data = WEBAUTHN_CLIENT_DATA {
        dwVersion: 1,
        cbClientDataJSON: message.len().try_into().map_err(too_long)?,
        pbClientDataJSON: message.as_mut_ptr(),
        pwszHashAlgId: w!("SHA-256"),
    };
    let mut credential = WEBAUTHN_CREDENTIAL_EX {
        dwVersion: 1,
        cbId: key_handle.len().try_into().map_err(too_long)?,
        pbId: key_handle.as_mut_ptr(),
        pwszCredentialType: w!("public-key"),
        dwTransports: 0,
    };
    let mut credentials: [*mut WEBAUTHN_CREDENTIAL_EX; 1] = [&mut credential];
    let mut allowed = WEBAUTHN_CREDENTIAL_LIST {
        cCredentials: 1,
        ppCredentials: credentials.as_mut_ptr(),
    };
    let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: OPTIONS_VERSION,
        dwTimeoutMilliseconds: TIMEOUT_MS,
        dwUserVerificationRequirement: if request.verify_user {
            UV_REQUIRED
        } else {
            UV_DISCOURAGED
        },
        pAllowCredentialList: &mut allowed,
        ..Default::default()
    };

    let mut assertion: *mut WEBAUTHN_ASSERTION = std::ptr::null_mut();
    // SAFETY: todos los punteros apuntan a datos que viven hasta el final de la función.
    let status = unsafe {
        get_assertion(
            GetForegroundWindow(),
            PCWSTR(application.as_ptr()),
            &client_data,
            &options,
            &mut assertion,
        )
    };
    if status.is_err() || assertion.is_null() {
        return Err(classify(status));
    }
    // SAFETY: con estado correcto, Windows entrega una estructura válida con esos tamaños, que
    // se copia antes de liberarla.
    let (auth_data, signature) = unsafe {
        let a = &*assertion;
        let copy = |ptr: *mut u8, len: u32| {
            if ptr.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(ptr, len as usize).to_vec()
            }
        };
        let out = (
            copy(a.pbAuthenticatorData, a.cbAuthenticatorData),
            copy(a.pbSignature, a.cbSignature),
        );
        free_assertion(assertion);
        out
    };
    let (flags, counter) = crate::parse_auth_data(&auth_data)
        .ok_or_else(|| SecurityKeyError::Other("respuesta ilegible".into()))?;
    Ok(SecurityKeySignature {
        flags,
        counter,
        signature,
    })
}

fn classify(status: HRESULT) -> SecurityKeyError {
    const CANCELLED: u32 = 0x8007_04C7; // HRESULT_FROM_WIN32(ERROR_CANCELLED)
    const NTE_USER_CANCELLED: u32 = 0x8009_0036;
    const NTE_NOT_FOUND: u32 = 0x8009_0011;
    const TIMEOUT: u32 = 0x8007_05B4; // HRESULT_FROM_WIN32(ERROR_TIMEOUT)
    match status.0 as u32 {
        CANCELLED | NTE_USER_CANCELLED => SecurityKeyError::Cancelled,
        NTE_NOT_FOUND => SecurityKeyError::WrongDevice,
        TIMEOUT => SecurityKeyError::Timeout,
        code => SecurityKeyError::Other(format!("Windows devolvió 0x{code:08X}")),
    }
}
