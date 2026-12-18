//! Reglas de las capas 1, 2 y 3. Todas las regex se compilan una sola vez
//! (`LazyLock`) y se aplican a líneas cortas: coste despreciable por paquete.

use std::sync::LazyLock;

use regex::Regex;

use crate::model::{ExecMode, NetOs, Vendor};

// ───────────────────────────── Capa 1: banner ─────────────────────────────

pub(crate) struct BannerRule {
    pattern: Regex,
    pub vendor: Vendor,
    pub os: NetOs,
    pub confidence: f32,
}

static BANNER_RULES: LazyLock<Vec<BannerRule>> = LazyLock::new(|| {
    let r = |p: &str, vendor, os, confidence| BannerRule {
        pattern: Regex::new(p).expect("regex de banner válida"),
        vendor,
        os,
        confidence,
    };
    vec![
        r(
            r"(?i)^SSH-[\d.]+-Cisco",
            Vendor::Cisco,
            NetOs::CiscoIos,
            0.7,
        ),
        r(
            r"(?i)^SSH-[\d.]+-HUAWEI",
            Vendor::Huawei,
            NetOs::HuaweiVrp,
            0.7,
        ),
        r(
            r"(?i)^SSH-[\d.]+-Comware",
            Vendor::HpComware,
            NetOs::Comware,
            0.7,
        ),
        r(
            r"(?i)^SSH-[\d.]+-ROSSSH",
            Vendor::MikroTik,
            NetOs::RouterOs,
            0.7,
        ),
        r(
            r"(?i)^SSH-[\d.]+-Forti",
            Vendor::Fortinet,
            NetOs::FortiOs,
            0.6,
        ),
        // OpenSSH/dropbear son pistas débiles: Junos, SR OS y AOS-CX también usan OpenSSH.
        r(
            r"(?i)^SSH-[\d.]+-OpenSSH.*(ubuntu|debian|raspbian|fedora|rhel|alpine)",
            Vendor::Linux,
            NetOs::Linux,
            0.5,
        ),
        r(
            r"(?i)^SSH-[\d.]+-(OpenSSH|dropbear)",
            Vendor::Linux,
            NetOs::Linux,
            0.25,
        ),
    ]
});

pub(crate) fn match_banner(banner: &str) -> Option<&'static BannerRule> {
    let banner = banner.trim();
    BANNER_RULES.iter().find(|r| r.pattern.is_match(banner))
}

// ───────────────────────────── Capa 2: prompt ─────────────────────────────

/// Familia sintáctica del prompt. Una familia puede corresponder a varios fabricantes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Linux,
    /// Cisco IOS/NX-OS, Aruba AOS-CX / ArubaOS-Switch.
    CiscoLike,
    /// Huawei VRP y HPE Comware.
    VrpLike,
    /// Prompt VRP8 con marcador `~`/`*` (commit en dos fases): solo Huawei.
    VrpHuawei,
    Junos,
    SrosClassic,
    SrosMd,
    RouterOs,
    FortiOs,
    /// Controladora inalámbrica Cisco AireOS: `(Cisco Controller) >`.
    CiscoWlc,
}

impl Family {
    /// Fabricantes compatibles, en orden de preferencia por defecto.
    pub fn candidates(self) -> &'static [Vendor] {
        match self {
            Family::Linux => &[Vendor::Linux],
            Family::CiscoLike => &[Vendor::Cisco, Vendor::HpAruba],
            Family::VrpLike => &[Vendor::Huawei, Vendor::HpComware],
            Family::VrpHuawei => &[Vendor::Huawei],
            Family::Junos => &[Vendor::Juniper],
            Family::SrosClassic | Family::SrosMd => &[Vendor::Nokia],
            Family::RouterOs => &[Vendor::MikroTik],
            Family::FortiOs => &[Vendor::Fortinet],
            Family::CiscoWlc => &[Vendor::Cisco],
        }
    }

    pub fn os_for(self, vendor: Vendor) -> NetOs {
        match (self, vendor) {
            (Family::SrosClassic, _) => NetOs::SrosClassic,
            (Family::SrosMd, _) => NetOs::SrosMdCli,
            (_, v) => default_os(v),
        }
    }
}

pub(crate) fn default_os(vendor: Vendor) -> NetOs {
    match vendor {
        Vendor::Unknown => NetOs::Unknown,
        Vendor::Linux => NetOs::Linux,
        Vendor::Cisco => NetOs::CiscoIos,
        Vendor::Huawei => NetOs::HuaweiVrp,
        Vendor::HpComware => NetOs::Comware,
        Vendor::HpAruba => NetOs::ArubaOs,
        Vendor::Juniper => NetOs::Junos,
        Vendor::Nokia => NetOs::SrosMdCli,
        Vendor::MikroTik => NetOs::RouterOs,
        Vendor::Fortinet => NetOs::FortiOs,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromptMatch {
    pub family: Family,
    pub mode: ExecMode,
    pub hostname: Option<String>,
}

struct PromptRule {
    family: Family,
    pattern: Regex,
    /// Decide el modo a partir de la captura y de la línea anterior al prompt.
    mode: fn(&regex::Captures<'_>, Option<&str>) -> ExecMode,
}

fn cap<'a>(c: &'a regex::Captures<'_>, name: &str) -> Option<&'a str> {
    c.name(name).map(|m| m.as_str())
}

/// El orden importa: de lo más específico a lo más genérico.
static PROMPT_RULES: LazyLock<Vec<PromptRule>> = LazyLock::new(|| {
    let r = |family, p: &str, mode| PromptRule {
        family,
        pattern: Regex::new(p).expect("regex de prompt válida"),
        mode,
    };
    vec![
        // MikroTik: [admin@MikroTik] >   |   [admin@MikroTik] /ip address>
        r(
            Family::RouterOs,
            r"^\[(?P<user>[^@\]\s]+)@(?P<host>[^\]]+)\]\s*(?P<path>/[^>]*)?>\s*$",
            |c, _| {
                if cap(c, "path").is_some() {
                    ExecMode::Config
                } else {
                    ExecMode::User
                }
            },
        ),
        // Nokia SR OS MD-CLI: A:admin@node-2#  (la línea anterior indica el contexto: [/] o *(ex)[/configure ...])
        r(
            Family::SrosMd,
            r"^\*?[AB]:(?P<user>[\w.\-]+)@(?P<host>[\w.\-]+)#\s*$",
            |_, prev| match prev {
                Some(p) if p.contains("[/configure") || p.trim_start().starts_with(['*', '(']) => {
                    ExecMode::Config
                }
                _ => ExecMode::Privileged,
            },
        ),
        // Nokia SR OS clásico: A:node-2#   |   *A:node-2>config>router#
        r(
            Family::SrosClassic,
            r"^\*?[AB]:(?P<host>[\w.\-]+)(?P<ctx>(?:>[\w\-]+(?:\s[\w\-.]+)*)*)#\s*$",
            |c, _| match cap(c, "ctx") {
                Some(ctx) if ctx.starts_with(">config") => ExecMode::Config,
                _ => ExecMode::Privileged,
            },
        ),
        // Juniper Junos: user@router>  |  user@router#  |  user@router:RE:0>
        r(
            Family::Junos,
            r"^(?P<user>[\w.\-]+)@(?P<host>[\w.\-]+)(?::[\w\-:]+)?(?P<sym>[>#])\s*$",
            |c, _| {
                if cap(c, "sym") == Some("#") {
                    ExecMode::Config
                } else {
                    ExecMode::User
                }
            },
        ),
        // Linux / Unix: alex@host:~$   |   [root@host ~]#   |   alex@mac ~ %
        r(
            Family::Linux,
            r"^\[?(?P<user>[\w.\-]+)@(?P<host>[\w.\-]+)(?:[:\s][^\]$#%]*)?\]?\s*(?P<sym>[$#%])\s*$",
            |c, _| {
                if cap(c, "sym") == Some("#") {
                    ExecMode::Privileged
                } else {
                    ExecMode::User
                }
            },
        ),
        // Linux sin usuario en el prompt (BusyBox/ash, Alpine): probe-01:~#  |  host:/etc$
        r(
            Family::Linux,
            r"^(?P<host>[A-Za-z][\w.\-]*):(?:~|/)[^\s#$]*\s?(?P<sym>[$#])\s*$",
            |c, _| {
                if cap(c, "sym") == Some("#") {
                    ExecMode::Privileged
                } else {
                    ExecMode::User
                }
            },
        ),
        // Prompt de dos líneas (Kali/zsh): la línea anterior es ┌──(user㉿host)-[~]
        r(Family::Linux, r"^└─+(?P<sym>[$#])\s*$", |c, _| {
            if cap(c, "sym") == Some("#") {
                ExecMode::Privileged
            } else {
                ExecMode::User
            }
        }),
        // Cisco AireOS (WLC): (Cisco Controller) >   |   (Cisco Controller) config>
        r(
            Family::CiscoWlc,
            r"^\((?P<host>[^()]+)\)\s(?P<ctx>[\w\-]+)?>\s*$",
            |c, _| {
                if cap(c, "ctx").is_some() {
                    ExecMode::Config
                } else {
                    ExecMode::User
                }
            },
        ),
        // FortiGate: FGT60E #   |   FGT60E (interface) #   |   FGT60E $ (solo lectura)
        r(
            Family::FortiOs,
            r"^(?P<host>[\w.\-]+)\s(?:\((?P<ctx>[\w.\-]+)\)\s)?[#$]\s*$",
            |c, _| {
                if cap(c, "ctx").is_some() {
                    ExecMode::Config
                } else {
                    ExecMode::Privileged
                }
            },
        ),
        // Huawei VRP8 (commit en dos fases): [~HUAWEI]  |  [*HUAWEI-GigabitEthernet0/0/1]
        r(
            Family::VrpHuawei,
            r"^\[[~*](?P<host>[^\[\]\s]+)\]\s*$",
            |_, _| ExecMode::Config,
        ),
        // Huawei VRP / HPE Comware, vista de usuario: <Huawei>
        r(
            Family::VrpLike,
            r"^<(?P<host>[A-Za-z0-9][^<>\s]*)>\s*$",
            |_, _| ExecMode::User,
        ),
        // Huawei VRP / HPE Comware, vista de sistema: [Huawei]  |  [Huawei-Vlanif10]
        r(
            Family::VrpLike,
            r"^\[(?P<host>[A-Za-z0-9][^\[\]\s@]*)\]\s*$",
            |_, _| ExecMode::Config,
        ),
        // Cisco IOS/NX-OS/ASA, IOS XR (RP/0/RSP0/CPU0:PE1#), Aruba AOS-CX y ArubaOS-Switch:
        // Router>  |  Router#  |  Router(config-if)#  |  HP-2920(vlan-10)#  |  ProCurve(eth-A1)#
        // Cualquier contexto entre paréntesis es configuración: Cisco usa (config-…) y
        // ArubaOS-Switch (vlan-10), (eth-A1)…
        r(
            Family::CiscoLike,
            r"^(?:RP/\d+/[\w]+/CPU\d+:)?(?P<host>[A-Za-z0-9][\w.\-/:]*)(?:\((?P<ctx>[^()]+)\))?(?P<sym>[>#])\s*$",
            |c, _| match (cap(c, "ctx"), cap(c, "sym")) {
                (Some(_), _) => ExecMode::Config,
                (_, Some("#")) => ExecMode::Privileged,
                _ => ExecMode::User,
            },
        ),
    ]
});

/// Vistas VRP/Comware que se añaden al hostname: `[PE-HW-01-GigabitEthernet0/0/1]`.
const VRP_CONTEXTS: &[&str] = &[
    "gigabitethernet",
    "xgigabitethernet",
    "25ge",
    "40ge",
    "100ge",
    "ten-gigabitethernet",
    "eth-trunk",
    "bridge-aggregation",
    "route-aggregation",
    "vlanif",
    "vlan-interface",
    "vlan",
    "loopback",
    "nullo",
    "tunnel",
    "meth",
    "m-gigabitethernet",
    "ui-vty",
    "ui-console",
    "aaa",
    "bgp",
    "ospf",
    "isis",
    "rip",
    "acl",
    "rsa",
    "luser",
    "radius",
    "hwtacacs",
    "vpn-instance",
    "route-policy",
    "qos",
    "traffic",
    "mpls",
    "lldp",
    "stp",
    "ntp",
    "snmp",
    "ssh",
    "telnet",
];

/// Quita el sufijo de vista VRP si se reconoce (si no, devuelve el texto completo).
pub(crate) fn strip_vrp_context(raw: &str) -> &str {
    let lower = raw.to_ascii_lowercase();
    lower
        .match_indices('-')
        .find(|(i, _)| VRP_CONTEXTS.iter().any(|k| lower[i + 1..].starts_with(k)))
        .map_or(raw, |(i, _)| &raw[..i])
}

pub(crate) fn match_prompt(line: &str, prev: Option<&str>) -> Option<PromptMatch> {
    let line = line.trim_start();
    // `[edit]` es la línea de contexto de Junos, no una vista de sistema VRP.
    if line.starts_with("[edit") {
        return None;
    }
    PROMPT_RULES.iter().find_map(|rule| {
        rule.pattern.captures(line).map(|c| {
            let hostname = cap(&c, "host").map(|h| match rule.family {
                // En vista de sistema VRP el nombre viene con el contexto: [Core-SW-Vlanif10]
                Family::VrpLike | Family::VrpHuawei if line.starts_with('[') => {
                    strip_vrp_context(h).to_string()
                }
                _ => h.to_string(),
            });
            let hostname = hostname.or_else(|| {
                // Kali: ┌──(kali㉿kali)-[~]
                let prev = prev?;
                let (_, rest) = prev.split_once('㉿')?;
                rest.split(')').next().map(str::to_string)
            });
            PromptMatch {
                family: rule.family,
                mode: (rule.mode)(&c, prev),
                hostname,
            }
        })
    })
}

// ─────────────────────── Capa 3: errores de sintaxis ──────────────────────

pub(crate) struct ErrorRule {
    pattern: Regex,
    pub vendor: Vendor,
}

static ERROR_RULES: LazyLock<Vec<ErrorRule>> = LazyLock::new(|| {
    let r = |p: &str, vendor| ErrorRule {
        pattern: Regex::new(p).expect("regex de error válida"),
        vendor,
    };
    vec![
        r(
            r"^\s*(ERROR: )?% Invalid input detected at '\^' marker",
            Vendor::Cisco,
        ),
        r(r#"^\s*% Ambiguous command:\s+""#, Vendor::Cisco),
        r(
            r"^\s*Error:\s?(Unrecognized command|Wrong parameter|Incomplete command|Too many parameters|Ambiguous command) found at '\^' position",
            Vendor::Huawei,
        ),
        r(
            r"^\s*% (Unrecognized command|Wrong parameter|Incomplete command|Too many parameters|Ambiguous command) found at '\^' position",
            Vendor::HpComware,
        ),
        r(r"^\s*(% )?Invalid input: ", Vendor::HpAruba),
        r(
            r"^\s*(syntax error, expecting|unknown command\.|error: syntax error)",
            Vendor::Juniper,
        ),
        r(
            r"^\s*(Error: Bad command\.|MINOR: [A-Z_]+ #\d+)",
            Vendor::Nokia,
        ),
        r(
            r"(bad command name|syntax error|expected end of command) .*\(line \d+ column \d+\)",
            Vendor::MikroTik,
        ),
        r(
            r"^\s*(Unknown action \d+|Command fail\. Return code -?\d+|command parse error before ')",
            Vendor::Fortinet,
        ),
        r(
            r"(: command not found$|^-?\w+: \S+: not found$)",
            Vendor::Linux,
        ),
    ]
});

pub(crate) fn match_error(line: &str) -> Option<Vendor> {
    ERROR_RULES
        .iter()
        .find(|r| r.pattern.is_match(line))
        .map(|r| r.vendor)
}

// ──────────── Capa 2b: textos de bienvenida (MOTD), `show version` y avisos ────────────

/// Frases que solo imprime un fabricante (o un par de ellos): el MOTD de login, la salida
/// de `show version`/`display version` o el aviso al entrar en configuración. Cada regla
/// da una lista de fabricantes; la familia del prompt elige dentro de ella.
pub(crate) struct TextRule {
    pattern: Regex,
    pub vendors: &'static [Vendor],
}

static TEXT_RULES: LazyLock<Vec<TextRule>> = LazyLock::new(|| {
    let r = |p: &str, vendors| TextRule {
        pattern: Regex::new(p).expect("regex de texto válida"),
        vendors,
    };
    use Vendor::*;
    vec![
        r(
            r"Cisco (IOS|IOS XE|IOS XR|Nexus Operating System|Adaptive Security Appliance) Software|Cisco NX-OS|^Enter configuration commands, one per line\.",
            &[Cisco],
        ),
        r(
            r"Huawei Technologies|Huawei Versatile Routing Platform|^Enter system view, return user view with |^Info: The max number of VTY users",
            &[Huawei],
        ),
        r(
            r"New H3C Technologies|(HPE|H3C) Comware|Comware Software|^System View: return to User View with Ctrl\+Z",
            &[HpComware],
        ),
        r(
            r"ArubaOS-CX|ArubaOS-Switch|ProCurve|^(Aruba|HP) J[0-9A-Z]{4,6} |^Software revision [A-Z]{1,2}\.\d{2}\.",
            &[HpAruba],
        ),
        // Copyright de HPE: Comware o Aruba según la familia del prompt.
        r(
            r"Hewlett Packard Enterprise Development LP",
            &[HpComware, HpAruba],
        ),
        r(
            r"^--- JUNOS \d|JUNOS (Software Release|Base OS)|^\{(master|backup|linecard|primary|secondary):\d+\}$|^Entering configuration mode$",
            &[Juniper],
        ),
        r(
            r"^TiMOS-|Nokia 7[0-9]{3} |SR OS Software|Copyright \(c\) Nokia|^INFO: CLI #\d+",
            &[Nokia],
        ),
        r(r"MikroTik RouterOS", &[MikroTik]),
        r(r"FortiGate|FortiOS|^current vf=", &[Fortinet]),
        r(
            r"^Welcome to (Ubuntu|Debian|Fedora|Alpine)|Debian GNU/Linux|Red Hat Enterprise Linux",
            &[Linux],
        ),
    ]
});

pub(crate) fn match_text(line: &str) -> Option<&'static [Vendor]> {
    TEXT_RULES
        .iter()
        .find(|r| r.pattern.is_match(line.trim()))
        .map(|r| r.vendors)
}
