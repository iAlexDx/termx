use super::*;

fn detect(output: &str) -> Fingerprint {
    let mut e = FingerprintEngine::default();
    e.feed(output.as_bytes());
    e.current().clone()
}

fn assert_fp(output: &str, vendor: Vendor, os: NetOs, mode: ExecMode, host: &str) {
    let fp = detect(output);
    assert_eq!(
        (fp.vendor, fp.os, fp.mode),
        (vendor, os, mode),
        "salida: {output:?} → {fp:?}"
    );
    assert_eq!(fp.hostname.as_deref(), Some(host), "salida: {output:?}");
}

#[test]
fn layer2_prompts_per_vendor() {
    use ExecMode::*;
    assert_fp("Router>", Vendor::Cisco, NetOs::CiscoIos, User, "Router");
    assert_fp(
        "\r\nCORE-RT01#",
        Vendor::Cisco,
        NetOs::CiscoIos,
        Privileged,
        "CORE-RT01",
    );
    assert_fp(
        "SW1(config-if)#",
        Vendor::Cisco,
        NetOs::CiscoIos,
        Config,
        "SW1",
    );
    assert_fp("<Huawei>", Vendor::Huawei, NetOs::HuaweiVrp, User, "Huawei");
    assert_fp(
        "[Huawei-GigabitEthernet0/0/1]",
        Vendor::Huawei,
        NetOs::HuaweiVrp,
        Config,
        "Huawei",
    );
    assert_fp("[~PE1]", Vendor::Huawei, NetOs::HuaweiVrp, Config, "PE1");
    assert_fp(
        "netops@mx960-re0> ",
        Vendor::Juniper,
        NetOs::Junos,
        User,
        "mx960-re0",
    );
    assert_fp(
        "[edit]\r\nnetops@mx960# ",
        Vendor::Juniper,
        NetOs::Junos,
        Config,
        "mx960",
    );
    assert_fp(
        "A:PE-2# ",
        Vendor::Nokia,
        NetOs::SrosClassic,
        Privileged,
        "PE-2",
    );
    assert_fp(
        "*A:PE-2>config>router# ",
        Vendor::Nokia,
        NetOs::SrosClassic,
        Config,
        "PE-2",
    );
    assert_fp(
        "[/]\r\nA:admin@PE-3# ",
        Vendor::Nokia,
        NetOs::SrosMdCli,
        Privileged,
        "PE-3",
    );
    assert_fp(
        "*(ex)[/configure router \"Base\"]\r\nA:admin@PE-3# ",
        Vendor::Nokia,
        NetOs::SrosMdCli,
        Config,
        "PE-3",
    );
    assert_fp(
        "[admin@MikroTik] > ",
        Vendor::MikroTik,
        NetOs::RouterOs,
        User,
        "MikroTik",
    );
    assert_fp(
        "[admin@MikroTik] /ip address> ",
        Vendor::MikroTik,
        NetOs::RouterOs,
        Config,
        "MikroTik",
    );
    assert_fp(
        "FGT60E # ",
        Vendor::Fortinet,
        NetOs::FortiOs,
        Privileged,
        "FGT60E",
    );
    assert_fp(
        "FGT60E (interface) # ",
        Vendor::Fortinet,
        NetOs::FortiOs,
        Config,
        "FGT60E",
    );
    assert_fp(
        "\x1b[01;32malex@web01\x1b[00m:\x1b[01;34m~\x1b[00m$ ",
        Vendor::Linux,
        NetOs::Linux,
        User,
        "web01",
    );
    assert_fp(
        "[root@db01 ~]# ",
        Vendor::Linux,
        NetOs::Linux,
        Privileged,
        "db01",
    );
}

#[test]
fn layer1_banner_breaks_ties_between_same_syntax_vendors() {
    let mut e = FingerprintEngine::default();
    e.on_banner("SSH-2.0-Comware-7.1.064");
    assert_eq!(e.current().vendor, Vendor::HpComware);
    assert_eq!(e.current().vendor_source, Some(Layer::Handshake));
    e.feed(b"\r\n<HPE-5130>");
    let fp = e.current();
    assert_eq!(
        (fp.vendor, fp.os, fp.mode),
        (Vendor::HpComware, NetOs::Comware, ExecMode::User)
    );
    assert!(fp.confidence >= 0.9);
}

#[test]
fn layer3_errors_identify_customised_prompts() {
    let mut e = FingerprintEngine::default();
    e.feed(b"core-sw-01#");
    assert_eq!(e.current().vendor, Vendor::Cisco); // por defecto, ambigua
    e.feed(b"foo\r\n     ^\r\nInvalid input: foo\r\ncore-sw-01#");
    assert_eq!(e.current().vendor, Vendor::HpAruba);
    assert_eq!(e.current().vendor_source, Some(Layer::ErrorHeuristic));
}

#[test]
fn layer4_manual_hint_fallback_and_force() {
    let hint = ManualHint {
        vendor: Vendor::HpComware,
        os: NetOs::Comware,
        force: false,
    };
    let mut e = FingerprintEngine::new(Some(hint));
    assert_eq!(e.current().vendor, Vendor::HpComware);
    // Un prompt Cisco-like no es compatible con Comware → gana el prompt.
    e.feed(b"R1#");
    assert_eq!(e.current().vendor, Vendor::Cisco);
    e.set_manual_hint(Some(ManualHint {
        force: true,
        ..hint
    }));
    assert_eq!(e.current().vendor, Vendor::HpComware);
}

#[test]
fn prompt_split_across_chunks_and_typed_command_keeps_state() {
    let mut e = FingerprintEngine::default();
    assert!(e.feed(b"\r\n<Hua").is_none());
    assert!(e.feed(b"wei>").is_some());
    // El usuario escribe: la línea ya no es un prompt, pero el estado no se pierde.
    assert!(e.feed(b"system-view").is_none());
    assert_eq!(e.current().mode, ExecMode::User);
    let fp = e
        .feed(b"\r\nEnter system view, return user view with return command.\r\n[Huawei]")
        .unwrap();
    assert_eq!(fp.mode, ExecMode::Config);
}

#[test]
fn jumping_from_bastion_to_router_resets_error_evidence() {
    let mut e = FingerprintEngine::default();
    e.on_banner("SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13");
    e.feed(b"bash: foo: command not found\r\nops@bastion:~$ ");
    assert_eq!(e.current().vendor, Vendor::Linux);
    e.feed(b"ssh 10.0.0.1\r\n\r\n<PE-HW-01>");
    let fp = e.current();
    assert_eq!((fp.vendor, fp.mode), (Vendor::Huawei, ExecMode::User));
    assert_eq!(fp.vendor_source, Some(Layer::Prompt));
}

#[test]
fn recent_lines_are_plain_text_and_include_prompt() {
    let mut e = FingerprintEngine::default();
    e.feed(b"\x1b[32mline1\x1b[0m\r\nline2\r\n<HW>");
    assert_eq!(
        e.recent_lines(2),
        vec!["line2".to_string(), "<HW>".to_string()]
    );
    assert_eq!(e.recent_lines(10).len(), 3);
}

#[test]
fn hyphenated_vrp_hostnames_survive_system_view() {
    let mut e = FingerprintEngine::default();
    e.feed(b"<PE-HW-01>");
    e.feed(b"system-view\r\n[PE-HW-01]");
    assert_eq!(e.current().hostname.as_deref(), Some("PE-HW-01"));
    e.feed(b"interface Vlanif10\r\n[PE-HW-01-Vlanif10]");
    assert_eq!(e.current().hostname.as_deref(), Some("PE-HW-01"));
    assert_eq!(e.current().mode, ExecMode::Config);
}

#[test]
fn error_seen_before_first_prompt_is_kept() {
    let mut e = FingerprintEngine::default();
    e.feed(b"Invalid input: status\r\n");
    e.feed(b"core-sw-01(config)# ");
    assert_eq!(e.current().vendor, Vendor::HpAruba);
}
