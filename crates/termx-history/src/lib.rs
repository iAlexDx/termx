//! # termx-history
//!
//! Historial de comandos del autocompletado. Sin red y sin dependencias de la sesión: la UI
//! dice qué comando se ejecutó y en qué equipo, y aquí se decide si se puede guardar.
//!
//! * Una línea que parece llevar un secreto (contraseña, comunidad SNMP, token…) **no se
//!   guarda**, ni tampoco una que empieza por espacio (la misma convención que bash).
//! * Cada comando se guarda por equipo, y con su fabricante para ofrecerlo en equipos iguales.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

use regex::RegexSet;
use serde::{Deserialize, Serialize};
use termx_risk::{Risk, assess_risk};

/// Comandos que se conservan entre todos los equipos; al pasarse salen los más antiguos.
pub const MAX_ENTRIES: usize = 5000;
/// Comandos que se toman del historial de una shell remota.
pub const MAX_REMOTE: usize = 1000;
const MAX_LEN: usize = 500;

/// Ante la duda se descarta: perder una sugerencia es barato, guardar una clave no.
static SECRETS: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"(?i)pass(word|wd|phrase|code)|\bpass\b|contrase|secret|credential|community|cipher",
        r"(?i)token|bearer|authorization|api[_-]?key|private[_-]?key|access[_-]?key|sshpass",
        r"(?i)pre-?shared|\bpsk|key-string|key-hexadecimal|(auth(entication)?|shared|encryption)-key",
        // `key 7 0822455D0A16`, `radius-server host 10.0.0.1 key abc`, `key cisco123`
        r"(?i)\bkey\s+[0-9]\s+\S|\b(radius|tacacs)\S*\s.*\bkey\b|^\s*key\s+\S",
        r"(?i)\bmd5\s+\S|\bsnmp(-server|-agent|-v3|v3)?\b.*\b(auth|priv|usm-user|user)\b",
        r"(?i)\bsnmp\w+\s.*-[cAX]\s*\S",
        r"(?i)\b(mysql|mariadb)\w*\s.*-p\S",
        r"(?i)\bcurl\s.*(-u|--user)\b",
        r"(?i)\bredis-cli\s.*-a\b|\b(ldap\w+)\s.*-w\s*\S",
        r"://[^/\s:@]*:[^/\s@]+@",
        // Hashes y llaves largas en base64 o hexadecimal.
        r"[A-Za-z0-9+_=]{40,}",
    ])
    .expect("regex de secretos válidas")
});

pub fn looks_secret(cmd: &str) -> bool {
    SECRETS.is_match(cmd)
}

/// Caracteres que no pueden llegar a la terminal al aceptar una sugerencia (un salto de línea
/// la ejecutaría) ni engañar a la vista (controles de dirección de texto).
fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffd}')
}

/// El comando tal como se guarda, o `None` si no debe guardarse.
pub fn accept(cmd: &str) -> Option<&str> {
    let cmd = cmd.trim_end();
    (cmd.len() >= 2
        && cmd.len() <= MAX_LEN
        && !cmd.starts_with(char::is_whitespace)
        && !cmd.chars().any(unsafe_char)
        && !looks_secret(cmd))
    .then_some(cmd)
}

pub fn destructive(cmd: &str) -> bool {
    assess_risk(&[cmd]) == Risk::Destructive
}

/// Comando ejecutado, como lo manda la UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewEntry {
    pub cmd: String,
    /// Identificador del equipo (host o puerto serie de la sesión).
    pub host: String,
    /// Nombre para mostrar (hostname del prompt).
    #[serde(default)]
    pub label: String,
    /// Id de fabricante del fingerprint; `unknown` no se comparte entre equipos.
    pub vendor: String,
    /// Se ejecutó en modo de configuración.
    #[serde(default)]
    pub config: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    #[serde(flatten)]
    pub command: NewEntry,
    pub count: u32,
    /// Segundos Unix de la última vez.
    pub last: u64,
}

/// Lo que recibe la UI: la entrada y si el comando puede cortar servicio o borrar datos.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    #[serde(flatten)]
    pub entry: Entry,
    pub destructive: bool,
}

impl From<&Entry> for EntryView {
    fn from(e: &Entry) -> Self {
        Self {
            destructive: destructive(&e.command.cmd),
            entry: e.clone(),
        }
    }
}

/// Comando leído del historial de una shell remota (no se guarda en disco).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCommand {
    pub cmd: String,
    pub destructive: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryStore {
    entries: Vec<Entry>,
}

impl HistoryStore {
    /// Lee `history.json`; si no existe, vacío.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read(path) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(std::io::Error::other),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Escritura atómica; en Unix solo lo puede leer el usuario.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&tmp)?
            .write_all(&serde_json::to_vec(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Apunta un comando ejecutado. `None` si no se debe guardar.
    pub fn add(&mut self, new: NewEntry, now: u64) -> Option<&Entry> {
        let cmd = accept(&new.cmd)?.to_string();
        let (count, new) = match self.entries.iter().position(|e| {
            e.command.cmd == cmd && e.command.host == new.host && e.command.config == new.config
        }) {
            Some(i) => (self.entries.remove(i).count.saturating_add(1), new),
            None => (1, new),
        };
        // El orden del vector es el de uso: el primero es el más antiguo.
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.drain(..=self.entries.len() - MAX_ENTRIES);
        }
        self.entries.push(Entry {
            command: NewEntry { cmd, ..new },
            count,
            last: now,
        });
        self.entries.last()
    }

    /// Olvida un comando en todos los equipos.
    pub fn remove(&mut self, cmd: &str) {
        self.entries.retain(|e| e.command.cmd != cmd);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Comandos de un `.bash_history` o `.zsh_history`, del más reciente al más antiguo, sin
/// repetidos ni secretos.
pub fn parse_shell_history(text: &str) -> Vec<RemoteCommand> {
    let mut seen = HashSet::new();
    text.lines()
        .rev()
        .filter_map(|line| {
            // zsh con EXTENDED_HISTORY: `: 1700000000:0;comando`
            let cmd = match line.strip_prefix(": ").and_then(|r| r.split_once(';')) {
                Some((meta, cmd)) if meta.bytes().all(|b| b.is_ascii_digit() || b == b':') => cmd,
                _ => line,
            };
            // `#1700000000` es la hora que anota bash; una línea acabada en `\` está partida.
            if cmd.starts_with('#') || cmd.ends_with('\\') {
                return None;
            }
            let cmd = accept(cmd)?;
            seen.insert(cmd).then(|| RemoteCommand {
                cmd: cmd.to_string(),
                destructive: destructive(cmd),
            })
        })
        .take(MAX_REMOTE)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(cmd: &str, host: &str) -> NewEntry {
        NewEntry {
            cmd: cmd.into(),
            host: host.into(),
            label: String::new(),
            vendor: "cisco".into(),
            config: false,
        }
    }

    #[test]
    fn secrets_are_never_kept() {
        for cmd in [
            "enable secret 5 $1$abc",
            "username admin privilege 15 password 0 lab",
            "snmp-server community publica RO",
            "snmp-agent usm-user v3 ops",
            "radius-server host 10.0.0.1 key abc123",
            "key 7 0822455D0A16",
            "local-user admin password irreversible-cipher x",
            "set psksecret ENC abc",
            "ip ospf message-digest-key 1 md5 lab",
            "neighbor 10.0.0.1 password lab",
            "/user add name=x password=y",
            "mysql -u root -plab",
            "curl -u ops:lab https://10.0.0.1",
            "git clone https://ops:lab@example.com/x.git",
            "export API_TOKEN=abc",
            "snmpwalk -v2c -c publica 10.0.0.1",
            "sshpass -p lab ssh ops@10.0.0.1",
            " history -c",
        ] {
            assert_eq!(accept(cmd), None, "{cmd}");
        }
        for cmd in [
            "show ip interface brief",
            "display current-configuration interface GigabitEthernet0/0/1",
            "systemctl restart nginx",
            "tail -f /var/log/syslog",
            "docker compose up -d",
            "/ip address print",
            "mysql -u root -p",
        ] {
            assert_eq!(accept(cmd), Some(cmd));
        }
    }

    #[test]
    fn control_characters_are_rejected() {
        assert_eq!(accept("ls\rreboot"), None);
        assert_eq!(accept("ls \u{202e}x"), None);
        assert_eq!(accept("echo \x1b[0m"), None);
    }

    #[test]
    fn repeats_count_and_move_to_the_end() {
        let mut h = HistoryStore::default();
        h.add(new("show version", "a"), 1);
        h.add(new("show clock", "a"), 2);
        assert_eq!(h.add(new("show version  ", "a"), 3).unwrap().count, 2);
        h.add(new("show version", "b"), 4);
        let seen: Vec<_> = h
            .entries()
            .iter()
            .map(|e| (e.command.cmd.as_str(), e.command.host.as_str(), e.last))
            .collect();
        assert_eq!(
            seen,
            [
                ("show clock", "a", 2),
                ("show version", "a", 3),
                ("show version", "b", 4)
            ]
        );
        h.remove("show version");
        assert_eq!(h.entries().len(), 1);
    }

    #[test]
    fn oldest_entries_leave_first() {
        let mut h = HistoryStore::default();
        for i in 0..MAX_ENTRIES + 3 {
            h.add(new(&format!("ping {i}"), "a"), i as u64);
        }
        assert_eq!(h.entries().len(), MAX_ENTRIES);
        assert_eq!(h.entries()[0].command.cmd, "ping 3");
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("termx-history-{}", std::process::id()));
        let path = dir.join("history.json");
        assert!(HistoryStore::load(&path).unwrap().entries().is_empty());
        let mut h = HistoryStore::default();
        h.add(new("show clock", "a"), 1);
        h.save(&path).unwrap();
        assert_eq!(HistoryStore::load(&path).unwrap().entries(), h.entries());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shell_history_formats() {
        let text = "#1700000000\nls -la\n: 1700000001:0;cd /etc\nfor x in a \\\nexport TOKEN=1\nreboot\nls -la\n";
        let got = parse_shell_history(text);
        let cmds: Vec<_> = got.iter().map(|c| c.cmd.as_str()).collect();
        assert_eq!(cmds, ["ls -la", "reboot", "cd /etc"]);
        assert!(got[1].destructive && !got[0].destructive);
    }
}
