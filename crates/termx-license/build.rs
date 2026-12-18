//! Llaves públicas de licencias y fecha de la compilación, fijadas al compilar.
//!
//! * `TERMX_LICENSE_PUBKEYS`: llaves públicas Ed25519 (base64, 32 bytes) separadas por comas.
//!   Sin ella se usa la llave de DESARROLLO, cuya privada está en el repositorio: las licencias
//!   firmadas con ella solo valen en compilaciones de desarrollo. El flujo de publicación
//!   (`release.yml`) se niega a compilar sin la llave de producción.
//! * `TERMX_BUILD_DATE`: segundos Unix de la publicación (para «actualizaciones hasta»).

fn main() {
    println!("cargo:rerun-if-env-changed=TERMX_LICENSE_PUBKEYS");
    println!("cargo:rerun-if-env-changed=TERMX_BUILD_DATE");
}
