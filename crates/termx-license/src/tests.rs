use super::*;

const SEED: [u8; 32] = [7; 32];
const OTHER: [u8; 32] = [9; 32];
const DAY: u64 = 86_400;
const TS_2026_12_18: u64 = 1_797_552_000;

fn data(tier: Tier) -> LicenseData {
    LicenseData {
        v: 1,
        id: "TX-TEST-1".into(),
        licensee: "Laboratorio de redes".into(),
        email: Some("noc@example.com".into()),
        tier,
        seats: 5,
        issued: parse_date("2026-12-18").unwrap(),
        expires: None,
        updates_until: None,
        features: vec![],
    }
}

fn verifier() -> Verifier {
    Verifier::from_base64([public_key_of(&SEED).as_str()]).unwrap()
}

#[test]
fn firma_y_verifica() {
    let text = sign_with(&SEED, &data(Tier::Pro));
    assert!(text.starts_with("TERMX1."));
    let lic = verifier().verify(&text).unwrap();
    assert_eq!(lic.data, data(Tier::Pro));
    // Saltos de línea y espacios al pegar no importan.
    let wrapped = format!("  {}\n{}  ", &text[..40], &text[40..]);
    assert_eq!(verifier().verify(&wrapped).unwrap().data.tier, Tier::Pro);
}

#[test]
fn rechaza_alteraciones_y_otro_emisor() {
    let text = sign_with(&SEED, &data(Tier::Pro));
    // Cambiar el nivel en el JSON invalida la firma.
    let body = text.split('.').nth(1).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&B64.decode(body).unwrap()).unwrap();
    json["tier"] = "enterprise".into();
    let forged_body = B64.encode(serde_json::to_vec(&json).unwrap());
    let forged = text.replace(body, &forged_body);
    assert_eq!(verifier().verify(&forged), Err(LicenseError::BadSignature));
    // Firmada por otra llave.
    let other = sign_with(&OTHER, &data(Tier::Pro));
    assert_eq!(verifier().verify(&other), Err(LicenseError::BadSignature));
    // Basura.
    assert_eq!(verifier().verify("hola"), Err(LicenseError::Malformed));
    assert_eq!(
        verifier().verify("TERMX2.a.b"),
        Err(LicenseError::Unsupported("TERMX2".into()))
    );
}

#[test]
fn varias_llaves_para_rotar() {
    let keys = [public_key_of(&OTHER), public_key_of(&SEED)];
    let v = Verifier::from_base64(keys.iter().map(String::as_str)).unwrap();
    assert!(v.verify(&sign_with(&SEED, &data(Tier::Pro))).is_ok());
    assert!(v.verify(&sign_with(&OTHER, &data(Tier::Pro))).is_ok());
}

#[test]
fn caducada_vuelve_a_free_sin_bloquear() {
    let mut d = data(Tier::Pro);
    d.expires = Some(parse_date("2027-01-31").unwrap());
    let lic = verifier().verify(&sign_with(&SEED, &d)).unwrap();
    let before = parse_date("2027-01-31").unwrap() + DAY / 2;
    let after = parse_date("2027-02-01").unwrap() + 1;
    assert_eq!(lic.status(before, 0), Status::Valid);
    assert_eq!(lic.status(after, 0), Status::Expired);
    let gate = Gate::new(Some(lic), after, 0);
    assert_eq!(gate.tier(), Tier::Free);
    assert!(!gate.allows(Feature::MultiExec));
    assert!(
        gate.license().is_some(),
        "se sigue mostrando quién la tiene"
    );
}

#[test]
fn actualizaciones_hasta() {
    let mut d = data(Tier::Pro);
    d.updates_until = Some(parse_date("2027-12-18").unwrap());
    let lic = verifier().verify(&sign_with(&SEED, &d)).unwrap();
    let now = parse_date("2028-03-01").unwrap();
    // Versión publicada dentro del periodo: vale aunque hoy ya sea después.
    assert_eq!(
        lic.status(now, parse_date("2027-06-01").unwrap()),
        Status::Valid
    );
    // Versión posterior: no cubierta.
    assert_eq!(
        lic.status(now, parse_date("2028-01-10").unwrap()),
        Status::NotCovered
    );
    assert!(lic.covers_release(parse_date("2027-12-18").unwrap()));
    assert!(lic.covers_release(parse_date("2027-12-18").unwrap() + DAY - 1));
    assert!(!lic.covers_release(parse_date("2027-12-19").unwrap()));
    // En desarrollo (fecha 0) no aplica.
    assert_eq!(lic.status(now, 0), Status::Valid);
}

#[test]
fn niveles_y_complementos() {
    let now = parse_date("2027-01-01").unwrap();
    let free = Gate::free();
    assert_eq!(free.tier(), Tier::Free);
    assert_eq!(free.features(), vec![Feature::AiExplain]);

    let pro = Gate::new(
        Some(
            verifier()
                .verify(&sign_with(&SEED, &data(Tier::Pro)))
                .unwrap(),
        ),
        now,
        0,
    );
    assert!(pro.allows(Feature::MultiExec) && pro.allows(Feature::Scripting));
    assert!(pro.allows(Feature::AiCopilot));
    assert!(!pro.allows(Feature::Sso));

    let ent = Gate::new(
        Some(
            verifier()
                .verify(&sign_with(&SEED, &data(Tier::Enterprise)))
                .unwrap(),
        ),
        now,
        0,
    );
    assert_eq!(ent.features().len(), Feature::ALL.len());

    // Free con el complemento de scripting.
    let mut d = data(Tier::Free);
    d.features = vec![Feature::Scripting];
    let addon = Gate::new(
        Some(verifier().verify(&sign_with(&SEED, &d)).unwrap()),
        now,
        0,
    );
    assert!(addon.allows(Feature::Scripting));
    assert!(!addon.allows(Feature::MultiExec));
}

#[test]
fn topes_por_nivel_y_edicion() {
    let now = parse_date("2027-01-01").unwrap();
    let free = Gate::free();
    let full = free.limits(false);
    assert_eq!(full.tunnels, Some(FREE_TUNNELS));
    assert_eq!((full.profiles, full.snippets, full.ai), (None, None, true));
    let lite = free.limits(true);
    assert_eq!(lite.profiles, Some(LITE_PROFILES));
    assert_eq!(lite.snippets, Some(LITE_SNIPPETS));
    assert_eq!(lite.tunnels, Some(0));
    assert!(!lite.ai);

    // Pro quita todos los topes, también en Lite (portable).
    let pro = Gate::new(
        Some(
            verifier()
                .verify(&sign_with(&SEED, &data(Tier::Pro)))
                .unwrap(),
        ),
        now,
        0,
    );
    assert_eq!(pro.limits(true), Limits::NONE);
    assert_eq!(pro.limits(false), Limits::NONE);

    // Complemento de túneles sobre Free: solo quita ese tope.
    let mut d = data(Tier::Free);
    d.features = vec![Feature::UnlimitedTunnels];
    let addon = Gate::new(
        Some(verifier().verify(&sign_with(&SEED, &d)).unwrap()),
        now,
        0,
    );
    assert_eq!(addon.limits(true).tunnels, None);
    assert_eq!(addon.limits(true).profiles, Some(LITE_PROFILES));
}

#[test]
fn guardar_y_cargar() {
    let dir = std::env::temp_dir().join(format!("termx-license-{}", std::process::id()));
    let path = dir.join("license.key");
    assert_eq!(load(&path, &verifier()).unwrap(), None);
    let lic = verifier()
        .verify(&sign_with(&SEED, &data(Tier::Pro)))
        .unwrap();
    save(&path, &lic).unwrap();
    assert_eq!(load(&path, &verifier()).unwrap(), Some(lic));
    // Con otra llave el archivo no verifica: error, no "Free silencioso".
    let other = Verifier::from_base64([public_key_of(&OTHER).as_str()]).unwrap();
    assert!(matches!(
        load(&path, &other),
        Err(StoreError::License(LicenseError::BadSignature))
    ));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fechas() {
    assert_eq!(parse_date("1970-01-01"), Some(0));
    assert_eq!(parse_date("2026-12-18"), Some(TS_2026_12_18));
    for s in ["2000-02-29", "2024-12-31", "2027-03-01", "2100-06-15"] {
        assert_eq!(format_date(parse_date(s).unwrap()), s);
    }
    assert_eq!(parse_date("2027-02-29"), None);
    assert_eq!(parse_date("2027-13-01"), None);
    assert_eq!(parse_date("ayer"), None);
}

#[test]
fn llave_de_desarrollo_coincide_con_su_semilla() {
    let seed: [u8; 32] = [
        0x95, 0xc0, 0x43, 0x21, 0x1d, 0xf6, 0xd0, 0xc6, 0x89, 0xaf, 0xcb, 0x48, 0x72, 0x2f, 0xf7,
        0xa5, 0x50, 0xb6, 0x71, 0xd5, 0x35, 0x9e, 0x37, 0x1f, 0x30, 0x77, 0xc9, 0x8b, 0xef, 0x71,
        0xf7, 0x37,
    ];
    assert_eq!(public_key_of(&seed), DEV_PUBLIC_KEY);
}
