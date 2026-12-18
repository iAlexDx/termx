use serde::{Deserialize, Serialize};

use crate::safety::Risk;

/// Contexto que el Motor de Fingerprinting entrega al copiloto.
/// Se construye **bajo demanda** (cuando el usuario pregunta), nunca en segundo plano.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceContext {
    pub vendor: String,
    pub os: String,
    pub mode: String,
    pub hostname: Option<String>,
    /// Últimas líneas de consola, en texto plano y ya sanitizadas.
    pub recent_output: Vec<String>,
}

/// Lo que el usuario pide al copiloto.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CopilotTask {
    /// "muestra las interfaces caídas" → comandos exactos del fabricante.
    Translate { request: String },
    /// Explica el último error visible en la consola.
    ExplainError,
}

/// Sugerencia lista para "Insertar en terminal" (sin auto-ejecución).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suggestion {
    pub commands: Vec<String>,
    pub explanation: String,
    /// Calculado localmente con reglas, no por el modelo.
    pub risk: Risk,
}

impl DeviceContext {
    pub(crate) fn system_prompt(&self) -> String {
        format!(
            "Eres el copiloto de CLI de TermX para ingenieros de redes.\n\
             Equipo actual: fabricante={vendor}, sistema={os}, modo={mode}, hostname={host}.\n\
             Reglas:\n\
             1. Usa SOLO la sintaxis exacta de {vendor} {os}. Nunca mezcles fabricantes.\n\
             2. Si el modo actual no permite el comando, incluye primero los comandos para cambiar de modo.\n\
             3. No inventes parámetros; si falta un dato usa <PLACEHOLDER>.\n\
             4. Responde únicamente con JSON: {{\"commands\": [\"...\"], \"explanation\": \"...\"}}. \
             La explicación en español, breve.",
            vendor = self.vendor,
            os = self.os,
            mode = self.mode,
            host = self.hostname.as_deref().unwrap_or("desconocido"),
        )
    }

    pub(crate) fn user_prompt(&self, task: &CopilotTask) -> String {
        let console = self.recent_output.join("\n");
        match task {
            CopilotTask::Translate { request } => {
                format!("Últimas líneas de la consola:\n```\n{console}\n```\nPetición: {request}")
            }
            CopilotTask::ExplainError => format!(
                "Últimas líneas de la consola:\n```\n{console}\n```\n\
                 Explica el último error y propone el comando corregido."
            ),
        }
    }
}

/// Interpreta la respuesta del modelo: JSON estricto o, como respaldo, un bloque de código.
pub(crate) fn parse_model_output(raw: &str) -> Result<(Vec<String>, String), String> {
    #[derive(Deserialize)]
    struct Out {
        #[serde(default)]
        commands: Vec<String>,
        #[serde(default)]
        explanation: String,
    }
    let trimmed = raw.trim();
    let json_slice = match (trimmed.find('{'), trimmed.rfind('}')) {
        (Some(a), Some(b)) if b > a => &trimmed[a..=b],
        _ => "",
    };
    if let Ok(out) = serde_json::from_str::<Out>(json_slice) {
        return Ok((out.commands, out.explanation));
    }
    if let Some(start) = trimmed.find("```") {
        let body = &trimmed[start + 3..];
        let body = body.split_once('\n').map_or(body, |(_, rest)| rest);
        let end = body.find("```").unwrap_or(body.len());
        let commands: Vec<String> = body[..end]
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
        if !commands.is_empty() {
            return Ok((commands, trimmed[..start].trim().to_string()));
        }
    }
    Err(trimmed.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_code_fence() {
        let (c, e) = parse_model_output(
            "```json\n{\"commands\":[\"display interface brief\"],\"explanation\":\"x\"}\n```",
        )
        .unwrap();
        assert_eq!(c, vec!["display interface brief"]);
        assert_eq!(e, "x");
        let (c, _) = parse_model_output("Usa esto:\n```\nshow ip int brief\n```").unwrap();
        assert_eq!(c, vec!["show ip int brief"]);
    }
}
