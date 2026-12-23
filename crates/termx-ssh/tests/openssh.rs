//! Contra OpenSSH de verdad (`sshd`, `ssh-agent`, `ssh-keygen`): certificados, agente y
//! llaves físicas. La llave física se simula por software, pero quien comprueba la firma es
//! `sshd`. Si el equipo no tiene OpenSSH, las pruebas se saltan.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::private::{KeypairData, SkEcdsaSha2NistP256, SkEd25519};
use russh::keys::ssh_key::{LineEnding, public};
use russh::keys::{HashAlg, PrivateKey};
use sha2::{Digest, Sha256};
use termx_ssh::{
    AuthInteraction, AuthQuestion, QuestionKind, SecurityKey, SecurityKeyError, SecurityKeyRequest,
    SecurityKeySignature, SshAuth, SshConfig, SshConnection, SshError,
};

const SSHD: &str = "/usr/sbin/sshd";

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Lab {
    dir: tempfile::TempDir,
    port: u16,
    _sshd: Kill,
}

fn run(cmd: &str, args: &[&str]) {
    let out = Command::new(cmd).args(args).output().unwrap();
    assert!(out.status.success(), "{cmd} {args:?}: {out:?}");
}

fn keygen(path: &Path, kind: &str) {
    run(
        "ssh-keygen",
        &["-q", "-t", kind, "-N", "", "-f", path.to_str().unwrap()],
    );
}

fn user() -> String {
    let out = Command::new("id").arg("-un").output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().into()
}

impl Lab {
    /// `None` = no hay OpenSSH en este equipo.
    async fn start(extra: &str) -> Option<Self> {
        if !Path::new(SSHD).exists() {
            eprintln!("sin {SSHD}: prueba saltada");
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        keygen(&p("host"), "ed25519");
        keygen(&p("ca"), "ed25519");
        std::fs::write(p("authorized"), "").unwrap();
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let d = dir.path().display();
        std::fs::write(
            p("sshd_config"),
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nPidFile none\n\
                 AuthorizedKeysFile {d}/authorized\nTrustedUserCAKeys {d}/ca.pub\n\
                 StrictModes no\nPermitRootLogin yes\nPasswordAuthentication no\n\
                 KbdInteractiveAuthentication no\n{extra}\n"
            ),
        )
        .unwrap();
        // OpenSSH 9.8 y posteriores vetan un rato a quien falla varias veces, y aquí se falla a
        // propósito. Las versiones anteriores no conocen la opción y no arrancarían con ella.
        let no_penalties = ["-o", "PerSourcePenalties=no"];
        let knows_penalties = Command::new(SSHD)
            .args(["-t", "-f"])
            .arg(p("sshd_config"))
            .args(no_penalties)
            .output()
            .unwrap()
            .status
            .success();
        let sshd = Command::new(SSHD)
            .args(["-D", "-e", "-f"])
            .arg(p("sshd_config"))
            .args(no_penalties.iter().filter(|_| knows_penalties))
            .stderr(std::fs::File::create(p("log")).unwrap())
            .spawn()
            .unwrap();
        let lab = Self {
            dir,
            port,
            _sshd: Kill(sshd),
        };
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                return Some(lab);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("sshd no arrancó: {}", lab.log());
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.path("log")).unwrap_or_default()
    }

    fn key(&self, name: &str, kind: &str) -> PathBuf {
        let path = self.path(name);
        keygen(&path, kind);
        path
    }

    fn authorize(&self, line: &str) {
        std::fs::write(self.path("authorized"), format!("{line}\n")).unwrap();
    }

    /// Firma `<key>.pub` con la CA y deja `<key>-cert.pub`.
    fn certify(&self, key: &Path, validity: &str) {
        let (ca, public) = (self.path("ca"), format!("{}.pub", key.display()));
        run(
            "ssh-keygen",
            &[
                "-q",
                "-s",
                ca.to_str().unwrap(),
                "-I",
                "prueba",
                "-n",
                &user(),
                "-V",
                validity,
                &public,
            ],
        );
    }

    fn cfg(&self, auth: SshAuth) -> SshConfig {
        SshConfig::new("127.0.0.1", self.port, user(), auth)
    }

    async fn connect(&self, auth: SshAuth) -> Result<(), SshError> {
        SshConnection::connect(&self.cfg(auth)).await.map(|_| ())
    }
}

fn file(path: &Path) -> SshAuth {
    SshAuth::PrivateKey {
        path: path.into(),
        passphrase: None,
        certificate: None,
    }
}

#[tokio::test]
async fn certificate_signed_by_the_ca_logs_in() {
    let Some(lab) = Lab::start("").await else {
        return;
    };
    for kind in ["ed25519", "rsa", "ecdsa"] {
        let key = lab.key(kind, kind);
        assert!(matches!(
            lab.connect(file(&key)).await,
            Err(SshError::AuthRejected)
        ));
        // `<llave>-cert.pub` se usa sola, sin configurar nada.
        lab.certify(&key, "-1h:+1h");
        lab.connect(file(&key))
            .await
            .unwrap_or_else(|e| panic!("{kind}: {e}\n{}", lab.log()));
        let cert = std::fs::read_to_string(lab.path(&format!("{kind}-cert.pub"))).unwrap();
        let pem = std::fs::read_to_string(&key).unwrap();
        let info = termx_ssh::inspect_certificate(&cert, &pem, None).unwrap();
        assert_eq!(
            (info.key_id.as_str(), info.principals),
            ("prueba", vec![user()])
        );
        lab.connect(SshAuth::PrivateKeyPem {
            pem,
            passphrase: None,
            certificate: Some(cert),
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn expired_or_foreign_certificate_is_explained() {
    let Some(lab) = Lab::start("").await else {
        return;
    };
    let key = lab.key("vieja", "ed25519");
    lab.certify(&key, "-2h:-1h");
    let err = lab.connect(file(&key)).await.unwrap_err();
    assert!(matches!(err, SshError::CertificateExpired), "{err}");
    // Con el certificado caducado, la llave sola sigue valiendo si está autorizada.
    let public = std::fs::read_to_string(lab.path("vieja.pub")).unwrap();
    lab.authorize(&public);
    lab.connect(file(&key)).await.unwrap();

    let other = lab.key("otra", "ed25519");
    let err = lab
        .connect(SshAuth::PrivateKey {
            path: other,
            passphrase: None,
            certificate: Some(lab.path("vieja-cert.pub")),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, SshError::BadCertificate(_)), "{err}");
}

#[tokio::test]
async fn agent_logs_in_with_its_keys() {
    let Some(lab) = Lab::start("MaxAuthTries 6").await else {
        return;
    };
    let socket = lab.path("agente.sock");
    let _agent = Kill(
        Command::new("ssh-agent")
            .args(["-D", "-a"])
            .arg(&socket)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let socket = socket.to_str().unwrap().to_string();
    let add = |path: &Path| {
        let out = Command::new("ssh-add")
            .arg(path)
            .env("SSH_AUTH_SOCK", &socket)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let agent = |fingerprint: Option<String>| SshAuth::Agent {
        socket: Some(socket.clone()),
        fingerprint,
    };

    let err = lab.connect(agent(None)).await.unwrap_err();
    assert!(matches!(err, SshError::AgentEmpty), "{err}");

    // La buena es la segunda, y es RSA (tiene que negociar SHA-2).
    add(&lab.key("a", "ed25519"));
    let good = lab.key("buena", "rsa");
    add(&good);
    lab.authorize(&std::fs::read_to_string(lab.path("buena.pub")).unwrap());
    lab.connect(agent(None))
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", lab.log()));

    let keys = termx_ssh::agent_keys(Some(&socket)).await.unwrap();
    assert_eq!(keys.len(), 2);
    let fp = |i: usize| Some(keys[i].fingerprint.clone());
    lab.connect(agent(fp(1))).await.unwrap();
    let err = lab.connect(agent(fp(0))).await.unwrap_err();
    assert!(matches!(err, SshError::AuthRejected), "{err}");

    // Demasiadas llaves antes de la buena: el servidor corta y se dice por qué.
    run(
        "env",
        &[&format!("SSH_AUTH_SOCK={socket}"), "ssh-add", "-q", "-D"],
    );
    for i in 0..8 {
        add(&lab.key(&format!("k{i}"), "ed25519"));
    }
    add(&good);
    let err = lab.connect(agent(None)).await.unwrap_err();
    assert!(matches!(err, SshError::AgentTooManyKeys(_)), "{err}");
    lab.connect(agent(fp(1))).await.unwrap();

    // Certificado cargado en el agente.
    lab.authorize("");
    let certified = lab.key("con-cert", "ed25519");
    lab.certify(&certified, "-1h:+1h");
    run(
        "env",
        &[&format!("SSH_AUTH_SOCK={socket}"), "ssh-add", "-q", "-D"],
    );
    add(&certified);
    lab.connect(agent(None))
        .await
        .unwrap_or_else(|e| panic!("{e}\n{}", lab.log()));
}

// ─────────────────────────────── Llave física ───────────────────────────────

enum Secret {
    Ed25519(ed25519_dalek::SigningKey),
    P256(p256::ecdsa::SigningKey),
}

/// Se comporta como una llave FIDO2: firma `SHA256(app) ‖ flags ‖ contador ‖ SHA256(mensaje)`.
struct SoftKey {
    secret: Secret,
    pin: Option<&'static str>,
    signatures: AtomicUsize,
}

impl SecurityKey for SoftKey {
    fn sign(&self, r: &SecurityKeyRequest) -> Result<SecurityKeySignature, SecurityKeyError> {
        assert_eq!(r.key_handle, b"credencial");
        assert_eq!(r.verify_user, self.pin.is_some());
        if self.pin != r.pin.as_deref() {
            return Err(SecurityKeyError::PinInvalid);
        }
        let n = self.signatures.fetch_add(1, Ordering::SeqCst) as u32;
        let flags = if self.pin.is_some() { 0x05 } else { 0x01 };
        let counter = 0x0102_0300 + n;
        let mut signed = Sha256::digest(r.application.as_bytes()).to_vec();
        signed.push(flags);
        signed.extend(counter.to_be_bytes());
        signed.extend(Sha256::digest(&r.message));
        let signature = match &self.secret {
            Secret::Ed25519(k) => {
                use ed25519_dalek::Signer;
                k.sign(&signed).to_bytes().to_vec()
            }
            Secret::P256(k) => {
                use p256::ecdsa::signature::Signer;
                let s: p256::ecdsa::Signature = k.sign(&signed);
                s.to_der().as_bytes().to_vec()
            }
        };
        Ok(SecurityKeySignature {
            flags,
            counter,
            signature,
        })
    }
}

#[derive(Default)]
struct Person {
    pins: Mutex<Vec<&'static str>>,
    /// Avisos de "toca la llave" recibidos.
    touches: Mutex<Vec<bool>>,
    retries: Mutex<Vec<bool>>,
}

#[async_trait::async_trait]
impl AuthInteraction for Person {
    async fn ask(&self, q: AuthQuestion) -> Option<Vec<String>> {
        assert_eq!(q.kind, QuestionKind::SecurityKeyPin);
        self.retries.lock().unwrap().push(q.retry);
        Some(vec![self.pins.lock().unwrap().remove(0).into()])
    }
    fn touch(&self, _host: &str, waiting: bool) {
        self.touches.lock().unwrap().push(waiting);
    }
}

fn soft_key(ecdsa: bool, pin: Option<&'static str>) -> (PrivateKey, Arc<SoftKey>) {
    let flags = if pin.is_some() { 0x05 } else { 0x01 };
    let (secret, data) = if ecdsa {
        let k = p256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap();
        let point = p256::ecdsa::VerifyingKey::from(&k).to_sec1_point(false);
        let public = public::SkEcdsaSha2NistP256::new(point, "ssh:");
        let data = SkEcdsaSha2NistP256::new(public, flags, *b"credencial").unwrap();
        (Secret::P256(k), KeypairData::SkEcdsaSha2NistP256(data))
    } else {
        let k = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let public = public::Ed25519PublicKey(k.verifying_key().to_bytes());
        let public = public::SkEd25519::new(public, "ssh:");
        let data = SkEd25519::new(public, flags, *b"credencial").unwrap();
        (Secret::Ed25519(k), KeypairData::SkEd25519(data))
    };
    let device = SoftKey {
        secret,
        pin,
        signatures: AtomicUsize::new(0),
    };
    (PrivateKey::new(data, "yubi").unwrap(), Arc::new(device))
}

fn sk_cfg(lab: &Lab, key: &PrivateKey, device: &Arc<SoftKey>, person: &Arc<Person>) -> SshConfig {
    let mut cfg = lab.cfg(SshAuth::PrivateKeyPem {
        pem: key.to_openssh(LineEnding::LF).unwrap().to_string(),
        passphrase: None,
        certificate: None,
    });
    cfg.hooks.interaction = Some(person.clone());
    cfg.hooks.security_key = Some(device.clone());
    cfg
}

#[tokio::test]
async fn sshd_accepts_security_key_signatures() {
    let Some(lab) = Lab::start("").await else {
        return;
    };
    for ecdsa in [false, true] {
        let (key, device) = soft_key(ecdsa, None);
        let person = Arc::new(Person::default());
        let cfg = sk_cfg(&lab, &key, &device, &person);

        // Sin autorizar: ni siquiera se molesta a la persona con el toque.
        lab.authorize("");
        let err = SshConnection::connect(&cfg).await.err().unwrap();
        assert!(matches!(err, SshError::AuthRejected), "{err}");
        assert_eq!(device.signatures.load(Ordering::SeqCst), 0);
        assert!(person.touches.lock().unwrap().is_empty());

        lab.authorize(&key.public_key().to_openssh().unwrap());
        if let Err(e) = SshConnection::connect(&cfg).await {
            panic!("ecdsa={ecdsa}: {e}\n{}", lab.log());
        }
        assert_eq!(*person.touches.lock().unwrap(), [true, false]);
        assert!(!key.fingerprint(HashAlg::Sha256).to_string().is_empty());
    }
}

#[tokio::test]
async fn verify_required_key_asks_for_the_pin() {
    let Some(lab) = Lab::start("PubkeyAuthOptions verify-required").await else {
        return;
    };
    let (key, device) = soft_key(false, Some("2468"));
    lab.authorize(&key.public_key().to_openssh().unwrap());
    let person = Arc::new(Person {
        pins: Mutex::new(vec!["1111", "2468"]),
        ..Default::default()
    });
    if let Err(e) = SshConnection::connect(&sk_cfg(&lab, &key, &device, &person)).await {
        panic!("{e}\n{}", lab.log());
    }
    assert_eq!(*person.retries.lock().unwrap(), [false, true]);

    // No se gastan todos los intentos: la llave se bloquearía.
    let person = Arc::new(Person {
        pins: Mutex::new(vec!["1", "2", "3"]),
        ..Default::default()
    });
    let err = SshConnection::connect(&sk_cfg(&lab, &key, &device, &person)).await;
    assert!(matches!(
        err.err(),
        Some(SshError::SecurityKey(SecurityKeyError::PinInvalid))
    ));
    assert_eq!(person.pins.lock().unwrap().len(), 1);
}
