//! Simulador de un motor LLM local, para probar la IA de TermX sin modelos reales.
//!
//! Habla a la vez la API nativa de **Ollama** (`/api/tags`, `/api/chat`, `/api/generate`)
//! y la compatible con **OpenAI** que usan LM Studio y `llama-server` de llama.cpp
//! (`/v1/models`, `/v1/chat/completions`). No razona: lee el fabricante y el idioma del
//! prompt de sistema y responde con reglas fijas, lo justo para recorrer la interfaz.
//!
//! `GET /__stats` devuelve cuántas peticiones ha recibido (sin contarse a sí misma): las
//! pruebas lo usan para comprobar que con la IA apagada TermX no envía nada.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone, Default)]
pub struct LlmOptions {
    /// Retraso artificial antes de cada respuesta de chat (para ver el "pensando…").
    pub delay: Duration,
    /// Modelo que anuncia `/v1/models` (como `llama-server --alias`). `None` = el de siempre.
    pub openai_model: Option<String>,
}

/// Contadores del simulador.
#[derive(Debug, Default)]
pub struct LlmStats {
    pub requests: AtomicUsize,
    pub chats: AtomicUsize,
    pub releases: AtomicUsize,
}

/// Simulador en marcha.
pub struct FakeLlm {
    pub url: String,
    pub port: u16,
    pub stats: Arc<LlmStats>,
}

/// Arranca el simulador en `127.0.0.1:port` (0 = puerto libre) en la tarea actual de Tokio.
pub async fn spawn_llm(port: u16, opts: LlmOptions) -> std::io::Result<FakeLlm> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let stats = Arc::new(LlmStats::default());
    let st = stats.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let st = st.clone();
            let opts = opts.clone();
            tokio::spawn(async move {
                let _ = serve(sock, &st, &opts).await;
            });
        }
    });
    Ok(FakeLlm {
        url: format!("http://127.0.0.1:{port}"),
        port,
        stats,
    })
}

async fn serve(mut sock: TcpStream, stats: &LlmStats, opts: &LlmOptions) -> std::io::Result<()> {
    // Una petición por conexión (respondemos con `Connection: close`).
    let mut req = Vec::new();
    let mut buf = vec![0u8; 16 * 1024];
    let (head, body) = loop {
        let n = sock.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        req.extend_from_slice(&buf[..n]);
        let Some(h) = find(&req, b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&req[..h]).to_string();
        let len = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        if req.len() >= h + 4 + len {
            break (head, req[h + 4..h + 4 + len].to_vec());
        }
    };
    let mut parts = head.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    if path != "/__stats" {
        stats.requests.fetch_add(1, Ordering::Relaxed);
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);

    let (status, out) = match (method, path) {
        ("GET", "/__stats") => (
            200,
            json!({
                "requests": stats.requests.load(Ordering::Relaxed),
                "chats": stats.chats.load(Ordering::Relaxed),
                "releases": stats.releases.load(Ordering::Relaxed),
            }),
        ),
        ("GET", "/api/tags") => (
            200,
            json!({ "models": [{ "name": "qwen2.5-coder:7b" }, { "name": "llama3.2:3b" }] }),
        ),
        ("GET", "/health") => (200, json!({ "status": "ok" })),
        ("GET", "/v1/models") => {
            let id = opts
                .openai_model
                .as_deref()
                .unwrap_or("qwen2.5-coder-7b-instruct");
            (
                200,
                json!({ "object": "list", "data": [{ "id": id, "object": "model" }] }),
            )
        }
        ("POST", "/api/generate") => {
            stats.releases.fetch_add(1, Ordering::Relaxed);
            (200, json!({ "done": true }))
        }
        ("POST", "/api/chat") | ("POST", "/v1/chat/completions") => {
            stats.chats.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(opts.delay).await;
            let content = answer(&body);
            if path == "/api/chat" {
                (
                    200,
                    json!({ "message": { "role": "assistant", "content": content }, "done": true }),
                )
            } else {
                (
                    200,
                    json!({ "choices": [{ "index": 0, "message": { "role": "assistant", "content": content } }] }),
                )
            }
        }
        _ => (404, json!({ "error": "not found" })),
    };
    let text = out.to_string();
    let resp = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        if status == 200 { "OK" } else { "Not Found" },
        text.len(),
    );
    sock.write_all(resp.as_bytes()).await?;
    sock.shutdown().await
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Respuesta JSON (como texto, igual que un modelo) según el prompt.
pub fn answer(body: &Value) -> String {
    let msgs = body["messages"].as_array().cloned().unwrap_or_default();
    let text_of = |role: &str| {
        msgs.iter()
            .filter(|m| m["role"] == role)
            .filter_map(|m| m["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let system = text_of("system");
    let user = text_of("user");
    let en = system.contains("in English");
    let vendor = field(&system, if en { "vendor=" } else { "fabricante=" }).to_ascii_lowercase();
    let vendor = vendor_family(&vendor);
    let (commands, explanation) =
        if user.contains("Explain the last error") || user.contains("Explica el último error") {
            explain_error(&user, vendor, en)
        } else {
            let request = user
                .rsplit_once(if en { "Request:" } else { "Petición:" })
                .map(|(_, r)| r.trim().to_string())
                .unwrap_or_default();
            translate(&request, vendor, en)
        };
    json!({ "commands": commands, "explanation": explanation }).to_string()
}

fn field<'a>(text: &'a str, key: &str) -> &'a str {
    text.split_once(key)
        .map(|(_, rest)| rest.split([',', '\n']).next().unwrap_or("").trim())
        .unwrap_or("")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Cisco,
    Huawei,
    Comware,
    Juniper,
    Nokia,
    MikroTik,
    Fortinet,
    Linux,
}

fn vendor_family(v: &str) -> Family {
    match v {
        v if v.contains("huawei") => Family::Huawei,
        v if v.contains("comware") || v.contains("h3c") => Family::Comware,
        v if v.contains("juniper") => Family::Juniper,
        v if v.contains("nokia") => Family::Nokia,
        v if v.contains("mikrotik") => Family::MikroTik,
        v if v.contains("forti") => Family::Fortinet,
        v if v.contains("linux") => Family::Linux,
        _ => Family::Cisco,
    }
}

fn interface_in(request: &str) -> Option<String> {
    request
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/'))
        .find(|w| {
            w.chars().any(|c| c.is_ascii_digit())
                && w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && (w.contains('/') || w.starts_with("ether") || w.starts_with("port"))
        })
        .map(String::from)
}

fn translate(request: &str, f: Family, en: bool) -> (Vec<String>, String) {
    let r = request.to_lowercase();
    let pick = |es: &str, english: &str| if en { english } else { es }.to_string();
    let has = |words: &[&str]| words.iter().any(|w| r.contains(w));
    let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();

    if has(&["apaga", "shut", "deshabilita", "disable"]) {
        let ifc = interface_in(request).unwrap_or_else(|| "<INTERFACE>".into());
        let cmds = match f {
            Family::Huawei | Family::Comware => {
                v(&["system-view", &format!("interface {ifc}"), "shutdown"])
            }
            Family::Juniper => v(&[
                "configure",
                &format!("set interfaces {ifc} disable"),
                "commit",
            ]),
            Family::Nokia => v(&[&format!("configure port {ifc} shutdown")]),
            Family::MikroTik => v(&[&format!("/interface disable {ifc}")]),
            Family::Fortinet => v(&[
                "config system interface",
                &format!("edit {ifc}"),
                "set status down",
                "end",
            ]),
            Family::Linux => v(&[&format!("sudo ip link set {ifc} down")]),
            Family::Cisco => v(&[
                "configure terminal",
                &format!("interface {ifc}"),
                "shutdown",
            ]),
        };
        return (
            cmds,
            pick(
                "Entra en modo configuración y apaga la interfaz. Corta el tráfico que pase por ella.",
                "Enters configuration mode and shuts the interface down. Traffic through it stops.",
            ),
        );
    }
    if has(&["guarda", "save", "salva"]) {
        let cmds = match f {
            Family::Huawei | Family::Comware => v(&["save"]),
            Family::Juniper => v(&["commit"]),
            Family::Nokia => v(&["admin save"]),
            Family::MikroTik => v(&["/system backup save"]),
            Family::Fortinet | Family::Linux => Vec::new(),
            Family::Cisco => v(&["write memory"]),
        };
        return (
            cmds,
            pick(
                "Guarda la configuración en ejecución para que sobreviva a un reinicio.",
                "Saves the running configuration so it survives a reboot.",
            ),
        );
    }
    if has(&["reinicia", "reload", "reboot", "restart"]) {
        let cmds = match f {
            Family::Huawei | Family::Comware => v(&["reboot"]),
            Family::Juniper => v(&["request system reboot"]),
            Family::Nokia => v(&["admin reboot now"]),
            Family::MikroTik => v(&["/system reboot"]),
            Family::Fortinet => v(&["execute reboot"]),
            Family::Linux => v(&["sudo reboot"]),
            Family::Cisco => v(&["reload"]),
        };
        return (
            cmds,
            pick(
                "Reinicia el equipo: se corta el servicio hasta que vuelva a arrancar.",
                "Reboots the device: service is down until it comes back up.",
            ),
        );
    }
    if has(&["version", "versión"]) {
        let cmds = match f {
            Family::Huawei | Family::Comware => v(&["display version"]),
            Family::MikroTik => v(&["/system resource print"]),
            Family::Fortinet => v(&["get system status"]),
            Family::Linux => v(&["uname -a"]),
            _ => v(&["show version"]),
        };
        return (
            cmds,
            pick(
                "Muestra el modelo y la versión del sistema.",
                "Shows the model and system version.",
            ),
        );
    }
    // Por defecto: interfaces (caídas si se pide).
    let down = has(&["caíd", "caid", "down", "abajo"]);
    let cmds = match (f, down) {
        (Family::Huawei, true) => v(&["display interface brief | include down"]),
        (Family::Huawei, false) => v(&["display interface brief"]),
        (Family::Comware, true) => v(&["display interface brief down"]),
        (Family::Comware, false) => v(&["display interface brief"]),
        (Family::Juniper, true) => v(&["show interfaces terse | match down"]),
        (Family::Juniper, false) => v(&["show interfaces terse"]),
        (Family::Nokia, true) => v(&["show port | match Down"]),
        (Family::Nokia, false) => v(&["show port"]),
        (Family::MikroTik, true) => v(&["/interface print where running=no"]),
        (Family::MikroTik, false) => v(&["/interface print"]),
        (Family::Fortinet, _) => v(&["get system interface physical"]),
        (Family::Linux, true) => v(&["ip -br link | grep -i down"]),
        (Family::Linux, false) => v(&["ip -br addr"]),
        (Family::Cisco, true) => v(&["show ip interface brief | include down"]),
        (Family::Cisco, false) => v(&["show ip interface brief"]),
    };
    let explanation = if down {
        pick(
            "Lista las interfaces y filtra las que están caídas.",
            "Lists the interfaces and keeps only the ones that are down.",
        )
    } else {
        pick(
            "Lista las interfaces con su estado y dirección.",
            "Lists the interfaces with their status and address.",
        )
    };
    (cmds, explanation)
}

const ERROR_MARKERS: [&str; 8] = [
    "Invalid input",
    "Unrecognized command",
    "Bad command",
    "syntax error",
    "unknown command",
    "bad command",
    "parse error",
    "command not found",
];

fn explain_error(user: &str, f: Family, en: bool) -> (Vec<String>, String) {
    let console: Vec<&str> = user
        .split("```")
        .nth(1)
        .unwrap_or("")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let Some(err_at) = console
        .iter()
        .rposition(|l| ERROR_MARKERS.iter().any(|m| l.contains(m)))
    else {
        let msg = if en {
            "I don't see any error in the last console lines."
        } else {
            "No veo ningún error en las últimas líneas de la consola."
        };
        return (Vec::new(), msg.into());
    };
    // El comando fallido: la última línea con prompt antes del error.
    let failed = console[..err_at]
        .iter()
        .rev()
        .find_map(|l| {
            let l = l.trim();
            let cut = l.rfind(['#', '>', ']', '$'])?;
            let cmd = l[cut + 1..].trim();
            (!cmd.is_empty()).then_some(cmd)
        })
        .unwrap_or("?");
    let fixed = match f {
        Family::Huawei | Family::Comware => failed.strip_prefix("show ").map(|rest| {
            format!(
                "display {}",
                rest.replace("ip interface brief", "interface brief")
            )
        }),
        Family::Cisco => failed.strip_prefix("display ").map(|r| format!("show {r}")),
        Family::Juniper => failed
            .strip_prefix("display ")
            .map(|r| format!("show {}", r.replace("interface brief", "interfaces terse"))),
        _ => None,
    };
    let explanation = match (&fixed, en) {
        (Some(fix), false) => format!(
            "«{failed}» no existe en este equipo: es sintaxis de otro fabricante. Aquí el equivalente es «{fix}»."
        ),
        (Some(fix), true) => format!(
            "\"{failed}\" does not exist on this device: it is another vendor's syntax. The equivalent here is \"{fix}\"."
        ),
        (None, false) => format!(
            "El equipo rechazó «{failed}»: el comando o alguno de sus parámetros no es válido en este modo."
        ),
        (None, true) => format!(
            "The device rejected \"{failed}\": the command or one of its parameters is not valid in this mode."
        ),
    };
    (fixed.into_iter().collect(), explanation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(system: &str, user: &str) -> Value {
        let body = json!({ "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ]});
        serde_json::from_str(&answer(&body)).unwrap()
    }

    #[test]
    fn answers_by_vendor_and_language() {
        let a = chat(
            "Equipo actual: fabricante=Huawei, sistema=HuaweiVrp, modo=User",
            "Últimas líneas:\n```\n<HW>\n```\nPetición: muestra las interfaces caídas",
        );
        assert_eq!(a["commands"][0], "display interface brief | include down");
        let a = chat(
            "Current device: vendor=Cisco, os=CiscoIos. Keep it short, in English.",
            "Last console lines:\n```\nR1#show int\n```\nRequest: shut Gi0/1",
        );
        assert_eq!(a["commands"][1], "interface Gi0/1");
        assert!(a["explanation"].as_str().unwrap().starts_with("Enters"));
    }

    #[test]
    fn explains_the_last_error() {
        let a = chat(
            "fabricante=Huawei, sistema=HuaweiVrp",
            "Últimas líneas de la consola:\n```\n<HW>show ip interface brief\n              ^\nError: Unrecognized command found at '^' position.\n<HW>\n```\nExplica el último error y propone el comando corregido.",
        );
        assert_eq!(a["commands"][0], "display interface brief");
        assert!(
            a["explanation"]
                .as_str()
                .unwrap()
                .contains("show ip interface brief")
        );
    }
}
