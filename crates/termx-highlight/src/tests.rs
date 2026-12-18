use super::*;

fn hl() -> Highlighter {
    Highlighter::new(Arc::new(RuleSet::new(builtin_rules())))
}

fn run(h: &mut Highlighter, input: &[u8]) -> String {
    let mut out = Vec::new();
    h.process(input, &mut out);
    String::from_utf8(out).unwrap()
}

/// Quita el SGR para comprobar que el texto llega intacto.
fn plain(s: &str) -> String {
    let mut out = Vec::new();
    termx_fingerprint::AnsiStripper::default().feed(s.as_bytes(), &mut out);
    String::from_utf8(out).unwrap()
}

#[test]
fn paints_states_addresses_and_interfaces() {
    let mut h = hl();
    let line = "GigabitEthernet0/1     10.0.0.1        YES NVRAM  up                    up\r\n";
    let out = run(&mut h, line.as_bytes());
    assert_eq!(plain(&out), line, "el texto no cambia");
    assert!(out.contains("\x1b[94mGigabitEthernet0/1\x1b[0m"), "{out:?}");
    assert!(out.contains("\x1b[96m10.0.0.1\x1b[0m"), "{out:?}");
    assert!(out.contains("\x1b[32mup\x1b[0m"), "{out:?}");

    let out = run(
        &mut h,
        b"Gi0/2 is administratively down, line protocol is down\r\n",
    );
    assert!(
        out.contains("\x1b[31madministratively down\x1b[0m"),
        "{out:?}"
    );
    assert!(!out.contains("setup"));
}

#[test]
fn whole_error_lines_are_red_and_bold() {
    let mut h = hl();
    let out = run(
        &mut h,
        b"Error: Unrecognized command found at '^' position.\r\n",
    );
    assert!(out.starts_with("\x1b[1;91mError: Unrecognized"), "{out:?}");
    let out = run(&mut h, b"% Invalid input detected at '^' marker.\r\n");
    assert!(out.starts_with("\x1b[1;91m%"), "{out:?}");
}

#[test]
fn leaves_device_colours_alone() {
    let mut h = hl();
    // ls --color: el equipo ya pinta; TermX no se mete.
    let out = run(&mut h, b"\x1b[01;34mup 10.0.0.1\x1b[0m down\r\n");
    assert!(out.starts_with("\x1b[01;34mup 10.0.0.1\x1b[0m"), "{out:?}");
    assert!(
        out.contains("\x1b[31mdown\x1b[0m"),
        "tras SGR 0 vuelve a pintar: {out:?}"
    );
    // 38;5;n no deja colgados los parámetros.
    let out = run(&mut h, b"\x1b[38;5;196mdown\x1b[39m up\r\n");
    assert!(out.starts_with("\x1b[38;5;196mdown\x1b[39m"), "{out:?}");
    assert!(out.contains("\x1b[32mup"), "{out:?}");
}

#[test]
fn switches_off_in_alternate_screen() {
    let mut h = hl();
    let out = run(&mut h, b"\x1b[?1049h\x1b[Hdown 10.0.0.1");
    assert!(h.in_alt_screen());
    assert_eq!(out, "\x1b[?1049h\x1b[Hdown 10.0.0.1");
    let out = run(&mut h, b"\x1b[?1049l\r\ndown");
    assert!(!h.in_alt_screen());
    assert!(out.ends_with("\x1b[31mdown\x1b[0m"), "{out:?}");
}

#[test]
fn escape_sequences_split_across_batches() {
    let mut h = hl();
    let a = run(&mut h, b"\x1b]0;titulo up");
    let b = run(&mut h, b"\x07up\x1b[3");
    let c = run(&mut h, b"1mdown\x1b[0m up");
    assert_eq!(a, "\x1b]0;titulo up");
    assert_eq!(b, "\x07\x1b[32mup\x1b[0m\x1b[3");
    assert_eq!(c, "1mdown\x1b[0m \x1b[32mup\x1b[0m");
}

#[test]
fn bulk_output_holds_back_a_split_word() {
    let mut h = hl();
    let mut big = "x".repeat(2000).into_bytes();
    big.extend_from_slice(b"\r\nGi0/1 is u");
    let first = run(&mut h, &big);
    assert!(h.has_pending(), "la palabra partida se retiene");
    assert!(first.ends_with("is "), "{:?}", &first[first.len() - 20..]);
    let second = run(&mut h, b"p\r\n");
    assert_eq!(second, "\x1b[32mup\x1b[0m\r\n");

    // Sin más datos a tiempo, flush lo envía.
    run(&mut h, &big);
    let mut out = Vec::new();
    h.flush(&mut out);
    assert_eq!(out, b"u");
    assert!(!h.has_pending());
}

#[test]
fn interactive_echo_is_never_delayed() {
    let mut h = hl();
    assert_eq!(run(&mut h, b"s"), "s");
    assert!(!h.has_pending());
    assert_eq!(run(&mut h, b"R1#"), "R1#");
}

#[test]
fn vendor_specific_custom_rules() {
    let mut cfg = HighlightConfig::default();
    cfg.save_custom(
        None,
        CustomRuleInput {
            name: "Vista de sistema".into(),
            pattern: r"\bsysname\b".into(),
            color: Color::BrightMagenta,
            bold: true,
            ignore_case: false,
            vendors: vec![Vendor::Huawei],
        },
    )
    .unwrap();
    let mut h = Highlighter::new(Arc::new(cfg.rule_set()));
    assert_eq!(run(&mut h, b"sysname PE1\r\n"), "sysname PE1\r\n");
    h.set_vendor(Vendor::Huawei);
    assert_eq!(
        run(&mut h, b"sysname PE1\r\n"),
        "\x1b[1;95msysname\x1b[0m PE1\r\n"
    );
}

#[test]
fn config_validates_toggles_and_round_trips() {
    let mut cfg = HighlightConfig::default();
    let bad = |pattern: &str| CustomRuleInput {
        name: "x".into(),
        pattern: pattern.into(),
        color: Color::Red,
        bold: false,
        ignore_case: false,
        vendors: vec![],
    };
    assert!(matches!(
        cfg.save_custom(None, bad("(")),
        Err(ConfigError::Pattern(PatternError::Invalid(_)))
    ));
    assert!(matches!(
        cfg.save_custom(None, bad("a*")),
        Err(ConfigError::Pattern(PatternError::MatchesEmpty))
    ));
    assert!(matches!(
        cfg.save_custom(Some("builtin.ipv4"), bad("x")),
        Err(ConfigError::Builtin)
    ));
    let id = cfg.save_custom(None, bad("CRC")).unwrap();
    cfg.set_enabled("builtin.ipv4", false).unwrap();
    let view = cfg.view();
    assert_eq!(view[0].rule.id, id, "las propias primero");
    assert!(
        !view
            .iter()
            .find(|v| v.rule.id == "builtin.ipv4")
            .unwrap()
            .enabled
    );

    let mut h = Highlighter::new(Arc::new(cfg.rule_set()));
    assert_eq!(
        run(&mut h, b"10.0.0.1 CRC\r\n"),
        "10.0.0.1 \x1b[31mCRC\x1b[0m\r\n"
    );

    let path = std::env::temp_dir()
        .join(format!("termx-hl-{}", std::process::id()))
        .join("highlight.json");
    cfg.save(&path).unwrap();
    assert_eq!(HighlightConfig::load(&path).unwrap(), cfg);
    cfg.remove_custom(&id).unwrap();
    cfg.enabled = false;
    assert!(cfg.rule_set().is_empty());
}

#[test]
fn throughput_is_reasonable() {
    // `show interfaces` típico repetido: ~4 MiB.
    let block = b"GigabitEthernet0/1 is up, line protocol is up\r\n  Internet address is 10.0.0.1/24\r\n  5 minute input rate 1000 bits/sec, 2 packets/sec\r\n     0 input errors, 0 CRC, 0 frame, 0 overrun, 0 ignored\r\n";
    let data: Vec<u8> = block.iter().copied().cycle().take(4 << 20).collect();
    let mut h = hl();
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    for chunk in data.chunks(64 * 1024) {
        out.clear();
        h.process(chunk, &mut out);
    }
    let secs = start.elapsed().as_secs_f64();
    let mib_s = 4.0 / secs;
    println!("resaltado: {mib_s:.0} MiB/s");
    // Muy por encima del ritmo real de una sesión SSH, incluso en debug.
    assert!(mib_s > 2.0, "{mib_s:.1} MiB/s");
}
