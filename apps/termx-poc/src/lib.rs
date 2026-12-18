//! Biblioteca de la PoC. El actor de fingerprinting vive en `termx-session` y el
//! simulador de equipos en `termx-testkit`; aquí solo queda el puente hacia la IA.

pub use termx_testkit as fake_device;

pub mod pipeline {
    pub use termx_session::fingerprint::*;

    /// Puente entre el mundo del fingerprinting y el DTO del módulo de IA.
    /// Vive en la app, no en ninguno de los dos crates: así permanecen desacoplados.
    #[cfg(feature = "ai")]
    pub fn to_ai_context(s: &SessionSnapshot) -> termx_ai::DeviceContext {
        let fp = &s.fingerprint;
        let name = |v: &dyn std::fmt::Debug| format!("{v:?}");
        termx_ai::DeviceContext {
            vendor: name(&fp.vendor),
            os: name(&fp.os),
            mode: name(&fp.mode),
            hostname: fp.hostname.clone(),
            recent_output: s.recent_lines.clone(),
            ..termx_ai::DeviceContext::default()
        }
    }
}
