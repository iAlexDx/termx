//! `~/.ssh/config`. Reglas de ssh_config(5): se recorre en orden y **el primer valor gana**
//! (salvo túneles y llaves, que se acumulan). Cada alias sin comodines de una línea `Host` es
//! una sesión; `Host *` y compañía solo aportan valores.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use termx_profiles::{Protocol, ProxyKind, Settings, TunnelKind, TunnelSpec};

use crate::{
    Draft, JumpSpec, Parsed, Warning,
    access::{ProxySpec, auth, redact, set_proxy},
    non_empty, port_setting,
    text::{bind_port, dest, home, host_port, words},
    warning,
};

const MAX_INCLUDE_DEPTH: usize = 16;

/// Condición de un bloque: patrones de `Host`, o de `Match host/originalhost`.
#[derive(Debug, Clone)]
enum Cond {
    Alias(Vec<String>),
    HostName(Vec<String>),
    /// `Match` que depende de ejecutar algo o del usuario local: no se aplica.
    Never,
}

#[derive(Debug, Clone)]
struct Line {
    /// Deben cumplirse todas (un `Include` dentro de un `Host` hereda su condición).
    conds: Vec<Cond>,
    key: String,
    value: String,
}

#[derive(Default)]
struct Config {
    lines: Vec<Line>,
    aliases: Vec<String>,
    ignored_match: bool,
}

/// `Clave valor`, `Clave=valor` → (clave en minúsculas, valor). `None` en vacías y comentarios.
pub fn directive(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    Some((line[..end].to_ascii_lowercase(), rest.into()))
}

/// `*` y `?`, sin distinguir mayúsculas.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// Algún patrón coincide y ninguno negado (`!x`) lo hace.
fn matches(patterns: &[String], text: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        match p.strip_prefix('!') {
            Some(n) if glob(n, text) => return false,
            Some(_) => {}
            None => hit |= glob(p, text),
        }
    }
    hit
}

impl Config {
    fn load(&mut self, text: &str, dir: &Path, parents: &[Cond], depth: usize) {
        let mut conds = parents.to_vec();
        for line in text.lines() {
            let Some((key, value)) = directive(line) else {
                continue;
            };
            match key.as_str() {
                "host" => {
                    let patterns = words(&value);
                    for p in &patterns {
                        if !p.starts_with('!')
                            && !p.contains(['*', '?'])
                            && !self.aliases.contains(p)
                        {
                            self.aliases.push(p.clone());
                        }
                    }
                    conds = parents.to_vec();
                    conds.push(Cond::Alias(patterns));
                }
                "match" => {
                    conds = parents.to_vec();
                    let found = match_conds(&words(&value));
                    self.ignored_match |= found.iter().any(|c| matches!(c, Cond::Never));
                    conds.extend(found);
                }
                "include" if depth < MAX_INCLUDE_DEPTH => {
                    for pattern in words(&value) {
                        for file in expand(&pattern, dir) {
                            if let Ok(text) = crate::read_text(&file) {
                                self.load(&text, dir, &conds, depth + 1);
                            }
                        }
                    }
                }
                _ => self.lines.push(Line {
                    conds: conds.clone(),
                    key,
                    value,
                }),
            }
        }
    }

    /// Valores que aplican a `alias`, en orden.
    fn resolve(&self, alias: &str) -> Resolved {
        let mut r = Resolved::default();
        for line in &self.lines {
            let host = r.first("hostname").map(|h| h.replace("%h", alias));
            let applies = line.conds.iter().all(|c| match c {
                Cond::Alias(p) => matches(p, alias),
                Cond::HostName(p) => matches(p, host.as_deref().unwrap_or(alias)),
                Cond::Never => false,
            });
            if applies {
                r.0.push((line.key.clone(), line.value.clone()));
            }
        }
        r
    }
}

fn match_conds(words: &[String]) -> Vec<Cond> {
    let list = |v: &str| v.split(',').map(str::to_string).collect::<Vec<_>>();
    let mut out = Vec::new();
    let mut it = words.iter();
    while let Some(w) = it.next() {
        match w.to_ascii_lowercase().as_str() {
            "all" => {}
            "host" => out.push(it.next().map_or(Cond::Never, |v| Cond::HostName(list(v)))),
            "originalhost" => out.push(it.next().map_or(Cond::Never, |v| Cond::Alias(list(v)))),
            _ => return vec![Cond::Never],
        }
    }
    out
}

/// Archivos de un `Include`: `~`, relativo a la carpeta del config y comodines en el nombre.
fn expand(pattern: &str, dir: &Path) -> Vec<PathBuf> {
    let path = match (pattern.strip_prefix("~/"), home()) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => dir.join(pattern),
    };
    let name = crate::file_name(&path);
    if !name.contains(['*', '?']) {
        return vec![path];
    }
    let parent = path.parent().unwrap_or(dir);
    let mut files: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = crate::file_name(p);
            !n.starts_with('.') && glob(&name, &n) && p.is_file()
        })
        .collect();
    files.sort();
    files
}

#[derive(Default)]
struct Resolved(Vec<(String, String)>);

impl Resolved {
    fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = String> + 'a {
        self.0
            .iter()
            .filter(move |(k, _)| k == key)
            .map(|(_, v)| words(v).join(" "))
            .filter(|v| !v.is_empty())
    }

    fn first(&self, key: &str) -> Option<String> {
        self.all(key).next()
    }

    fn yes(&self, key: &str) -> bool {
        self.first(key)
            .is_some_and(|v| v.eq_ignore_ascii_case("yes"))
    }
}

pub fn parse(text: &str, path: &Path) -> Parsed {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut cfg = Config::default();
    cfg.load(text, dir, &[], 0);

    let mut out = Parsed::default();
    let mut queue: Vec<(String, bool)> = cfg.aliases.iter().map(|a| (a.clone(), false)).collect();
    let mut seen: HashSet<String> = cfg.aliases.iter().cloned().collect();
    let mut at = 0;
    while let Some((alias, gateway)) = queue.get(at).cloned() {
        at += 1;
        let draft = session(&cfg, &alias, gateway);
        // Bastiones sin `Host` propio: también se resuelven con el config (comodines).
        for j in &draft.jumps {
            let name = j.session.clone().unwrap_or_default();
            if !name.is_empty() && seen.insert(name.clone()) {
                queue.push((name, true));
            }
        }
        out.drafts.push(draft);
    }
    if cfg.ignored_match
        && let Some(d) = out.drafts.first_mut()
    {
        d.warnings.push(warning("match", ""));
    }
    out
}

fn session(cfg: &Config, alias: &str, gateway: bool) -> Draft {
    let r = cfg.resolve(alias);
    let mut warnings: Vec<Warning> = Vec::new();
    let host = r
        .first("hostname")
        .map(|h| h.replace("%h", alias).replace("%%", "%"))
        .unwrap_or_else(|| alias.into());
    let port = r.first("port").and_then(|p| p.parse().ok());

    let key = r
        .all("identityfile")
        .find(|k| !k.eq_ignore_ascii_case("none"))
        .map(|k| local_path(&k));
    let certificate = r
        .first("certificatefile")
        .filter(|c| !c.eq_ignore_ascii_case("none"))
        .map(|c| local_path(&c));
    for p in [&key, &certificate].into_iter().flatten() {
        if p.contains('%') || p.contains("${") {
            warnings.push(warning("keyPath", p));
        }
    }
    let agent = r
        .first("identityagent")
        .filter(|a| !a.eq_ignore_ascii_case("none"))
        .map(|a| agent_socket(&a, &mut warnings));
    if let Some(p) = r
        .first("pkcs11provider")
        .filter(|p| !p.eq_ignore_ascii_case("none"))
    {
        warnings.push(warning("smartCard", p));
    }
    if r.yes("forwardagent") {
        warnings.push(warning("agentForward", ""));
    }
    if let Some(c) = r
        .first("remotecommand")
        .filter(|c| !c.eq_ignore_ascii_case("none"))
    {
        warnings.push(warning("remoteCommand", c));
    }

    let tunnels = tunnels(&r, &mut warnings);
    let mut settings = Settings {
        protocol: Some(Protocol::Ssh),
        host: Some(host),
        port: port_setting(port, Protocol::Ssh),
        username: r.first("user"),
        auth: auth(key, certificate, agent, &mut warnings),
        legacy_algorithms: legacy(&r).then_some(true),
        keepalive_secs: r.first("serveraliveinterval").and_then(|s| s.parse().ok()),
        tunnels: (!tunnels.is_empty()).then_some(tunnels),
        ..Default::default()
    };
    let jumps = jumps(&r, alias, &mut settings, &mut warnings);
    Draft {
        name: alias.into(),
        settings,
        jumps,
        warnings,
        gateway,
        ..Default::default()
    }
}

/// Rutas con `%d` o `${HOME}` → `~`, que TermX expande al conectar.
fn local_path(path: &str) -> String {
    path.replace("%d", "~").replace("${HOME}", "~")
}

/// Socket de `IdentityAgent`; `None` = el del sistema. Admite `$VARIABLE`.
fn agent_socket(value: &str, warnings: &mut Vec<Warning>) -> Option<String> {
    let path = local_path(value);
    let variable = path
        .strip_prefix('$')
        .map(|v| v.trim_matches(['{', '}']))
        .unwrap_or(&path);
    if variable == "SSH_AUTH_SOCK" {
        return None;
    }
    let path = if path.starts_with('$') {
        std::env::var(variable).unwrap_or_default()
    } else {
        path
    };
    if path.is_empty() || path.contains('%') {
        warnings.push(warning("agentSocket", value));
        return None;
    }
    Some(path)
}

/// El config pide algoritmos que TermX solo ofrece en modo "equipos antiguos".
fn legacy(r: &Resolved) -> bool {
    let has = |key: &str, olds: &[&str]| {
        r.first(key).is_some_and(|v| {
            !v.starts_with('-')
                && v.trim_start_matches(['+', '^'])
                    .split(',')
                    .any(|a| olds.contains(&a.trim()))
        })
    };
    has(
        "kexalgorithms",
        &[
            "diffie-hellman-group1-sha1",
            "diffie-hellman-group14-sha1",
            "diffie-hellman-group-exchange-sha1",
        ],
    ) || has(
        "ciphers",
        &["3des-cbc", "aes128-cbc", "aes192-cbc", "aes256-cbc"],
    ) || has("hostkeyalgorithms", &["ssh-rsa", "ssh-dss"])
}

/// `ProxyJump` o el `ProxyCommand ssh -W %h:%p bastion` de antes. Los comandos que usan un
/// proxy HTTP o SOCKS5 pasan a ser el proxy de la sesión; cualquier otro, aviso.
fn jumps(
    r: &Resolved,
    alias: &str,
    settings: &mut Settings,
    warnings: &mut Vec<Warning>,
) -> Vec<JumpSpec> {
    // Entre ProxyJump y ProxyCommand también gana el primero que aparece.
    let first =
        r.0.iter()
            .find(|(k, _)| k == "proxyjump" || k == "proxycommand");
    let Some((kind, value)) = first else {
        return Vec::new();
    };
    if value.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let list = if kind == "proxyjump" {
        Some(value.split(',').map(str::to_string).collect())
    } else {
        proxy_command(value)
    };
    let parsed: Option<Vec<JumpSpec>> =
        list.and_then(|l: Vec<String>| l.iter().map(|s| jump(s)).collect());
    match parsed {
        // `Host *` con ProxyJump también alcanza al propio bastión: ahí no aplica.
        Some(j) => {
            if j.iter().any(|x| x.session.as_deref() == Some(alias)) {
                Vec::new()
            } else {
                j
            }
        }
        None => {
            let spec = proxy_spec(value).unwrap_or_default();
            set_proxy(settings, warnings, spec, redact(value));
            Vec::new()
        }
    }
}

/// Proxy de los comandos habituales: `nc` (OpenBSD), `ncat`, `connect` y `corkscrew`, siempre
/// que solo unan con `%h %p`.
fn proxy_spec(command: &str) -> Option<ProxySpec> {
    let w = words(command);
    let program = w.first()?.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let args = match &w[1..] {
        [args @ .., h, p] if h == "%h" && p == "%p" => args,
        // corkscrew admite un archivo con el usuario y la contraseña al final.
        [host, port, h, p, _] if program.starts_with("corkscrew") && h == "%h" && p == "%p" => {
            return Some(ProxySpec {
                kind: Some(ProxyKind::Http),
                host: host.clone(),
                port: port.parse().ok()?,
                user: Some("corkscrew".into()),
            });
        }
        _ => return None,
    };
    let address = |s: &str, default: u16| -> Option<(String, u16)> {
        let (host, port) = host_port(s)?;
        Some((host, port.unwrap_or(default)))
    };
    let mut it = args.iter();
    let mut spec = ProxySpec::default();
    match program.trim_end_matches(".exe") {
        "nc" | "netcat" | "nc.openbsd" => {
            let (mut kind, mut at) = ("5", None);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "-X" => kind = it.next()?,
                    "-x" => at = it.next(),
                    "-P" => spec.user = it.next().cloned(),
                    "-w" | "-q" => {
                        it.next()?;
                    }
                    "-v" | "-n" | "-4" | "-6" | "-N" => {}
                    _ => return None,
                }
            }
            let http = kind.eq_ignore_ascii_case("connect");
            spec.kind = match kind {
                _ if http => Some(ProxyKind::Http),
                "5" => Some(ProxyKind::Socks5),
                _ => None,
            };
            (spec.host, spec.port) = address(at?, if http { 3128 } else { 1080 })?;
        }
        "ncat" => {
            let (mut kind, mut at) = ("http".to_string(), None);
            while let Some(a) = it.next() {
                let (name, inline) = match a.split_once('=') {
                    Some((n, v)) => (n, Some(v.to_string())),
                    None => (a.as_str(), None),
                };
                let mut value = || inline.clone().or_else(|| it.next().cloned());
                match name {
                    "--proxy" => at = value(),
                    "--proxy-type" => kind = value()?.to_ascii_lowercase(),
                    // `usuario:contraseña`: la contraseña no se lee.
                    "--proxy-auth" => {
                        spec.user = value()?.split(':').next().map(str::to_string);
                    }
                    "-v" | "-4" | "-6" => {}
                    _ => return None,
                }
            }
            spec.kind = match kind.as_str() {
                "http" => Some(ProxyKind::Http),
                "socks5" => Some(ProxyKind::Socks5),
                _ => None,
            };
            let default = if kind == "http" { 3128 } else { 1080 };
            (spec.host, spec.port) = address(&at?, default)?;
        }
        "connect" | "connect-proxy" => {
            while let Some(a) = it.next() {
                let (kind, default) = match a.as_str() {
                    "-H" => (Some(ProxyKind::Http), 80),
                    "-S" => (Some(ProxyKind::Socks5), 1080),
                    "-5" => continue,
                    _ => return None,
                };
                let at = it.next()?;
                let at = match at.rsplit_once('@') {
                    Some((u, at)) => {
                        spec.user = u.split(':').next().map(str::to_string);
                        at
                    }
                    None => at,
                };
                spec.kind = kind;
                (spec.host, spec.port) = address(at, default)?;
            }
        }
        "corkscrew" => {
            let [host, port] = args else { return None };
            spec.kind = Some(ProxyKind::Http);
            spec.host = host.clone();
            spec.port = port.parse().ok()?;
        }
        _ => return None,
    }
    Some(spec)
}

/// `[usuario@]host[:puerto]` o `ssh://usuario@host:puerto`.
fn jump(s: &str) -> Option<JumpSpec> {
    let s = s.trim();
    let s = s.strip_prefix("ssh://").unwrap_or(s).trim_end_matches('/');
    let (user, rest) = match s.rsplit_once('@') {
        Some((u, h)) => (non_empty(u), h),
        None => (None, s),
    };
    let (host, port) = host_port(rest)?;
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    Some(JumpSpec {
        session: Some(host.clone()),
        host,
        port,
        user,
        key: None,
    })
}

fn proxy_command(value: &str) -> Option<Vec<String>> {
    let w = words(value);
    let program = w.first()?.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    if program != "ssh" && program != "ssh.exe" {
        return None;
    }
    let (mut forward, mut port, mut user, mut host) = (false, None, None, None);
    let mut it = w[1..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-W" => forward = it.next().is_some_and(|x| x == "%h:%p" || x == "[%h]:%p"),
            "-p" => port = it.next(),
            "-l" => user = it.next(),
            "-q" | "-x" | "-a" | "-T" => {}
            a if a.starts_with('-') => return None,
            a if host.is_none() => host = Some(a.to_string()),
            _ => return None,
        }
    }
    let mut spec = host.filter(|_| forward)?;
    if let Some(u) = user {
        spec = format!("{u}@{spec}");
    }
    if let Some(p) = port {
        spec = format!("{spec}:{p}");
    }
    Some(vec![spec])
}

fn tunnels(r: &Resolved, warnings: &mut Vec<Warning>) -> Vec<TunnelSpec> {
    let mut out = Vec::new();
    for (key, value) in &r.0 {
        let kind = match key.as_str() {
            "localforward" => TunnelKind::Local,
            "remoteforward" => TunnelKind::Remote,
            "dynamicforward" => TunnelKind::Dynamic,
            _ => continue,
        };
        let w = words(value);
        let spec = (|| {
            let (bind_addr, bind_port) = bind_port(w.first()?)?;
            let (dest_host, dest_port) = if kind == TunnelKind::Dynamic {
                (String::new(), 0)
            } else {
                dest(w.get(1)?)?
            };
            let t = TunnelSpec {
                kind,
                bind_addr,
                bind_port,
                dest_host,
                dest_port,
            };
            t.validate().ok().map(|()| t)
        })();
        match spec {
            Some(t) => out.push(t),
            None => warnings.push(warning("tunnel", value)),
        }
    }
    out
}
