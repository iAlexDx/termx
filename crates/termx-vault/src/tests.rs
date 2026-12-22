use super::*;

fn temp_path() -> PathBuf {
    std::env::temp_dir()
        .join(format!(
            "termx-vault-{}-{}",
            std::process::id(),
            hex(&random_bytes::<6>())
        ))
        .join("vault.json")
}

fn pw(label: &str, password: &str) -> CredentialInput {
    CredentialInput {
        label: label.into(),
        username: Some("admin".into()),
        note: None,
        secret: Secret::password(password),
    }
}

#[test]
fn create_insert_reopen() {
    let path = temp_path();
    let mut v = Vault::create(&path, "maestra", KdfParams::fast_insecure()).unwrap();
    let id = v.insert(pw("core", "s3creto")).unwrap();
    let key_id = v
        .insert(CredentialInput {
            label: "llave lab".into(),
            username: None,
            note: Some("ssh-ed25519 SHA256:abc".into()),
            secret: Secret::private_key("-----BEGIN OPENSSH PRIVATE KEY-----", Some("".into())),
        })
        .unwrap();
    drop(v);

    let v = Vault::open(&path, "maestra").unwrap();
    let list = v.list();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].label, "core", "ordenado por etiqueta");
    match &v.get(&id).unwrap().secret {
        Secret::Password { password } => assert_eq!(password.as_str(), "s3creto"),
        other => panic!("{other:?}"),
    }
    match &v.get(&key_id).unwrap().secret {
        Secret::PrivateKey { passphrase, .. } => {
            assert!(passphrase.is_none(), "passphrase vacía = ninguna")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn file_never_contains_plaintext() {
    let path = temp_path();
    let mut v = Vault::create(&path, "maestra", KdfParams::fast_insecure()).unwrap();
    v.insert(pw("router-core-01", "SuperSecreto123")).unwrap();
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("SuperSecreto123"));
    assert!(
        !raw.contains("router-core-01"),
        "las etiquetas también van cifradas"
    );
    assert!(raw.contains("argon2id"));
}

#[test]
fn wrong_password_and_tampering_fail() {
    let path = temp_path();
    let mut v = Vault::create(&path, "maestra", KdfParams::fast_insecure()).unwrap();
    v.insert(pw("a", "b")).unwrap();
    drop(v);
    assert!(matches!(
        Vault::open(&path, "otra"),
        Err(VaultError::WrongPassword)
    ));

    // Bajar el coste de Argon2 en la cabecera invalida el archivo (va en el AAD).
    let raw = std::fs::read_to_string(&path).unwrap();
    let tampered = raw.replace("\"iterations\": 1", "\"iterations\": 2");
    assert_ne!(raw, tampered);
    std::fs::write(&path, tampered).unwrap();
    assert!(matches!(
        Vault::open(&path, "maestra"),
        Err(VaultError::WrongPassword)
    ));
}

#[test]
fn nonce_changes_on_every_save() {
    let path = temp_path();
    let v = Vault::create(&path, "maestra", KdfParams::fast_insecure()).unwrap();
    let first: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v.save().unwrap();
    let second: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_ne!(first["nonce"], second["nonce"]);
    assert_eq!(first["kdf"]["salt"], second["kdf"]["salt"]);
}

#[test]
fn update_remove_and_change_master() {
    let path = temp_path();
    let mut v = Vault::create(&path, "vieja", KdfParams::fast_insecure()).unwrap();
    let id = v.insert(pw("a", "1")).unwrap();
    v.update(&id, pw("a2", "2")).unwrap();
    v.rename(&id, "a3".into(), None).unwrap();
    let id2 = v.insert(pw("b", "x")).unwrap();
    v.remove(&id2).unwrap();
    assert!(matches!(
        v.remove(&id2),
        Err(VaultError::NoSuchCredential(_))
    ));
    v.change_master_password("nueva").unwrap();
    drop(v);

    assert!(matches!(
        Vault::open(&path, "vieja"),
        Err(VaultError::WrongPassword)
    ));
    let v = Vault::open(&path, "nueva").unwrap();
    let c = v.get(&id).unwrap();
    assert_eq!(c.label, "a3");
    assert_eq!(c.username, None);
    assert!(matches!(&c.secret, Secret::Password { password } if password.as_str() == "2"));
    assert_eq!(v.list().len(), 1);
}

#[test]
fn create_refuses_existing_and_empty() {
    let path = temp_path();
    assert!(matches!(
        Vault::create(&path, "", KdfParams::fast_insecure()),
        Err(VaultError::EmptyPassword)
    ));
    Vault::create(&path, "m", KdfParams::fast_insecure()).unwrap();
    assert!(Vault::exists(&path));
    assert!(matches!(
        Vault::create(&path, "m", KdfParams::fast_insecure()),
        Err(VaultError::AlreadyExists(_))
    ));
    assert!(matches!(
        Vault::open(temp_path(), "m"),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn debug_hides_secrets() {
    let s = Secret::password("hunter2");
    assert_eq!(format!("{s:?}"), "Password(***)");
}

#[cfg(unix)]
#[test]
fn file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let path = temp_path();
    Vault::create(&path, "m", KdfParams::fast_insecure()).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn default_params_meet_owasp_minimum() {
    let p = KdfParams::default();
    assert!(p.memory_kib >= 19 * 1024 && p.iterations >= 2);
}

#[test]
fn exportacion_portable_fusiona_sin_borrar() {
    let fast = KdfParams::fast_insecure();
    let mut a = Vault::create(temp_path(), "maestra-a", fast).unwrap();
    let core = a.insert(pw("core", "s3creto")).unwrap();
    let edge = a.insert(pw("edge", "otra")).unwrap();
    let file = a.export_portable("frase de exportación", fast).unwrap();

    // En claro solo van la fecha y el número; nunca etiquetas ni secretos.
    let text = String::from_utf8(file.clone()).unwrap();
    assert!(!text.contains("s3creto") && !text.contains("core"));
    let header = export_header(&file).unwrap();
    assert_eq!(header.count, 2);

    // Otro equipo, otra maestra, con una credencial propia.
    let mut b = Vault::create(temp_path(), "maestra-b", fast).unwrap();
    let mine = b.insert(pw("mía", "local")).unwrap();
    assert!(matches!(
        b.import_portable(&file, "mal"),
        Err(VaultError::WrongPassword)
    ));
    let r = b.import_portable(&file, "frase de exportación").unwrap();
    assert_eq!((r.added, r.updated, r.unchanged), (2, 0, 0));
    assert_eq!(b.list().len(), 3);
    assert!(b.get(&mine).is_some());
    let Secret::Password { password } = &b.get(&core).unwrap().secret else {
        panic!("tipo")
    };
    assert_eq!(password.as_str(), "s3creto");
    // Sobrevive al reabrir con la maestra de B.
    let path_b = b.path().to_path_buf();
    drop(b);
    let mut b = Vault::open(&path_b, "maestra-b").unwrap();

    // Importar otra vez: nada cambia.
    let r = b.import_portable(&file, "frase de exportación").unwrap();
    assert_eq!((r.added, r.updated, r.unchanged), (0, 0, 2));

    // A cambia `edge` después: al reimportar gana la más reciente.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    a.update(&edge, pw("edge", "rotada")).unwrap();
    let file2 = a.export_portable("frase de exportación", fast).unwrap();
    let r = b.import_portable(&file2, "frase de exportación").unwrap();
    assert_eq!((r.added, r.updated, r.unchanged), (0, 1, 1));

    // Alterar la cabecera (p. ej. el número) invalida el archivo.
    let tampered = text.replace("\"count\": 2", "\"count\": 3");
    assert!(matches!(
        b.import_portable(tampered.as_bytes(), "frase de exportación"),
        Err(VaultError::WrongPassword)
    ));
    // Un archivo de bóveda normal no es una exportación.
    let raw = std::fs::read(&path_b).unwrap();
    assert!(matches!(export_header(&raw), Err(VaultError::NotAnExport)));
}

#[test]
fn certificate_is_replaced_without_touching_the_key() {
    let path = temp_path();
    let mut v = Vault::create(&path, "maestra", KdfParams::fast_insecure()).unwrap();
    let password = v.insert(pw("core", "x")).unwrap();
    let key = v
        .insert(CredentialInput {
            label: "llave".into(),
            username: None,
            note: None,
            secret: Secret::private_key("PEM", None),
        })
        .unwrap();
    assert!(!v.list().iter().any(|c| c.certificate));

    v.set_certificate(&key, Some("ssh-ed25519-cert AAAA".into()))
        .unwrap();
    assert!(matches!(
        v.set_certificate(&password, Some("x".into())),
        Err(VaultError::NotAKey)
    ));
    drop(v);

    let mut v = Vault::open(&path, "maestra").unwrap();
    match &v.get(&key).unwrap().secret {
        Secret::PrivateKey {
            pem, certificate, ..
        } => {
            assert_eq!(pem.as_str(), "PEM");
            assert_eq!(certificate.as_deref(), Some("ssh-ed25519-cert AAAA"));
        }
        other => panic!("{other:?}"),
    }
    v.set_certificate(&key, None).unwrap();
    assert!(!v.list().iter().any(|c| c.certificate));
}

#[test]
fn keys_saved_before_certificates_still_load() {
    let old = r#"{"kind":"private_key","pem":"PEM","passphrase":null}"#;
    let secret: Secret = serde_json::from_str(old).unwrap();
    assert!(matches!(
        secret,
        Secret::PrivateKey {
            certificate: None,
            ..
        }
    ));
}
