//! Doble factor, agente ausente y proxies, contra el simulador.

use std::sync::{Arc, Mutex};

use termx_ssh::{
    AuthInteraction, AuthQuestion, ProxyAuth, ProxyConfig, ProxyError, ProxyKind, QuestionKind,
    SshAuth, SshConfig, SshConnection, SshError,
};
use termx_testkit::{self as sim, Persona, SIM_CODE, SimAuth, SimOptions, proxy};

/// Contesta en orden lo que se le dé y anota las preguntas.
#[derive(Default)]
struct User {
    answers: Mutex<Vec<Option<&'static str>>>,
    asked: Mutex<Vec<AuthQuestion>>,
}

impl User {
    fn new(answers: &[Option<&'static str>]) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.to_vec()),
            asked: Mutex::default(),
        })
    }
    fn prompts(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        asked.iter().map(|q| q.fields[0].prompt.clone()).collect()
    }
}

#[async_trait::async_trait]
impl AuthInteraction for User {
    async fn ask(&self, q: AuthQuestion) -> Option<Vec<String>> {
        self.asked.lock().unwrap().push(q);
        let answer = self.answers.lock().unwrap().remove(0);
        answer.map(|a| vec![a.to_string()])
    }
    fn touch(&self, _host: &str, _waiting: bool) {}
}

async fn server(auth: SimAuth) -> u16 {
    let mut opts = SimOptions::new(Persona::Linux).unwrap();
    opts.auth = auth;
    sim::spawn_with(opts, 0).await.unwrap()
}

fn cfg(port: u16, auth: SshAuth, user: &Arc<User>) -> SshConfig {
    let mut c = SshConfig::new("127.0.0.1", port, "ops", auth);
    c.hooks.interaction = Some(user.clone());
    c
}

fn password(p: &str) -> SshAuth {
    SshAuth::Password(p.into())
}

async fn two_factor() -> u16 {
    server(SimAuth::PasswordThenCode {
        password: "buena".into(),
    })
    .await
}

#[tokio::test]
async fn saved_password_is_sent_and_only_the_code_is_asked() {
    let user = User::new(&[Some(SIM_CODE)]);
    let c = cfg(two_factor().await, password("buena"), &user);
    SshConnection::connect(&c).await.unwrap();
    assert_eq!(user.prompts(), ["Verification code: "]);
    let q = user.asked.lock().unwrap()[0].clone();
    assert_eq!(q.kind, QuestionKind::Server);
    assert!(!q.fields[0].echo);
}

#[tokio::test]
async fn wrong_password_or_code_is_rejected_and_cancel_is_its_own_error() {
    let port = two_factor().await;
    let user = User::new(&[]);
    let err = SshConnection::connect(&cfg(port, password("mala"), &user)).await;
    assert!(matches!(err.err(), Some(SshError::AuthRejected)));
    assert!(user.prompts().is_empty());

    let user = User::new(&[Some("000000")]);
    let err = SshConnection::connect(&cfg(port, password("buena"), &user)).await;
    assert!(matches!(err.err(), Some(SshError::AuthRejected)));

    let user = User::new(&[None]);
    let err = SshConnection::connect(&cfg(port, password("buena"), &user)).await;
    assert!(matches!(err.err(), Some(SshError::AuthCancelled)));
}

#[tokio::test]
async fn key_then_code() {
    let (pem, _) = termx_ssh::generate_ed25519("t").unwrap();
    let auth = SshAuth::PrivateKeyPem {
        pem,
        passphrase: None,
        certificate: None,
    };
    let user = User::new(&[Some(SIM_CODE)]);
    let c = cfg(server(SimAuth::KeyThenCode).await, auth, &user);
    SshConnection::connect(&c).await.unwrap();
    assert_eq!(user.prompts(), ["Verification code: "]);
}

#[tokio::test]
async fn bastion_with_two_factor_asks_for_its_own_host() {
    let user = User::new(&[Some(SIM_CODE)]);
    let bastion = cfg(two_factor().await, password("buena"), &user);
    let mut target = cfg(server(SimAuth::Any).await, password("x"), &user);
    let bastion_port = bastion.port;
    target.jump = vec![bastion];
    SshConnection::connect(&target).await.unwrap();
    assert_eq!(user.asked.lock().unwrap()[0].port, bastion_port);
}

#[tokio::test]
async fn missing_agent_is_explained() {
    let auth = SshAuth::Agent {
        socket: Some("/no/existe/agente.sock".into()),
        fingerprint: None,
    };
    let c = cfg(server(SimAuth::Any).await, auth, &User::new(&[]));
    let err = SshConnection::connect(&c).await.err().unwrap();
    assert!(matches!(err, SshError::AgentUnavailable(_)), "{err}");
}

fn via(kind: ProxyKind, port: u16, auth: Option<(&str, &str)>) -> ProxyConfig {
    ProxyConfig {
        kind,
        host: "127.0.0.1".into(),
        port,
        auth: auth.map(|(u, p)| ProxyAuth {
            username: u.into(),
            password: p.into(),
        }),
    }
}

const PAIRS: [(ProxyKind, proxy::Kind); 2] = [
    (ProxyKind::Http, proxy::Kind::Http),
    (ProxyKind::Socks5, proxy::Kind::Socks5),
];

#[tokio::test]
async fn proxies_carry_ssh_and_resolve_the_name_themselves() {
    let port = server(SimAuth::Any).await;
    for (kind, sim_kind) in PAIRS {
        for auth in [None, Some(("proxy", "secreta"))] {
            let p = proxy::spawn(sim_kind, auth, 0).await.unwrap();
            let mut c = cfg(port, password("x"), &User::new(&[]));
            // Este nombre no existe para nosotros: solo lo ve el proxy.
            c.host = "router.interno.invalid".into();
            c.proxy = Some(via(kind, p.port, auth));
            let conn = SshConnection::connect(&c)
                .await
                .unwrap_or_else(|e| panic!("{kind:?} {auth:?}: {e}"));
            conn.open_pty("xterm", 80, 24).await.unwrap();
            assert_eq!(p.targets(), [format!("router.interno.invalid:{port}")]);
        }
    }
}

#[tokio::test]
async fn proxy_failures_are_told_apart() {
    let port = server(SimAuth::Any).await;
    for (kind, sim_kind) in PAIRS {
        let p = proxy::spawn(sim_kind, Some(("proxy", "secreta")), 0)
            .await
            .unwrap();
        let fails = async |target: &str, port: u16, proxy: ProxyConfig| {
            termx_ssh::proxy::connect(&proxy, target, port).await.err()
        };
        for auth in [None, Some(("proxy", "mala"))] {
            let e = fails("127.0.0.1", port, via(kind, p.port, auth)).await;
            assert!(matches!(e, Some(ProxyError::Auth(_))), "{kind:?}: {e:?}");
        }
        let good = via(kind, p.port, Some(("proxy", "secreta")));
        let e = fails("127.0.0.1", 1, good.clone()).await;
        assert!(matches!(e, Some(ProxyError::Refused(_))), "{kind:?}: {e:?}");
        let e = fails("a\r\nX-Evil: 1", port, good).await;
        assert!(matches!(e, Some(ProxyError::Protocol(_))), "{e:?}");
        let e = fails("127.0.0.1", port, via(kind, 1, None)).await;
        assert!(matches!(e, Some(ProxyError::Unreachable { .. })), "{e:?}");
        // Un servidor SSH no es un proxy.
        let e = fails("127.0.0.1", port, via(kind, port, None)).await;
        assert!(
            matches!(e, Some(ProxyError::Protocol(_))),
            "{kind:?}: {e:?}"
        );
    }
}

/// El proxy es el del primer salto; al destino se llega por el bastión.
#[tokio::test]
async fn proxy_then_bastion() {
    let p = proxy::spawn(proxy::Kind::Socks5, None, 0).await.unwrap();
    let user = User::new(&[]);
    let mut bastion = cfg(server(SimAuth::Any).await, password("x"), &user);
    bastion.proxy = Some(via(ProxyKind::Socks5, p.port, None));
    let mut target = cfg(server(SimAuth::Any).await, password("x"), &user);
    let expected = format!("127.0.0.1:{}", bastion.port);
    target.jump = vec![bastion];
    SshConnection::connect(&target).await.unwrap();
    assert_eq!(p.targets(), [expected]);
}
