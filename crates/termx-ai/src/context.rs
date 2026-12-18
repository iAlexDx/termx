use serde::{Deserialize, Serialize};

use crate::safety::{Risk, assess_risk};

/// Idioma en el que el modelo debe explicar (el de la interfaz).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Es,
    En,
}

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
    #[serde(default)]
    pub language: Language,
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
    /// Una línea por comando, sin caracteres de control: insertar uno nunca pulsa Enter.
    pub commands: Vec<String>,
    pub explanation: String,
    /// Riesgo del conjunto. Calculado localmente con reglas, no por el modelo.
    pub risk: Risk,
    /// Riesgo de cada comando (mismo orden que `commands`).
    #[serde(default)]
    pub risks: Vec<Risk>,
}

/// Máximo de comandos por sugerencia y de caracteres por comando.
const MAX_COMMANDS: usize = 20;
const MAX_COMMAND_CHARS: usize = 400;

impl Suggestion {
    /// Normaliza lo que devolvió el modelo y calcula el riesgo con reglas locales.
    pub fn from_model(commands: Vec<String>, explanation: String) -> Self {
        let commands: Vec<String> = commands
            .iter()
            .flat_map(|c| c.split(['\n', '\r']))
            .filter_map(insertable_line)
            .take(MAX_COMMANDS)
            .collect();
        let risks = commands.iter().map(|c| assess_risk(&[c])).collect();
        Self {
            risk: assess_risk(&commands),
            risks,
            commands,
            explanation: explanation.trim().to_string(),
        }
    }
}

/// Deja una línea lista para escribir en el terminal **sin ejecutarla**: quita saltos de
/// línea, secuencias de escape y cualquier otro carácter de control (un `\r` o un `\x03`
/// metidos por el modelo no deben llegar al equipo). `None` si no queda nada.
pub fn insertable_line(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // ESC [ ... letra  (CSI) o ESC + un carácter.
            '\u{1b}' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for n in chars.by_ref() {
                        if n.is_ascii_alphabetic() || n == '~' {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let line = out.trim();
    let line = line.strip_prefix("$ ").unwrap_or(line).trim();
    if line.is_empty() {
        return None;
    }
    Some(line.chars().take(MAX_COMMAND_CHARS).collect())
}

impl DeviceContext {
    pub(crate) fn system_prompt(&self) -> String {
        let host = self.hostname.as_deref().unwrap_or("?");
        match self.language {
            Language::Es => format!(
                "Eres el copiloto de CLI de TermX para ingenieros de redes.\n\
                 Equipo actual: fabricante={vendor}, sistema={os}, modo={mode}, hostname={host}.\n\
                 Reglas:\n\
                 1. Usa SOLO la sintaxis exacta de {vendor} {os}. Nunca mezcles fabricantes.\n\
                 2. Si el modo actual no permite el comando, incluye primero los comandos para cambiar de modo.\n\
                 3. No inventes parámetros; si falta un dato usa <PLACEHOLDER>.\n\
                 4. Un comando por elemento de la lista, sin prompt ni comentarios.\n\
                 5. Responde únicamente con JSON: {{\"commands\": [\"...\"], \"explanation\": \"...\"}}. \
                 La explicación en español, breve.",
                vendor = self.vendor,
                os = self.os,
                mode = self.mode,
            ),
            Language::En => format!(
                "You are TermX's CLI copilot for network engineers.\n\
                 Current device: vendor={vendor}, os={os}, mode={mode}, hostname={host}.\n\
                 Rules:\n\
                 1. Use ONLY the exact syntax of {vendor} {os}. Never mix vendors.\n\
                 2. If the current mode does not allow the command, first include the commands to change mode.\n\
                 3. Do not invent parameters; if something is missing use <PLACEHOLDER>.\n\
                 4. One command per list item, no prompt and no comments.\n\
                 5. Reply only with JSON: {{\"commands\": [\"...\"], \"explanation\": \"...\"}}. \
                 Keep the explanation short, in English.",
                vendor = self.vendor,
                os = self.os,
                mode = self.mode,
            ),
        }
    }

    pub(crate) fn user_prompt(&self, task: &CopilotTask) -> String {
        let console = self.recent_output.join("\n");
        match (self.language, task) {
            (Language::Es, CopilotTask::Translate { request }) => {
                format!("Últimas líneas de la consola:\n```\n{console}\n```\nPetición: {request}")
            }
            (Language::Es, CopilotTask::ExplainError) => format!(
                "Últimas líneas de la consola:\n```\n{console}\n```\n\
                 Explica el último error y propone el comando corregido."
            ),
            (Language::En, CopilotTask::Translate { request }) => {
                format!("Last console lines:\n```\n{console}\n```\nRequest: {request}")
            }
            (Language::En, CopilotTask::ExplainError) => format!(
                "Last console lines:\n```\n{console}\n```\n\
                 Explain the last error and propose the corrected command."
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
    if let Ok(out) = serde_json::from_str::<Out>(json_slice)
        && (!out.commands.is_empty() || !out.explanation.is_empty())
    {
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
    // Sin JSON ni bloque de código: texto libre = solo explicación (p. ej. "explica el error").
    if !trimmed.is_empty() && !trimmed.starts_with('{') {
        return Ok((Vec::new(), trimmed.chars().take(2000).collect()));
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
        let (c, e) = parse_model_output("The interface name is wrong.").unwrap();
        assert!(c.is_empty());
        assert_eq!(e, "The interface name is wrong.");
        assert!(parse_model_output("{\"foo\": 1}").is_err());
    }

    #[test]
    fn suggestions_never_carry_enter_or_escapes() {
        let s = Suggestion::from_model(
            vec![
                "show clock\r\nreload".into(),
                "\u{1b}[31mdisplay version\u{1b}[0m\r".into(),
                "  \u{3}  ".into(),
                "$ ls\t-l".into(),
            ],
            " ok ".into(),
        );
        assert_eq!(
            s.commands,
            ["show clock", "reload", "display version", "ls -l"]
        );
        assert!(s.commands.iter().all(|c| !c.chars().any(char::is_control)));
        assert_eq!(s.risk, Risk::Destructive);
        assert_eq!(
            s.risks,
            [Risk::Low, Risk::Destructive, Risk::Low, Risk::Low]
        );
        assert_eq!(s.explanation, "ok");
    }

    #[test]
    fn prompts_follow_the_ui_language() {
        let mut ctx = DeviceContext {
            vendor: "huawei".into(),
            os: "vrp".into(),
            mode: "system".into(),
            ..DeviceContext::default()
        };
        assert!(ctx.system_prompt().contains("en español"));
        ctx.language = Language::En;
        assert!(ctx.system_prompt().contains("in English"));
        assert!(
            ctx.user_prompt(&CopilotTask::ExplainError)
                .contains("Explain the last error")
        );
    }
}
