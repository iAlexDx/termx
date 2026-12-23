use std::path::PathBuf;

use termx_profiles::{AuthSetting, ProxyKind, TunnelKind};

use super::*;

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("termx-import-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read(name: &str, bytes: &[u8]) -> Import {
    let dir = tmp(name);
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let out = read_path(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

fn by<'a>(i: &'a Import, name: &str) -> &'a Imported {
    i.sessions
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("falta {name}: {:#?}", i.sessions))
}

fn jump<'a>(i: &'a Import, name: &str) -> Option<&'a Imported> {
    by(i, name).jump.map(|j| &i.sessions[j])
}

fn codes(s: &Imported) -> Vec<&str> {
    s.warnings.iter().map(|w| w.code).collect()
}

fn key(s: &Imported) -> Option<&str> {
    match &s.settings.auth {
        Some(AuthSetting::KeyFile { path, .. }) => Some(path),
        _ => None,
    }
}

fn proxy(s: &Imported) -> Option<(ProxyKind, &str, u16)> {
    let p = s.settings.proxy.as_ref()?;
    Some((p.kind, &p.host, p.port))
}

const SSH_CONFIG: &str = r#"
# comentario
Host core-01 core-02
    HostName %h.red.example
    User = netops
    KexAlgorithms +diffie-hellman-group14-sha1

Host web
    HostName 10.0.0.5
    Port 2222
    IdentityFile "~/.ssh/llave web"
    IdentityFile ~/.ssh/otra
    ProxyJump bastion
    LocalForward 8080 127.0.0.1:80
    LocalForward [::1]:8443 [fe80::1]:443
    RemoteForward 9000 localhost:3000
    DynamicForward 1080
    LocalForward /tmp/a.sock /tmp/b.sock

Host profundo
    HostName 10.9.9.9
    ProxyJump bastion,ana@interno.lab:2200

Host viejo
    HostName 10.0.0.7
    ProxyCommand ssh -q -W %h:%p root@bastion

Host nube
    ProxyCommand nc -X connect -x proxy:3128 %h %p
    CertificateFile ~/.ssh/id-cert.pub
    IdentityFile ~/.ssh/id_ed25519_sk
    ForwardAgent yes

Host bastion
    HostName 203.0.113.1
    User salto

Match host 10.0.0.5
    ServerAliveInterval 15

Match exec "test -f /x"
    User nadie

Host *.lab
    User lab

Host * !bastion
    User general
    Port 22
"#;

#[test]
fn ssh_config_aplica_comodines_y_saltos() {
    let i = read("config", SSH_CONFIG.as_bytes());
    assert_eq!(i.source, Source::SshConfig);
    let core = by(&i, "core-02");
    assert_eq!(core.settings.host.as_deref(), Some("core-02.red.example"));
    assert_eq!(core.settings.username.as_deref(), Some("netops"));
    assert_eq!(core.settings.legacy_algorithms, Some(true));

    let web = by(&i, "web");
    assert_eq!(web.settings.port, Some(2222));
    assert_eq!(web.settings.username.as_deref(), Some("general"));
    assert_eq!(web.settings.keepalive_secs, Some(15));
    assert_eq!(key(web), Some("~/.ssh/llave web"));
    let t = web.settings.tunnels.as_ref().unwrap();
    assert_eq!(t.len(), 4, "{t:?}");
    assert_eq!((t[1].bind_addr.as_str(), t[1].bind_port), ("::1", 8443));
    assert_eq!((t[1].dest_host.as_str(), t[1].dest_port), ("fe80::1", 443));
    assert_eq!(t[2].kind, TunnelKind::Remote);
    assert_eq!(t[3].kind, TunnelKind::Dynamic);
    assert_eq!(codes(web), ["tunnel"]);
    assert_eq!(jump(&i, "web").unwrap().name, "bastion");
    assert_eq!(
        by(&i, "bastion").settings.username.as_deref(),
        Some("salto")
    );

    // Cadena: destino ← interno.lab (usuario ana, puerto 2200) ← bastion.
    let last = jump(&i, "profundo").unwrap();
    assert!(last.gateway);
    assert_eq!(last.settings.host.as_deref(), Some("interno.lab"));
    assert_eq!(last.settings.username.as_deref(), Some("ana"));
    assert_eq!(last.settings.port, Some(2200));
    assert_eq!(i.sessions[last.jump.unwrap()].name, "bastion");

    // Mismo bastión con otro usuario: copia, el original no cambia.
    let root = jump(&i, "viejo").unwrap();
    assert_eq!(root.settings.username.as_deref(), Some("root"));
    assert_eq!(root.settings.host.as_deref(), Some("203.0.113.1"));

    let mut c = codes(by(&i, "nube"));
    c.sort();
    assert_eq!(c, ["agentForward"]);
    let nube = by(&i, "nube");
    assert_eq!(proxy(nube), Some((ProxyKind::Http, "proxy", 3128)));
    assert_eq!(
        nube.settings.auth,
        Some(AuthSetting::KeyFile {
            path: "~/.ssh/id_ed25519_sk".into(),
            passphrase_credential_id: None,
            certificate_path: Some("~/.ssh/id-cert.pub".into()),
        })
    );
    assert!(i.sessions.iter().any(|s| codes(s).contains(&"match")));
    assert!(!i.sessions.iter().any(|s| s.name.contains('*')));
}

#[test]
fn ssh_config_proxy_commands() {
    let one = |command: &str| {
        let text = format!("Host x\n  ProxyCommand {command}\n");
        let i = read("proxy-config", text.as_bytes());
        let s = &i.sessions[0];
        let p = proxy(s).map(|(k, h, p)| (k, h.to_string(), p));
        (p, s.warnings.clone())
    };
    use ProxyKind::{Http, Socks5};
    for (command, kind, host, port) in [
        ("nc -X connect -x px.lab:8080 %h %p", Http, "px.lab", 8080),
        ("/usr/bin/nc -x px.lab %h %p", Socks5, "px.lab", 1080),
        ("nc -X 5 -x [fe80::1]:1081 %h %p", Socks5, "fe80::1", 1081),
        ("ncat --proxy px.lab:3128 %h %p", Http, "px.lab", 3128),
        (
            "ncat --proxy-type=socks5 --proxy=px.lab %h %p",
            Socks5,
            "px.lab",
            1080,
        ),
        ("connect -S px.lab:1080 %h %p", Socks5, "px.lab", 1080),
        (
            r#""C:\Git\connect.exe" -H px.lab:81 %h %p"#,
            Http,
            "px.lab",
            81,
        ),
        ("corkscrew px.lab 8080 %h %p", Http, "px.lab", 8080),
    ] {
        let (p, w) = one(command);
        assert_eq!(p, Some((kind, host.to_string(), port)), "{command}");
        assert!(w.is_empty(), "{command}: {w:?}");
    }
    // Con usuario: el proxy se importa y se avisa; la contraseña no sale en ningún sitio.
    let (p, w) = one("ncat --proxy px.lab:3128 --proxy-auth ana:secreta %h %p");
    assert_eq!(p, Some((Http, "px.lab".into(), 3128)));
    assert_eq!(w, [warning("proxyAuth", "ana")]);
    for command in [
        "nc -X 4 -x px.lab:1080 %h %p",
        "nc -x px.lab:1080 otro 22",
        "nc -X connect -x px.lab:0 %h %p",
        "cloudflared access ssh --hostname %h",
        "ncat --ssl --proxy-auth ana:secreta --proxy px.lab:1 %h %p",
        "raro http://ana:secreta@px.lab %h %p",
    ] {
        let (p, w) = one(command);
        assert_eq!(p, None, "{command}");
        assert_eq!(w[0].code, "proxy", "{command}");
        assert!(!w[0].detail.contains("secreta"), "{w:?}");
    }
}

#[test]
fn ssh_config_agente() {
    // Llave y huella generadas con puttygen; `RFC` es la misma llave en su formato propio.
    const PUB: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKXCH7mZP7vC6zhwyhEy27fZOoDvLJ20bQOGJH8/Eir9 red";
    const RFC: &str = "---- BEGIN SSH2 PUBLIC KEY ----\nComment: \"red\"\nAAAAC3NzaC1lZDI1NTE5AAAAIKXCH7mZP7vC6zhwyhEy27fZOoDvLJ20bQOGJH8/\nEir9\n---- END SSH2 PUBLIC KEY ----";
    const FP: &str = "SHA256:QilCfxCtu5iOZyM8DdAibBFomzA017O4MC7xGCBxP1Q";
    let dir = tmp("agente");
    let public = dir.join("red.pub");
    std::fs::write(&public, PUB).unwrap();
    std::fs::write(dir.join("rfc.pub"), RFC).unwrap();
    let text = format!(
        "Host fija\n IdentityFile {0}\n IdentityAgent ~/.1password/agent.sock\n\
         Host rfc\n IdentityFile {1}\n\
         Host perdida\n IdentityFile {0}.no.pub\n\
         Host todas\n IdentityAgent SSH_AUTH_SOCK\n\
         Host archivo\n IdentityFile ~/.ssh/id\n IdentityAgent /run/a.sock\n\
         Host variable\n IdentityAgent $TERMX_NO_EXISTE\n\
         Host nada\n IdentityAgent none\n",
        public.display(),
        dir.join("rfc.pub").display()
    );
    std::fs::write(dir.join("config"), text).unwrap();
    let i = read_path(&dir.join("config")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let agent = |socket: Option<&str>, fingerprint: Option<&str>| {
        Some(AuthSetting::Agent {
            socket: socket.map(Into::into),
            fingerprint: fingerprint.map(Into::into),
        })
    };
    let fija = by(&i, "fija");
    assert_eq!(
        fija.settings.auth,
        agent(Some("~/.1password/agent.sock"), Some(FP))
    );
    assert!(fija.warnings.is_empty());
    assert_eq!(by(&i, "rfc").settings.auth, agent(None, Some(FP)));
    assert_eq!(by(&i, "perdida").settings.auth, agent(None, None));
    assert_eq!(codes(by(&i, "perdida")), ["agentKey"]);
    assert_eq!(by(&i, "todas").settings.auth, agent(None, None));
    assert_eq!(key(by(&i, "archivo")), Some("~/.ssh/id"));
    assert_eq!(codes(by(&i, "archivo")), ["agent"]);
    assert_eq!(by(&i, "variable").settings.auth, agent(None, None));
    assert_eq!(codes(by(&i, "variable")), ["agentSocket"]);
    assert_eq!(by(&i, "nada").settings.auth, None);
}

#[test]
fn ssh_config_incluye_archivos_y_no_se_atasca() {
    let dir = tmp("include");
    std::fs::create_dir_all(dir.join("conf.d")).unwrap();
    std::fs::write(
        dir.join("config"),
        "Include conf.d/*.conf\nInclude config\nHost *\n  ProxyJump puerta\n",
    )
    .unwrap();
    std::fs::write(dir.join("conf.d/a.conf"), "Host uno\n HostName 1.1.1.1\n").unwrap();
    std::fs::write(
        dir.join("conf.d/b.conf"),
        "Host puerta\n HostName 2.2.2.2\n",
    )
    .unwrap();
    let i = read_path(&dir.join("config")).unwrap();
    assert_eq!(i.sessions.len(), 2);
    assert_eq!(jump(&i, "uno").unwrap().name, "puerta");
    assert_eq!(by(&i, "puerta").jump, None);

    std::fs::write(
        dir.join("config"),
        "Host a\n ProxyJump b\nHost b\n ProxyJump a\n",
    )
    .unwrap();
    let i = read_path(&dir.join("config")).unwrap();
    let cut = i
        .sessions
        .iter()
        .filter(|s| codes(s).contains(&"jumpCycle"))
        .count();
    assert_eq!(cut, 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

const PUTTY_REG: &str = r#"Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions]

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Default%20Settings]
"HostName"=""
"Protocol"="ssh"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Sitio%20M%C3%A9xico]
"HostName"="admin@10.1.0.1"
"PortNumber"=dword:000008ae
"Protocol"="ssh"
"PublicKeyFile"="C:\\llaves\\red.ppk"
"DetachedCertificate"="C:\\llaves\\red-cert.pub"
"PortForwardings"="L8080=10.0.0.9:80,4R127.0.0.1:9000=localhost:3000,D1080="
"ProxyMethod"=dword:00000006
"ProxyHost"="puerta"
"ProxyPort"=dword:00000050
"ProxyUsername"=""

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\puerta]
"HostName"="203.0.113.9"
"PortNumber"=dword:00000016
"Protocol"="ssh"
"UserName"="salto"
"AgentFwd"=dword:00000001

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\switch]
"HostName"="10.1.0.2"
"PortNumber"=dword:00000017
"Protocol"="telnet"
"ProxyMethod"=dword:00000002
"ProxyHost"="socks.example"
"ProxyPort"=dword:00000438

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\directo]
"HostName"="r1.lab"
"Protocol"="ssh"
"ProxyMethod"=dword:00000003
"ProxyHost"="px.example"
"ProxyPort"=dword:00000c38
"ProxyExcludeList"="10.1.*, *.lab"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\plink]
"HostName"="10.1.0.4"
"ProxyMethod"=dword:00000005
"ProxyTelnetCommand"="\"C:\\Program Files\\PuTTY\\plink.exe\" -v -load puerta -nc %host:%port"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\consola]
"Protocol"="serial"
"SerialLine"="COM4"
"SerialSpeed"=dword:0001c200
"SerialDataBits"=dword:00000008
"SerialStopHalfbits"=dword:00000004
"SerialParity"=dword:00000002
"SerialFlowControl"=dword:00000000

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\cruda]
"HostName"="10.1.0.3"
"Protocol"="raw"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\SshHostKeys]
"rsa2@22:10.1.0.1"="0x10001,0xabc"
"#;

#[test]
fn putty_reg_en_utf16() {
    let mut bytes = vec![0xff, 0xfe];
    let crlf = PUTTY_REG.replace('\n', "\r\n");
    bytes.extend(crlf.encode_utf16().flat_map(u16::to_le_bytes));
    let i = read("putty.reg", &bytes);
    assert_eq!(i.source, Source::Putty);
    assert_eq!(i.sessions.len(), 6, "{:#?}", i.sessions);
    assert_eq!(jump(&i, "plink").unwrap().name, "puerta");
    let mx = by(&i, "Sitio México");
    assert_eq!(mx.settings.host.as_deref(), Some("10.1.0.1"));
    assert_eq!(mx.settings.username.as_deref(), Some("admin"));
    assert_eq!(mx.settings.port, Some(2222));
    assert_eq!(key(mx), Some(r"C:\llaves\red.ppk"));
    let t = mx.settings.tunnels.as_ref().unwrap();
    assert_eq!(
        (t[0].bind_port, t[0].dest_host.as_str()),
        (8080, "10.0.0.9")
    );
    assert_eq!(
        (t[1].kind, t[1].bind_addr.as_str()),
        (TunnelKind::Remote, "127.0.0.1")
    );
    assert_eq!((t[2].kind, t[2].bind_port), (TunnelKind::Dynamic, 1080));
    assert_eq!(jump(&i, "Sitio México").unwrap().name, "puerta");
    assert_eq!(codes(by(&i, "puerta")), ["agentForward", "jumpCredential"]);

    let sw = by(&i, "switch");
    assert_eq!(sw.settings.protocol, Some(Protocol::Telnet));
    assert_eq!(sw.settings.port, None);
    assert_eq!(proxy(sw), Some((ProxyKind::Socks5, "socks.example", 1080)));
    assert!(sw.warnings.is_empty());
    let directo = by(&i, "directo");
    assert_eq!((proxy(directo), directo.warnings.len()), (None, 0));
    assert!(matches!(
        &mx.settings.auth,
        Some(AuthSetting::KeyFile { certificate_path: Some(c), .. }) if c == r"C:\llaves\red-cert.pub"
    ));

    let s = by(&i, "consola").settings.serial.clone().unwrap();
    assert_eq!((s.port.as_str(), s.baud_rate), ("COM4", 115_200));
    assert_eq!((s.parity.as_str(), s.stop_bits), ("even", 2));
    assert_eq!(s.flow_control, "none");
    assert_eq!(
        i.skipped,
        [Skipped {
            kind: "raw".into(),
            count: 1
        }]
    );
}

#[test]
fn putty_unix_por_carpeta() {
    let dir = tmp("putty-dir");
    std::fs::write(
        dir.join("lab%20uno"),
        "PresentPort=1\nHostName=10.2.0.1\nPortNumber=22\nProtocol=ssh\nUserName=root\n",
    )
    .unwrap();
    std::fs::write(dir.join("Default%20Settings"), "HostName=\nPortNumber=22\n").unwrap();
    let i = read_path(&dir).unwrap();
    assert_eq!(i.sessions.len(), 1);
    assert_eq!(by(&i, "lab uno").settings.username.as_deref(), Some("root"));
    std::fs::remove_dir_all(&dir).unwrap();
}

const MOBA: &str = "[Bookmarks]\r\nSubRep=\r\nImgNum=42\r\n\
puerta=#109#0%vpn.example%2222%salto%%-1%-1%%%%%0%0%0%_ProfileDir_\\.ssh\\id.ppk%%-1%0%0%0%%1080%%0%0%1#MobaFont%10%0#0#nota __DIEZE__1 #-1\r\n\
\r\n[Bookmarks_1]\r\nSubRep=Clientes\\M\u{e9}xico\r\nImgNum=41\r\n\
core=01=#109#0%10.3.0.1%22%<default>%%-1%-1%%vpn.example%2222%salto%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont%10#0# #-1\r\n\
doble= #109#0%10.3.0.2%22%[cred]%%-1%-1%%a.example__PIPE__b.example%22__PIPE__2200%u1__PIPE__u2%0%0%0%_CurrentDrive_:\\k\\id%__PIPE__%-1%0%0%3%px.example%3128%%0%0%1#MobaFont%10#0# #-1\r\n\
[SW-01][10.3.0.8]= #109#0%10.3.0.8%22%%%#MobaFont%10#0# #-1\r\n\
viejo=#98#1%10.3.0.3%2323%admin%%2#MobaFont%10#0# #-1\r\n\
COM7  (USB Serial Port (COM7))=#131#8%-2%1115200%3%0%0%1%2%COM7  (USB Serial Port (COM7))#MobaFont%10#0# #-1\r\n\
COM4  (STLink (COM4))= #131#8%0%7%3%0%0%1%2#MobaFont%10#0# #-1\r\n\
win=#91#4%10.3.0.4%3389%admin#MobaFont%10#0# #-1\r\n\
win2=#91#4%10.3.0.5%3389%admin#MobaFont%10#0# #-1\r\n\
\r\n[Misc]\r\nx=#109#0%9.9.9.9%22%#a#0# #-1\r\n";

#[test]
fn mobaxterm_carpetas_gateways_y_tipos() {
    let bytes = encoding_rs::WINDOWS_1252.encode(MOBA).0.into_owned();
    let i = read("MobaXterm.mxtsessions", &bytes);
    assert_eq!(i.source, Source::MobaXterm);
    let gw = by(&i, "puerta");
    assert_eq!(key(gw), Some(r"~\.ssh\id.ppk"));
    assert_eq!(gw.notes, "nota #1");
    let core = by(&i, "core=01");
    assert_eq!(core.folder, ["Clientes", "México"]);
    assert_eq!(core.settings.username, None);
    assert_eq!(jump(&i, "core=01").unwrap().name, "puerta");

    let d = by(&i, "doble");
    assert_eq!(key(d), Some(r"C:\k\id"));
    assert_eq!(proxy(d), Some((ProxyKind::Http, "px.example", 3128)));
    let last = jump(&i, "doble").unwrap();
    assert_eq!(last.settings.host.as_deref(), Some("b.example"));
    assert_eq!(last.settings.port, Some(2200));
    let first = &i.sessions[last.jump.unwrap()];
    assert_eq!(first.settings.username.as_deref(), Some("u1"));

    assert_eq!(by(&i, "[SW-01][10.3.0.8]").folder, ["Clientes", "México"]);
    let t = by(&i, "viejo");
    assert_eq!(
        (t.settings.protocol, t.settings.port),
        (Some(Protocol::Telnet), Some(2323))
    );
    let com = by(&i, "COM7  (USB Serial Port (COM7))");
    let s = com.settings.serial.as_ref().unwrap();
    assert_eq!((s.port.as_str(), s.baud_rate), ("COM7", 115_200));
    assert_eq!(codes(com), ["serialCheck"]);
    let old = by(&i, "COM4  (STLink (COM4))");
    assert_eq!(old.settings.serial.as_ref().unwrap().port, "COM4");
    assert_eq!(codes(old), ["serialGuess"]);
    assert_eq!(
        i.skipped,
        [Skipped {
            kind: "RDP".into(),
            count: 2
        }]
    );
    assert!(
        !i.sessions
            .iter()
            .any(|s| s.settings.host.as_deref() == Some("9.9.9.9"))
    );
}

const CRT_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<VanDyke version="3.0">
  <key name="Global"><string name="Hostname">no</string></key>
  <key name="Firewalls">
    <key name="Salida">
      <string name="Firewall Type">HTTP</string>
      <string name="Firewall Address">px.example</string>
      <dword name="Firewall Port">8080</dword>
      <string name="Firewall User">viejo</string>
      <string name="Firewall Password V2">03:secreto</string>
    </key>
  </key>
  <key name="Sessions">
    <key name="Default"><string name="Hostname"></string><string name="Protocol Name">SSH2</string></key>
    <key name="Core &amp; WAN">
      <key name="pe-01">
        <string name="Protocol Name">SSH2</string>
        <string name="Hostname">10.4.0.1</string>
        <string name="Username">netops</string>
        <string name="Password V2">02:secreto</string>
        <dword name="[SSH2] Port">2022</dword>
        <string name="Firewall Name">Session:Saltos\puerta</string>
        <string name="Identity Filename V2">C:\k\id_rsa::rawkey</string>
        <array name="Description"><string>PE principal</string><string>rack 4</string></array>
        <array name="Port Forward Table V2"><string>web|8080</string></array>
      </key>
      <key name="Vacia"></key>
    </key>
    <key name="Saltos">
      <key name="puerta">
        <string name="Protocol Name">SSH2</string>
        <string name="Hostname">203.0.113.4</string>
        <dword name="[SSH2] Port">22</dword>
        <string name="Firewall Name">Salida</string>
      </key>
    </key>
    <key name="escritorio"><string name="Protocol Name">RDP</string><string name="Hostname">10.4.0.9</string></key>
  </key>
</VanDyke>"#;

#[test]
fn securecrt_xml() {
    let i = read("export.xml", CRT_XML.as_bytes());
    assert_eq!(i.source, Source::SecureCrt);
    assert_eq!(i.sessions.len(), 2);
    let pe = by(&i, "pe-01");
    assert_eq!(pe.folder, ["Core & WAN"]);
    assert_eq!(pe.settings.port, Some(2022));
    assert_eq!(key(pe), Some(r"C:\k\id_rsa"));
    assert_eq!(pe.notes, "PE principal\nrack 4");
    assert_eq!(codes(pe), ["tunnelsSkipped"]);
    let gw = jump(&i, "pe-01").unwrap();
    assert_eq!(gw.name, "puerta");
    assert_eq!(proxy(gw), Some((ProxyKind::Http, "px.example", 8080)));
    assert_eq!(codes(gw), ["jumpCredential"]);
    assert!(!format!("{i:?}").contains("secreto"));
    assert_eq!(i.skipped[0].kind, "RDP");
}

#[test]
fn securecrt_carpeta_config() {
    let dir = tmp("crt-dir");
    let s = dir.join("Sessions");
    std::fs::create_dir_all(s.join("Lab/Acceso")).unwrap();
    std::fs::write(s.join("Default.ini"), "S:\"Protocol Name\"=SSH2\r\n").unwrap();
    std::fs::write(s.join("Lab/__FolderData__.ini"), "S:\"Is Expanded\"=1\r\n").unwrap();
    std::fs::write(
        s.join("Lab/Acceso/sw1.ini"),
        "\u{feff}D:\"Is Session\"=00000001\r\nS:\"Protocol Name\"=SSH2\r\nS:\"Hostname\"=10.5.0.1\r\n\
         D:\"[SSH2] Port\"=000008ae\r\nS:\"Username\"=ana\r\nZ:\"Description\"=00000002\r\n uno\r\n dos\r\n\
         S:\"Firewall Name\"=Corp SOCKS\r\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("Firewalls")).unwrap();
    std::fs::write(
        dir.join("Firewalls/Corp SOCKS.ini"),
        "S:\"Firewall Type\"=SOCKSv5\r\nS:\"Firewall Address\"=10.5.0.9\r\nD:\"Firewall Port\"=00000438\r\nS:\"Firewall User\"=ana\r\n",
    )
    .unwrap();
    std::fs::write(
        s.join("Lab/tel.ini"),
        "S:\"Protocol Name\"=Telnet\r\nS:\"Hostname\"=10.5.0.2\r\nS:\"Firewall Name\"=Borrado\r\nD:\"Port\"=00000017\r\nD:\"[SSH2] Port\"=00000016\r\n",
    )
    .unwrap();
    std::fs::write(
        s.join("con.ini"),
        "S:\"Protocol Name\"=Serial\r\nS:\"Com Port\"=COM3\r\nD:\"Baud Rate\"=0001c200\r\nD:\"Data Bits\"=00000008\r\nD:\"Parity\"=00000000\r\nD:\"Stop Bits\"=00000000\r\nD:\"XON Flow\"=00000001\r\n",
    )
    .unwrap();
    for root in [&dir, &s] {
        let i = read_path(root).unwrap();
        assert_eq!(i.sessions.len(), 3, "{:#?}", i.sessions);
        let sw = by(&i, "sw1");
        assert_eq!(sw.folder, ["Lab", "Acceso"]);
        assert_eq!(sw.settings.port, Some(2222));
        assert_eq!(sw.notes, "uno\ndos");
        assert_eq!(proxy(sw), Some((ProxyKind::Socks5, "10.5.0.9", 1080)));
        assert_eq!(sw.warnings, [warning("proxyAuth", "ana")]);
        let t = by(&i, "tel");
        assert_eq!(t.warnings, [warning("proxy", "Borrado")]);
        assert_eq!(
            (t.settings.protocol, t.settings.port),
            (Some(Protocol::Telnet), None)
        );
        let c = by(&i, "con").settings.serial.clone().unwrap();
        assert_eq!(
            (c.port.as_str(), c.baud_rate, c.stop_bits),
            ("COM3", 115_200, 1)
        );
        assert_eq!(c.flow_control, "software");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lo_ajeno_se_rechaza() {
    let dir = tmp("otros");
    for (name, text) in [
        ("a.txt", "Nombre;Host o IP;Puerto\nr1;10.0.0.1;22\n"),
        ("b.xml", "<html></html>"),
        ("c", ""),
    ] {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        assert!(!recognizes(&p), "{name}");
        assert!(matches!(read_path(&p), Err(ImportError::Unknown)), "{name}");
    }
    assert!(matches!(read_path(&dir), Err(ImportError::Unknown)));
    std::fs::write(dir.join("d.xml"), "<VanDyke><key name=\"Sessions\">").unwrap();
    assert!(matches!(
        read_path(&dir.join("d.xml")),
        Err(ImportError::Corrupt(_))
    ));
    std::fs::remove_dir_all(&dir).unwrap();
}
