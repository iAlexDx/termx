//! Adaptadores concretos. Cada uno vive en su propio archivo y solo conoce HTTP + JSON.

mod ollama;
mod openai_compat;

pub use ollama::{OLLAMA_DEFAULT_URL, OllamaAdapter};
pub use openai_compat::{LLAMA_CPP_DEFAULT_URL, LM_STUDIO_DEFAULT_URL, OpenAiCompatAdapter};

use std::time::Duration;

use url::{Host, Url};

use crate::adapter::AiError;

/// Garantía de privacidad: solo se aceptan endpoints en loopback.
/// Un futuro proveedor remoto tendrá su propio constructor explícito con sanitización obligatoria.
pub(crate) fn ensure_local(base_url: &str) -> Result<Url, AiError> {
    let url = Url::parse(base_url)?;
    let local = match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if local {
        Ok(url)
    } else {
        Err(AiError::NonLocalEndpoint(base_url.to_string()))
    }
}

pub(crate) fn http_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(800))
        .timeout(timeout)
        .no_proxy() // nunca enrutar tráfico local por un proxy corporativo
        .build()
        .expect("cliente HTTP")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_is_allowed() {
        assert!(ensure_local("http://localhost:11434").is_ok());
        assert!(ensure_local("http://127.0.0.1:1234").is_ok());
        assert!(ensure_local("http://[::1]:8080").is_ok());
        assert!(ensure_local("http://192.168.1.10:11434").is_err());
        assert!(ensure_local("https://api.example.com").is_err());
    }
}
