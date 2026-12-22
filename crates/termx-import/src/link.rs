//! Une los bastiones: de "salta por X" a una posición en la lista de sesiones.

use termx_profiles::{Protocol, Settings};

use crate::{Imported, Warning, key_file, port_setting, warning};

/// Un salto tal como lo escribe el origen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JumpSpec {
    /// Sesión del mismo archivo (`Carpeta/nombre` o solo el nombre). Con ella, `port` y
    /// `user` son cambios sobre lo que la sesión guarda.
    pub session: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub key: Option<String>,
}

/// Sesión leída, con sus saltos aún sin resolver (del primero al más cercano al destino).
#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub name: String,
    pub folder: Vec<String>,
    pub settings: Settings,
    pub jumps: Vec<JumpSpec>,
    pub notes: String,
    pub warnings: Vec<Warning>,
    pub gateway: bool,
}

fn is_ssh(s: &Settings) -> bool {
    s.protocol.unwrap_or_default() == Protocol::Ssh
}

fn ssh_port(s: &Settings) -> u16 {
    s.port.unwrap_or(22)
}

fn same_host(s: &Settings, host: &str) -> bool {
    s.host
        .as_deref()
        .is_some_and(|h| h.eq_ignore_ascii_case(host))
}

/// Sesión SSH que ya sirve como este salto.
fn find(all: &[Imported], me: usize, spec: &JumpSpec) -> Option<usize> {
    let ssh = |i: &usize| *i != me && is_ssh(&all[*i].settings);
    if let Some(name) = &spec.session {
        let name = name.replace('\\', "/");
        let full = |i: &usize| {
            let s = &all[*i];
            let path = s
                .folder
                .iter()
                .chain([&s.name])
                .cloned()
                .collect::<Vec<_>>();
            path.join("/").eq_ignore_ascii_case(&name)
        };
        let short = |i: &usize| all[*i].name.eq_ignore_ascii_case(&name);
        let hit = (0..all.len())
            .filter(ssh)
            .find(full)
            .or_else(|| (0..all.len()).filter(ssh).find(short));
        if hit.is_some() {
            return hit;
        }
    }
    (0..all.len()).filter(ssh).find(|i| {
        let s = &all[*i].settings;
        same_host(s, &spec.host)
            && ssh_port(s) == spec.port.unwrap_or(22)
            && (spec.user.is_none() || spec.user == s.username)
    })
}

pub fn link(drafts: Vec<Draft>) -> Vec<Imported> {
    let mut pending: Vec<Vec<JumpSpec>> = Vec::with_capacity(drafts.len());
    let mut all: Vec<Imported> = drafts
        .into_iter()
        .map(|d| {
            pending.push(d.jumps);
            Imported {
                name: d.name,
                folder: d.folder,
                settings: d.settings,
                jump: None,
                notes: d.notes,
                warnings: d.warnings,
                gateway: d.gateway,
            }
        })
        .collect();

    // Copias de un bastión con otro usuario o puerto: heredan el salto del original.
    let mut copies: Vec<(usize, usize)> = Vec::new();
    // Primero los saltos directos; después las cadenas, que dependen de ellos.
    for chains in [false, true] {
        for me in 0..pending.len() {
            if pending[me].is_empty() || (pending[me].len() > 1) != chains {
                continue;
            }
            let mut prev = None;
            for (k, spec) in pending[me].iter().enumerate() {
                match hop(&mut all, &mut copies, me, spec, prev, k == 0) {
                    Some(i) => prev = Some(i),
                    None => {
                        let what = spec.session.clone().unwrap_or_else(|| spec.host.clone());
                        all[me].warnings.push(warning("jumpMissing", what));
                        prev = None;
                        break;
                    }
                }
            }
            all[me].jump = prev;
        }
    }
    for (copy, original) in copies {
        all[copy].jump = all[original].jump;
    }
    cut_cycles(&mut all);
    // A mitad de una cadena no se puede preguntar la contraseña: hay que guardarla antes.
    let targets: Vec<usize> = all.iter().filter_map(|s| s.jump).collect();
    for (i, s) in all.iter_mut().enumerate() {
        if s.settings.auth.is_none() && targets.contains(&i) {
            s.warnings.push(warning("jumpCredential", ""));
        }
    }
    all
}

/// Posición del salto, creando el bastión si no existe. `prev` = salto anterior de la cadena.
fn hop(
    all: &mut Vec<Imported>,
    copies: &mut Vec<(usize, usize)>,
    me: usize,
    spec: &JumpSpec,
    prev: Option<usize>,
    first: bool,
) -> Option<usize> {
    let hit = find(all, me, spec);
    if let Some(i) = hit
        && (first || all[i].jump == prev)
        && spec
            .user
            .as_ref()
            .is_none_or(|u| Some(u) == all[i].settings.username.as_ref())
        && spec.port.is_none_or(|p| p == ssh_port(&all[i].settings))
    {
        return Some(i);
    }
    // En una cadena `a,b`, `b` se alcanza a través de `a` aunque su sesión sea directa: copia.
    let (mut settings, name) = match hit {
        Some(i) => {
            let mut s = all[i].settings.clone();
            s.username = spec.user.clone().or(s.username);
            s.port = spec
                .port
                .map_or(s.port, |p| port_setting(Some(p), Protocol::Ssh));
            let name = match &spec.user {
                Some(u) => format!("{u}@{}", all[i].name),
                None => all[i].name.clone(),
            };
            (s, name)
        }
        None => {
            if spec.host.is_empty() {
                return None;
            }
            let settings = Settings {
                protocol: Some(Protocol::Ssh),
                host: Some(spec.host.clone()),
                port: port_setting(spec.port, Protocol::Ssh),
                username: spec.user.clone(),
                auth: spec.key.clone().map(key_file),
                ..Default::default()
            };
            (settings, spec.host.clone())
        }
    };
    settings.tunnels = None;
    let same = |s: &Imported| s.gateway && s.jump == prev && s.settings == settings;
    if let Some(i) = all.iter().position(same) {
        return Some(i);
    }
    let name = match prev {
        Some(p) => format!("{name} ({})", all[p].name),
        None => name,
    };
    all.push(Imported {
        name,
        folder: Vec::new(),
        settings,
        jump: prev,
        notes: String::new(),
        warnings: Vec::new(),
        gateway: true,
    });
    let new = all.len() - 1;
    if let Some(i) = hit
        && first
    {
        copies.push((new, i));
    }
    Some(new)
}

/// `a` por `b` y `b` por `a`: se corta en vez de crear sesiones que no conectan.
fn cut_cycles(all: &mut [Imported]) {
    for start in 0..all.len() {
        let (mut at, mut steps) = (start, 0);
        while let Some(next) = all[at].jump {
            steps += 1;
            if next == start || steps > all.len() {
                let name = all[next].name.clone();
                all[start].jump = None;
                all[start].warnings.push(warning("jumpCycle", name));
                break;
            }
            at = next;
        }
    }
}
