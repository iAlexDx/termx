//! Modelos que TermX sabe descargar para el motor integrado.
//!
//! Solo modelos con licencia que permite uso comercial y redistribución (Apache-2.0 o MIT),
//! en GGUF publicado por la organización de llama.cpp (`ggml-org`) en Hugging Face. Cada
//! entrada fija tamaño y SHA-256: un archivo que no coincide se descarta. El flujo de CI
//! `ai-catalog` compara estas sumas con las que publica Hugging Face.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    /// Identificador estable que guarda `ai.json`.
    pub id: &'static str,
    /// Nombre para mostrar.
    pub name: &'static str,
    /// Nombre del archivo en la carpeta de modelos.
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub license: &'static str,
    /// Memoria RAM aproximada que necesita en marcha (GB), para orientar al usuario.
    pub ram_gb: u8,
    /// El que se propone por defecto.
    pub recommended: bool,
}

pub const CATALOG: &[CatalogModel] = &[
    CatalogModel {
        id: "qwen3-4b-q4",
        name: "Qwen3 4B",
        file: "Qwen3-4B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf",
        sha256: "ab27b9bfa375a178d6cba48f3ad892b94b7739659dcc7aae8058ce0ffed6b328",
        size: 2_497_280_640,
        license: "Apache-2.0",
        ram_gb: 4,
        recommended: true,
    },
    CatalogModel {
        id: "qwen3-1.7b-q4",
        name: "Qwen3 1.7B",
        file: "Qwen3-1.7B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
        sha256: "d2387ca2dbfee2ffabce7120d3770dadca0b293052bc2f0e138fdc940d9bc7b5",
        size: 1_282_439_264,
        license: "Apache-2.0",
        ram_gb: 2,
        recommended: false,
    },
];

pub fn find(id: &str) -> Option<&'static CatalogModel> {
    CATALOG.iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        assert_eq!(CATALOG.iter().filter(|m| m.recommended).count(), 1);
        for m in CATALOG {
            assert!(m.url.starts_with("https://huggingface.co/ggml-org/"));
            assert!(m.url.ends_with(m.file), "{}", m.id);
            assert!(m.file.ends_with(".gguf"));
            assert_eq!(m.sha256.len(), 64);
            assert!(m.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(matches!(m.license, "Apache-2.0" | "MIT"));
            assert_eq!(find(m.id), Some(m));
        }
    }
}
