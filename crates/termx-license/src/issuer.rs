//! Emisión de licencias. Solo con el feature `issuer`: la app de escritorio no lo activa.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::LicenseData;

/// Semilla de la llave de DESARROLLO. No es un secreto: su llave pública solo la aceptan las
/// compilaciones sin `TERMX_LICENSE_PUBKEYS` (desarrollo, pruebas E2E).
pub const DEV_SEED: [u8; 32] = [
    0x95, 0xc0, 0x43, 0x21, 0x1d, 0xf6, 0xd0, 0xc6, 0x89, 0xaf, 0xcb, 0x48, 0x72, 0x2f, 0xf7, 0xa5,
    0x50, 0xb6, 0x71, 0xd5, 0x35, 0x9e, 0x37, 0x1f, 0x30, 0x77, 0xc9, 0x8b, 0xef, 0x71, 0xf7, 0x37,
];

/// Firma una licencia con la semilla del emisor.
pub fn issue(seed: &[u8; 32], data: &LicenseData) -> String {
    crate::sign_with(seed, data)
}

/// Lee una semilla en base64 (formato de `termx-license keygen`).
pub fn parse_seed(text: &str) -> Option<[u8; 32]> {
    STANDARD.decode(text.trim()).ok()?.try_into().ok()
}

pub fn encode_seed(seed: &[u8; 32]) -> String {
    STANDARD.encode(seed)
}
