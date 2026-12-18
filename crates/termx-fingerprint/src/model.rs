//! Tipos del dominio del motor de fingerprinting.

use serde::{Deserialize, Serialize};

/// Fabricante / plataforma detectada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Vendor {
    #[default]
    Unknown,
    Linux,
    Cisco,
    Huawei,
    /// HPE Comware (antiguo H3C/3Com). Sintaxis casi idéntica a Huawei VRP.
    HpComware,
    /// HPE Aruba (AOS-CX / ArubaOS-Switch). Sintaxis estilo Cisco.
    HpAruba,
    Juniper,
    Nokia,
    /// `"mikrotik"` (no `mikro_tik`): es el id que usan la UI y los perfiles.
    #[serde(rename = "mikrotik", alias = "mikro_tik")]
    MikroTik,
    Fortinet,
}

/// Sistema operativo de red concreto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NetOs {
    #[default]
    Unknown,
    Linux,
    /// Cisco IOS / IOS-XE / NX-OS comparten modelo de prompt; se afina luego con `show version`.
    CiscoIos,
    HuaweiVrp,
    Comware,
    ArubaOs,
    Junos,
    SrosClassic,
    SrosMdCli,
    RouterOs,
    FortiOs,
}

/// Modo de ejecución actual de la CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExecMode {
    #[default]
    Unknown,
    /// Cisco `>`, Huawei `<x>`, Junos `>` (operacional), shell Linux `$`.
    User,
    /// Cisco `#`, shell Linux `#` (root).
    Privileged,
    /// Cisco `(config)#`, Huawei `[x]`, Junos `#` (configure), FortiOS `(xxx) #`.
    Config,
}

/// Capa del motor que aportó la evidencia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// Capa 1: banner SSH (`SSH-2.0-...`).
    Handshake,
    /// Capa 2: prompt activo / MOTD.
    Prompt,
    /// Capa 3: mensajes de error de sintaxis.
    ErrorHeuristic,
    /// Capa 4: metadatos configurados en la sesión.
    Manual,
}

/// Resultado consolidado que se publica hacia la UI y hacia el adaptador de IA.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Fingerprint {
    pub vendor: Vendor,
    pub os: NetOs,
    pub mode: ExecMode,
    /// Hostname extraído del prompt, si se pudo.
    pub hostname: Option<String>,
    /// 0.0 – 1.0
    pub confidence: f32,
    /// Capa que decidió el fabricante.
    pub vendor_source: Option<Layer>,
}

/// Metadatos que el usuario puede fijar en la sesión (Capa 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ManualHint {
    pub vendor: Vendor,
    pub os: NetOs,
    /// Si es `true`, la etiqueta manual gana siempre (prompts engañosos, jump hosts, etc.).
    pub force: bool,
}

#[cfg(test)]
mod serde_ids {
    use super::Vendor;

    #[test]
    fn vendor_ids_match_the_ui() {
        let ids: Vec<String> = [
            Vendor::Linux,
            Vendor::Cisco,
            Vendor::Huawei,
            Vendor::HpComware,
            Vendor::HpAruba,
            Vendor::Juniper,
            Vendor::Nokia,
            Vendor::MikroTik,
            Vendor::Fortinet,
        ]
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect();
        assert_eq!(
            ids.join(","),
            r#""linux","cisco","huawei","hp_comware","hp_aruba","juniper","nokia","mikrotik","fortinet""#
        );
        let old: Vendor = serde_json::from_str(r#""mikro_tik""#).unwrap();
        assert_eq!(old, Vendor::MikroTik);
    }
}
