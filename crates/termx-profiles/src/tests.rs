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
    assert!(r.logging);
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
