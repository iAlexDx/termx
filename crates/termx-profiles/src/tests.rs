use super::*;
use termx_fingerprint::{NetOs, Vendor};

/// Clientes/ACME (usuario netops, credencial de bóveda, logging)
///   ├─ Core (legacy, puerto 2222)
///   │   └─ rt-core-01 (host)
///   └─ sw-acceso-01 (host + usuario propio)
/// lab-linux (raíz)
fn sample() -> (ProfileStore, [NodeId; 5]) {
    let mut s = ProfileStore::default();
    let clientes = s
        .add(None, NodeKind::Folder, "Clientes", Settings::default())
        .unwrap();
    let acme = s
        .add(
            Some(&clientes),
            NodeKind::Folder,
            "ACME",
            Settings {
                username: Some("netops".into()),
                auth: Some(AuthSetting::Vault {
                    credential_id: "cred-acme".into(),
                }),
                logging: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let core = s
        .add(
            Some(&acme),
            NodeKind::Folder,
            "Core",
            Settings {
                legacy_algorithms: Some(true),
                port: Some(2222),
                device: Some(ManualHint {
                    vendor: Vendor::Cisco,
                    os: NetOs::CiscoIos,
                    force: false,
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let rt = s
        .add(
            Some(&core),
            NodeKind::Session,
            "rt-core-01",
            Settings {
                host: Some("10.0.0.1".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let sw = s
        .add(
            Some(&acme),
            NodeKind::Session,
            "sw-acceso-01",
            Settings {
                host: Some("10.0.1.10".into()),
                username: Some("admin".into()),
                ..Default::default()
            },
        )
        .unwrap();
    s.add(
        None,
        NodeKind::Session,
        "lab-linux",
        Settings {
            host: Some("192.168.56.10".into()),
            ..Default::default()
        },
    )
    .unwrap();
    (s, [clientes, acme, core, rt, sw])
}

#[test]
fn nearest_value_wins_and_sources_are_reported() {
    let (s, [_, acme, core, rt, sw]) = sample();
    let r = s.resolve(&rt).unwrap();
    assert_eq!(r.host, "10.0.0.1");
    assert_eq!(r.port, 2222);
    assert_eq!(r.username.as_deref(), Some("netops"));
    assert!(r.legacy_algorithms);
    assert_eq!(r.logging, Some(true));
    assert_eq!(r.device.unwrap().vendor, Vendor::Cisco);
    assert_eq!(
        r.auth,
        AuthSetting::Vault {
            credential_id: "cred-acme".into()
        }
    );
    assert_eq!(r.path, vec!["Clientes", "ACME", "Core"]);
    assert_eq!(r.sources["host"], Source::Own);
    assert_eq!(
        r.sources["port"],
        Source::Inherited {
            node_id: core.clone(),
            name: "Core".into()
        }
    );
    assert_eq!(
        r.sources["username"],
        Source::Inherited {
            node_id: acme,
            name: "ACME".into()
        }
    );
    assert_eq!(r.sources["autoReconnect"], Source::Default);

    let r = s.resolve(&sw).unwrap();
    assert_eq!(r.username.as_deref(), Some("admin"), "lo propio gana");
    assert_eq!(r.port, 22, "Core no es ancestro de sw-acceso-01");
    assert!(!r.legacy_algorithms);
    assert_eq!(r.term, "xterm-256color");
    assert_eq!(r.keepalive_secs, 30);
}

#[test]
fn session_without_host_fails_to_resolve() {
    let mut s = ProfileStore::default();
    let id = s
        .add(None, NodeKind::Session, "vacía", Settings::default())
        .unwrap();
    assert!(matches!(s.resolve(&id), Err(ProfileError::MissingHost)));
}

#[test]
fn sessions_cannot_contain_children_and_names_are_required() {
    let (mut s, [_, _, _, rt, _]) = sample();
    assert!(matches!(
        s.add(Some(&rt), NodeKind::Session, "x", Settings::default()),
        Err(ProfileError::ParentNotFolder)
    ));
    assert!(matches!(
        s.add(None, NodeKind::Folder, "   ", Settings::default()),
        Err(ProfileError::EmptyName)
    ));
}

#[test]
fn move_changes_inheritance_and_rejects_cycles() {
    let (mut s, [clientes, acme, core, rt, _]) = sample();
    s.move_node(&rt, None, Some(0)).unwrap();
    let r = s.resolve(&rt).unwrap();
    assert_eq!(r.port, 22);
    assert!(r.path.is_empty());
    assert_eq!(
        s.children(None).next().unwrap().id,
        rt,
        "insertado al principio"
    );

    assert!(matches!(
        s.move_node(&clientes, Some(&core), None),
        Err(ProfileError::Cycle)
    ));
    assert!(matches!(
        s.move_node(&acme, Some(&acme), None),
        Err(ProfileError::Cycle)
    ));
    s.move_node(&core, Some(&clientes), None).unwrap();
    let order: Vec<_> = s
        .children(Some(&clientes))
        .map(|n| n.name.clone())
        .collect();
    assert_eq!(order, vec!["ACME", "Core"]);
}

#[test]
fn remove_folder_removes_descendants() {
    let (mut s, [_, acme, _, rt, _]) = sample();
    assert_eq!(s.remove(&acme).unwrap(), 4);
    assert!(s.get(&rt).is_none());
    assert_eq!(s.nodes().len(), 2);
}

#[test]
fn duplicate_folder_copies_subtree_with_new_ids() {
    let (mut s, [_, _, core, _, _]) = sample();
    let before = s.nodes().len();
    let copy = s.duplicate(&core).unwrap();
    assert_eq!(s.nodes().len(), before + 2);
    assert_eq!(s.get(&copy).unwrap().name, "Core (copia)");
    let child = s.children(Some(&copy)).next().unwrap();
    assert_eq!(child.name, "rt-core-01");
    let r = s.resolve(&child.id).unwrap();
    assert_eq!(r.port, 2222, "la copia hereda de la carpeta copiada");
}

#[test]
fn search_ranks_name_host_and_path() {
    let (s, [_, _, _, rt, sw]) = sample();
    let hits = s.search("rtcore", 10);
    assert_eq!(hits[0].id, rt);
    let hits = s.search("10.0.1", 10);
    assert_eq!(hits[0].id, sw);
    let hits = s.search("acme", 10);
    assert_eq!(hits.len(), 2, "coincide por carpeta");
    assert!(s.search("zzz", 10).is_empty());
    assert_eq!(s.search("", 2).len(), 2, "vacío = todas, con límite");
}

#[test]
fn save_and_load_roundtrip() {
    let (s, [_, _, _, rt, _]) = sample();
    let dir = std::env::temp_dir().join(format!("termx-profiles-{}", s.new_id()));
    let path = dir.join("profiles.json");
    assert_eq!(ProfileStore::load(&path).unwrap(), ProfileStore::default());
    s.save(&path).unwrap();
    let loaded = ProfileStore::load(&path).unwrap();
    assert_eq!(loaded, s);
    assert_eq!(loaded.resolve(&rt).unwrap().host, "10.0.0.1");
    let json = std::fs::read_to_string(&path).unwrap();
    assert!(json.contains("\"credentialId\": \"cred-acme\""));
    assert!(
        !json.contains("\"host\": null"),
        "solo se guarda lo definido"
    );
}

// ───────────── Fase 2: protocolo, bastiones, túneles y serie ─────────────

fn session(s: &mut ProfileStore, parent: Option<&str>, name: &str, settings: Settings) -> NodeId {
    s.add(parent, NodeKind::Session, name, settings).unwrap()
}

fn host(h: &str) -> Settings {
    Settings {
        host: Some(h.into()),
        ..Default::default()
    }
}

#[test]
fn protocol_sets_default_port_and_serial_needs_no_host() {
    let mut s = ProfileStore::default();
    let telnet = session(
        &mut s,
        None,
        "switch viejo",
        Settings {
            protocol: Some(Protocol::Telnet),
            ..host("10.0.0.9")
        },
    );
    let r = s.resolve(&telnet).unwrap();
    assert_eq!((r.protocol, r.port), (Protocol::Telnet, 23));

    let serial = session(
        &mut s,
        None,
        "consola",
        Settings {
            protocol: Some(Protocol::Serial),
            ..Default::default()
        },
    );
    assert!(matches!(
        s.resolve(&serial),
        Err(ProfileError::MissingSerialPort)
    ));
    let mut settings = s.get(&serial).unwrap().settings.clone();
    settings.serial = Some(SerialSettings {
        port: "/dev/ttyUSB0".into(),
        ..Default::default()
    });
    s.update(&serial, "consola", settings, String::new())
        .unwrap();
    let r = s.resolve(&serial).unwrap();
    assert_eq!(r.host, "");
    assert_eq!(r.serial.unwrap().baud_rate, 9600);
}

#[test]
fn jump_chain_is_inherited_ordered_and_breakable() {
    let mut s = ProfileStore::default();
    let edge = session(&mut s, None, "bastion-edge", host("203.0.113.10"));
    let inner = session(
        &mut s,
        None,
        "bastion-dc",
        Settings {
            jump: Some(edge.clone()),
            ..host("10.10.0.5")
        },
    );
    let dc = s
        .add(
            None,
            NodeKind::Folder,
            "DC",
            Settings {
                jump: Some(inner.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let rt = session(&mut s, Some(&dc), "rt-01", host("10.20.0.1"));
    let direct = session(
        &mut s,
        Some(&dc),
        "oob",
        Settings {
            jump: Some(String::new()),
            ..host("192.0.2.1")
        },
    );

    let r = s.resolve(&rt).unwrap();
    assert_eq!(r.jump.as_deref(), Some(inner.as_str()));
    assert!(matches!(r.sources["jump"], Source::Inherited { .. }));
    let chain: Vec<_> = s
        .resolve_jumps(&rt)
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    assert_eq!(
        chain,
        ["bastion-edge", "bastion-dc"],
        "del primero al último salto"
    );
    assert!(
        s.resolve_jumps(&direct).unwrap().is_empty(),
        "\"\" corta la herencia"
    );
    // El propio bastión hereda de la raíz: no se apunta a sí mismo.
    assert!(s.resolve_jumps(&edge).unwrap().is_empty());
}

#[test]
fn jump_errors() {
    let mut s = ProfileStore::default();
    let a = session(&mut s, None, "a", host("a"));
    let b = session(
        &mut s,
        None,
        "b",
        Settings {
            jump: Some(a.clone()),
            ..host("b")
        },
    );
    // Ciclo a → b → a
    let mut sa = s.get(&a).unwrap().settings.clone();
    sa.jump = Some(b.clone());
    s.update(&a, "a", sa, String::new()).unwrap();
    assert!(matches!(
        s.resolve_jumps(&b),
        Err(ProfileError::JumpCycle(_))
    ));

    // Bastión Telnet
    let t = session(
        &mut s,
        None,
        "t",
        Settings {
            protocol: Some(Protocol::Telnet),
            ..host("t")
        },
    );
    let via_t = session(
        &mut s,
        None,
        "via-t",
        Settings {
            jump: Some(t),
            ..host("x")
        },
    );
    assert!(matches!(
        s.resolve_jumps(&via_t),
        Err(ProfileError::JumpNotSsh(_))
    ));

    // Bastión borrado
    let gone = session(&mut s, None, "gone", host("g"));
    let orphan = session(
        &mut s,
        None,
        "orphan",
        Settings {
            jump: Some(gone.clone()),
            ..host("o")
        },
    );
    s.remove(&gone).unwrap();
    assert!(matches!(
        s.resolve_jumps(&orphan),
        Err(ProfileError::JumpMissing(_))
    ));
}

#[test]
fn tunnels_are_validated_and_inherited() {
    let mut s = ProfileStore::default();
    let web = TunnelSpec {
        kind: TunnelKind::Local,
        bind_addr: String::new(),
        bind_port: 8443,
        dest_host: "10.0.0.5".into(),
        dest_port: 443,
    };
    let folder = s
        .add(
            None,
            NodeKind::Folder,
            "Lab",
            Settings {
                tunnels: Some(vec![web.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let rt = session(&mut s, Some(&folder), "rt", host("r"));
    assert_eq!(s.resolve(&rt).unwrap().tunnels, std::slice::from_ref(&web));

    let bad = TunnelSpec {
        dest_host: String::new(),
        ..web.clone()
    };
    let err = s
        .add(
            None,
            NodeKind::Session,
            "x",
            Settings {
                tunnels: Some(vec![bad]),
                ..host("x")
            },
        )
        .err()
        .unwrap();
    assert!(matches!(err, ProfileError::InvalidTunnel(_)));
    let socks = TunnelSpec {
        kind: TunnelKind::Dynamic,
        bind_addr: String::new(),
        bind_port: 1080,
        dest_host: String::new(),
        dest_port: 0,
    };
    assert!(socks.validate().is_ok());
    // JSON estable para la UI.
    let json = serde_json::to_value(&socks).unwrap();
    assert_eq!(json["kind"], "dynamic");
    assert_eq!(json["bindPort"], 1080);
}

#[test]
fn log_settings_inherit_field_by_field() {
    let mut s = ProfileStore::default();
    let folder = s
        .add(
            None,
            NodeKind::Folder,
            "ACME",
            Settings {
                log_file_name: Some("%f/%n_%Y%m%d.log".into()),
                log_name_rewrite: Some(NameRewrite {
                    pattern: r"\.acme\.com$".into(),
                    replace: String::new(),
                }),
                log_timestamps: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    let own = s
        .add(
            Some(&folder),
            NodeKind::Session,
            "rt01",
            Settings {
                host: Some("rt01.acme.com".into()),
                log_timestamps: Some(true),
                log_raw: Some(true),
                // Patrón vacío: esta sesión no usa la regex de la carpeta.
                log_name_rewrite: Some(NameRewrite::default()),
                ..Default::default()
            },
        )
        .unwrap();
    let plain = s
        .add(
            None,
            NodeKind::Session,
            "lab",
            Settings {
                host: Some("lab".into()),
                ..Default::default()
            },
        )
        .unwrap();

    let r = s.resolve(&own).unwrap();
    assert_eq!(r.log.file_name.as_deref(), Some("%f/%n_%Y%m%d.log"));
    assert_eq!(r.log.timestamps, Some(true));
    assert_eq!(r.log.raw, Some(true));
    assert_eq!(r.log.name_rewrite, Some(NameRewrite::default()));
    assert_eq!(
        r.log.notes, None,
        "lo que nadie fija viene del ajuste global"
    );
    assert!(matches!(r.sources["logFileName"], Source::Inherited { .. }));
    assert_eq!(r.sources["logRaw"], Source::Own);
    assert_eq!(r.sources["logNotes"], Source::Default);

    let r = s.resolve(&plain).unwrap();
    assert_eq!(r.logging, None);
    assert_eq!(r.log, LogOverrides::default());
}

fn proxy(kind: ProxyKind, host: &str) -> Option<ProxySetting> {
    Some(ProxySetting {
        kind,
        host: host.into(),
        port: 1080,
        credential_id: None,
    })
}

#[test]
fn proxy_is_inherited_breakable_and_validated() {
    let mut s = ProfileStore::default();
    let dc = s
        .add(
            None,
            NodeKind::Folder,
            "DC",
            Settings {
                proxy: proxy(ProxyKind::Socks5, "proxy.corp"),
                ..Default::default()
            },
        )
        .unwrap();
    let rt = session(&mut s, Some(&dc), "rt-01", host("10.20.0.1"));
    let direct = session(
        &mut s,
        Some(&dc),
        "directo",
        Settings {
            proxy: proxy(ProxyKind::None, ""),
            ..host("192.0.2.1")
        },
    );
    let r = s.resolve(&rt).unwrap();
    assert_eq!(r.proxy, proxy(ProxyKind::Socks5, "proxy.corp"));
    assert!(matches!(r.sources["proxy"], Source::Inherited { .. }));
    assert_eq!(s.resolve(&direct).unwrap().proxy, None, "corta la herencia");

    for (host, port) in [("", 1080), ("a b", 1080), ("proxy.corp", 0)] {
        let bad = Settings {
            proxy: Some(ProxySetting {
                kind: ProxyKind::Http,
                host: host.into(),
                port,
                credential_id: None,
            }),
            ..Default::default()
        };
        let err = s.add(None, NodeKind::Folder, "mal", bad).unwrap_err();
        assert!(matches!(err, ProfileError::InvalidProxy), "{host}:{port}");
    }
}

#[test]
fn first_bastion_uses_the_session_proxy_unless_it_says_otherwise() {
    let mut s = ProfileStore::default();
    let silent = session(&mut s, None, "bastion", host("203.0.113.1"));
    let direct = session(
        &mut s,
        None,
        "bastion-directo",
        Settings {
            proxy: proxy(ProxyKind::None, ""),
            ..host("203.0.113.2")
        },
    );
    let via = |jump: &NodeId| Settings {
        jump: Some(jump.clone()),
        proxy: proxy(ProxyKind::Http, "proxy.corp"),
        ..host("10.0.0.1")
    };
    let a = session(&mut s, None, "a", via(&silent));
    let b = session(&mut s, None, "b", via(&direct));
    assert_eq!(
        s.resolve_jumps(&a).unwrap()[0].proxy,
        proxy(ProxyKind::Http, "proxy.corp")
    );
    assert_eq!(s.resolve_jumps(&b).unwrap()[0].proxy, None);
}

#[test]
fn auth_json_is_stable_and_reads_older_files() {
    // Un archivo anterior a los certificados.
    let old = r#"{"kind":"keyFile","path":"~/.ssh/id","passphraseCredentialId":null}"#;
    let auth: AuthSetting = serde_json::from_str(old).unwrap();
    assert!(matches!(
        auth,
        AuthSetting::KeyFile {
            certificate_path: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_string(&auth).unwrap(), old);

    let agent = AuthSetting::Agent {
        socket: None,
        fingerprint: Some("SHA256:abc".into()),
    };
    let json = serde_json::to_string(&agent).unwrap();
    assert_eq!(json, r#"{"kind":"agent","fingerprint":"SHA256:abc"}"#);
    assert_eq!(serde_json::from_str::<AuthSetting>(&json).unwrap(), agent);
}

#[test]
fn import_crea_carpetas_enlaza_bastiones_y_es_todo_o_nada() {
    let (mut s, ids) = sample();
    let host = |h: &str| Settings {
        host: Some(h.into()),
        ..Default::default()
    };
    let before = s.nodes().len();
    let items = vec![
        ImportItem {
            name: "pe-01".into(),
            folder: vec!["clientes".into(), "Nuevo".into()],
            settings: host("10.0.0.1"),
            notes: "rack 4".into(),
            jump_item: Some(1),
            ..Default::default()
        },
        ImportItem {
            name: "puerta".into(),
            folder: vec!["Clientes".into(), "NUEVO".into()],
            settings: host("10.0.0.2"),
            ..Default::default()
        },
        ImportItem {
            name: "renombrada".into(),
            settings: host("10.0.0.3"),
            update_id: Some(ids[4].clone()),
            ..Default::default()
        },
    ];
    assert_eq!(s.import(None, items.clone()).unwrap(), (2, 1));
    // Dos sesiones y una sola carpeta nueva: «clientes» ya existía.
    assert_eq!(s.nodes().len(), before + 3);
    let pe = s.nodes().iter().find(|n| n.name == "pe-01").unwrap();
    assert_eq!(pe.notes, "rack 4");
    let chain = s.resolve_jumps(&pe.id).unwrap();
    assert_eq!(chain[0].path, ["Clientes", "Nuevo"]);
    assert_eq!(chain[0].name, "puerta");
    assert_eq!(s.get(&ids[4]).unwrap().name, "renombrada");

    let mut bad = items;
    bad[1].name = " ".into();
    let snapshot = s.clone();
    assert!(s.import(None, bad).is_err());
    assert_eq!(s, snapshot);
}
