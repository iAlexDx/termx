//! Configuración persistente del resaltado (`highlight.json`): interruptor general,
//! reglas de serie apagadas y reglas propias del usuario.

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use termx_fingerprint::Vendor;

use crate::rules::{Color, PatternError, Rule, RuleSet, builtin_rules, validate_pattern};

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightConfig {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Ids de reglas de serie apagadas.
    #[serde(default)]
    pub disabled: Vec<String>,
    /// Reglas del usuario, en orden de prioridad. Van **antes** que las de serie.
    #[serde(default)]
    pub custom: Vec<Rule>,
}

fn version() -> u32 {
    VERSION
}

fn yes() -> bool {
    true
}

impl Default for HighlightConfig {
    fn default() -> Self {
        Self {
            version: VERSION,
            enabled: true,
            disabled: Vec::new(),
            custom: Vec::new(),
        }
    }
}

/// Lo que la UI pinta en la lista de reglas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    #[serde(flatten)]
    pub rule: Rule,
    pub builtin: bool,
    pub enabled: bool,
}

/// Datos editables de una regla del usuario.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomRuleInput {
    pub name: String,
    pub pattern: String,
    pub color: Color,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub ignore_case: bool,
    #[serde(default)]
    pub vendors: Vec<Vendor>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("falta el nombre de la regla")]
    EmptyName,
    #[error(transparent)]
    Pattern(#[from] PatternError),
    #[error("la regla no existe")]
    NotFound,
    #[error("las reglas de serie no se pueden editar ni borrar, solo apagar")]
    Builtin,
    #[error("E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("highlight.json dañado: {0}")]
    Json(#[from] serde_json::Error),
}

impl HighlightConfig {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Escribe en un temporal y lo renombra: un corte nunca deja el archivo a medias.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Todas las reglas, propias primero, con su estado.
    pub fn view(&self) -> Vec<RuleView> {
        let custom = self.custom.iter().map(|r| RuleView {
            rule: r.clone(),
            builtin: false,
            enabled: !self.disabled.contains(&r.id),
        });
        let builtin = builtin_rules().into_iter().map(|r| RuleView {
            enabled: !self.disabled.contains(&r.id),
            rule: r,
            builtin: true,
        });
        custom.chain(builtin).collect()
    }

    /// Reglas activas, listas para el resaltador (vacío si el interruptor está apagado).
    pub fn rule_set(&self) -> RuleSet {
        if !self.enabled {
            return RuleSet::empty();
        }
        RuleSet::new(
            self.view()
                .into_iter()
                .filter(|v| v.enabled)
                .map(|v| v.rule)
                .collect(),
        )
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), ConfigError> {
        let known =
            self.custom.iter().any(|r| r.id == id) || builtin_rules().iter().any(|r| r.id == id);
        if !known {
            return Err(ConfigError::NotFound);
        }
        self.disabled.retain(|d| d != id);
        if !enabled {
            self.disabled.push(id.to_string());
        }
        Ok(())
    }

    fn check(input: &CustomRuleInput) -> Result<String, ConfigError> {
        let name = input.name.trim();
        if name.is_empty() {
            return Err(ConfigError::EmptyName);
        }
        validate_pattern(&input.pattern, input.ignore_case)?;
        Ok(name.to_string())
    }

    /// Crea (`id` = `None`) o actualiza una regla propia. Devuelve su id.
    pub fn save_custom(
        &mut self,
        id: Option<&str>,
        input: CustomRuleInput,
    ) -> Result<String, ConfigError> {
        let name = Self::check(&input)?;
        let make = |id: String| Rule {
            id,
            name: name.clone(),
            pattern: input.pattern.clone(),
            color: input.color,
            bold: input.bold,
            ignore_case: input.ignore_case,
            vendors: input.vendors.clone(),
        };
        match id {
            Some(id) if id.starts_with("builtin.") => Err(ConfigError::Builtin),
            Some(id) => {
                let slot = self
                    .custom
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or(ConfigError::NotFound)?;
                *slot = make(id.to_string());
                Ok(id.to_string())
            }
            None => {
                let id = new_id();
                self.custom.push(make(id.clone()));
                Ok(id)
            }
        }
    }

    pub fn remove_custom(&mut self, id: &str) -> Result<(), ConfigError> {
        if id.starts_with("builtin.") {
            return Err(ConfigError::Builtin);
        }
        let before = self.custom.len();
        self.custom.retain(|r| r.id != id);
        self.disabled.retain(|d| d != id);
        if self.custom.len() == before {
            return Err(ConfigError::NotFound);
        }
        Ok(())
    }
}

fn new_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("el sistema no ofrece aleatoriedad");
    b.iter().map(|x| format!("{x:02x}")).collect()
}
