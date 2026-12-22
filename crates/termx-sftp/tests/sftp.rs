//! SFTP contra el simulador (que sirve una carpeta temporal como `/`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use termx_sftp::{EntryKind, SftpClient, SftpError};
use termx_ssh::{SshAuth, SshConfig, SshConnection};
use termx_testkit::{self as sim, Persona, SimOptions};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "termx-sftp-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn client(root: &std::path::Path) -> (SshConnection, SftpClient) {
    let mut opts = SimOptions::new(Persona::Linux).unwrap();
    opts.sftp_root = Some(root.to_path_buf());
    let port = sim::spawn_with(opts, 0).await.unwrap();
    let conn = SshConnection::connect(&SshConfig::new(
        "127.0.0.1",
        port,
        "ops",
        SshAuth::Password("x".into()),
    ))
    .await
    .unwrap();
    let sftp = SftpClient::open(&conn).await.unwrap();
    (conn, sftp)
}

/// Contenido pseudoaleatorio reproducible.
fn blob(len: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

#[tokio::test]
async fn browse_create_rename_and_delete() {
    let root = temp("browse");
    std::fs::create_dir(root.join("configs")).unwrap();
    std::fs::write(root.join("b.txt"), b"hola").unwrap();
    std::fs::write(root.join("A.cfg"), b"hostname R1").unwrap();
    let (_conn, sftp) = client(&root).await;

    assert_eq!(sftp.home().await.unwrap(), "/");
    let l = sftp.list("/").await.unwrap();
    let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["configs", "A.cfg", "b.txt"],
        "carpetas primero, sin mayúsculas"
    );
    assert_eq!(l.entries[0].kind, EntryKind::Dir);
    assert_eq!(l.entries[2].size, 4);
    assert!(l.entries[2].modified.is_some());
    assert_eq!(l.entries[2].permissions, Some(0o644));

    sftp.mkdir("/configs/backup").await.unwrap();
    assert!(matches!(
        sftp.mkdir("/configs/backup").await,
        Err(SftpError::Exists(_) | SftpError::Protocol(_))
    ));
    sftp.rename("/A.cfg", "/configs/backup/R1.cfg")
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(root.join("configs/backup/R1.cfg")).unwrap(),
        b"hostname R1"
    );
    // No sobrescribe.
    assert!(matches!(
        sftp.rename("/b.txt", "/configs/backup/R1.cfg").await,
        Err(SftpError::Exists(_))
    ));
    assert!(matches!(
        sftp.list("/no-existe").await,
        Err(SftpError::NotFound(_))
    ));
    // Borrar una carpeta con contenido: 1 archivo + 2 carpetas.
    assert_eq!(sftp.remove("/configs").await.unwrap(), 3);
    assert!(!root.join("configs").exists());
    assert_eq!(sftp.remove("/b.txt").await.unwrap(), 1);
    assert!(sftp.list("/").await.unwrap().entries.is_empty());
}

#[tokio::test]
async fn upload_and_download_files_and_folders() {
    let root = temp("xfer-remote");
    let local = temp("xfer-local");
    let data = blob(700 * 1024 + 13); // varios bloques y uno parcial
    std::fs::write(local.join("firmware.bin"), &data).unwrap();
    std::fs::create_dir_all(local.join("backups/2026")).unwrap();
    std::fs::write(local.join("backups/r1.cfg"), b"hostname R1\n").unwrap();
    std::fs::write(local.join("backups/2026/r2.cfg"), b"hostname R2\n").unwrap();
    let (_conn, sftp) = client(&root).await;
    let never = AtomicBool::new(false);

    let mut last = None;
    let remote = sftp
        .upload(&local.join("firmware.bin"), "/", &never, |p| {
            last = Some(p.clone())
        })
        .await
        .unwrap();
    assert_eq!(remote, "/firmware.bin");
    let p = last.unwrap();
    assert_eq!(
        (p.done, p.total, p.files_done),
        (data.len() as u64, data.len() as u64, 1)
    );
    assert_eq!(std::fs::read(root.join("firmware.bin")).unwrap(), data);

    // Carpeta completa.
    sftp.upload(&local.join("backups"), "/", &never, |_| {})
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(root.join("backups/2026/r2.cfg")).unwrap(),
        b"hostname R2\n"
    );
    // Subir otra vez lo mismo: no se sobrescribe.
    assert!(matches!(
        sftp.upload(&local.join("backups"), "/", &never, |_| {})
            .await,
        Err(SftpError::Exists(_))
    ));

    // Bajar archivo y carpeta a otra carpeta local.
    let down = temp("xfer-down");
    let file = sftp
        .download("/firmware.bin", &down, &never, |_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), data);
    let mut files_total = 0;
    sftp.download("/backups", &down, &never, |p| files_total = p.files_total)
        .await
        .unwrap();
    assert_eq!(files_total, 2);
    assert_eq!(
        std::fs::read(down.join("backups/r1.cfg")).unwrap(),
        b"hostname R1\n"
    );
    assert!(down.join("backups/2026/r2.cfg").exists());
}

#[tokio::test]
async fn cancelled_transfers_leave_nothing_behind() {
    let root = temp("cancel-remote");
    let local = temp("cancel-local");
    std::fs::write(local.join("big.bin"), blob(2 * 1024 * 1024)).unwrap();
    std::fs::write(root.join("big.bin"), blob(2 * 1024 * 1024)).unwrap();
    let (_conn, sftp) = client(&root).await;

    let cancel = AtomicBool::new(false);
    let err = sftp
        .upload(&local.join("big.bin"), "/configs-nuevas", &cancel, |p| {
            if p.done > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .await;
    // La carpeta destino no existe → error al crear; da igual el motivo, nada queda.
    assert!(err.is_err());

    std::fs::create_dir(root.join("in")).unwrap();
    let cancel = AtomicBool::new(false);
    let err = sftp
        .upload(&local.join("big.bin"), "/in", &cancel, |p| {
            if p.done > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .await
        .err()
        .unwrap();
    assert!(matches!(err, SftpError::Cancelled), "{err}");
    assert!(
        !root.join("in/big.bin").exists(),
        "sin archivo remoto a medias"
    );

    let down = temp("cancel-down");
    let cancel = AtomicBool::new(false);
    let err = sftp
        .download("/big.bin", &down, &cancel, |p| {
            if p.done > 0 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .await
        .err()
        .unwrap();
    assert!(matches!(err, SftpError::Cancelled));
    assert_eq!(
        std::fs::read_dir(&down).unwrap().count(),
        0,
        "ni .part ni archivo"
    );
}

#[tokio::test]
async fn sftp_over_a_bastion_and_without_subsystem() {
    let bastion = sim::spawn(Persona::Linux, 0).await.unwrap();
    let root = temp("jump");
    std::fs::write(root.join("x"), b"1").unwrap();
    let mut opts = SimOptions::new(Persona::Linux).unwrap();
    opts.sftp_root = Some(root.clone());
    let target = sim::spawn_with(opts, 0).await.unwrap();
    let auth = || SshAuth::Password("x".into());
    let mut cfg = SshConfig::new("127.0.0.1", target, "ops", auth());
    cfg.jump = vec![SshConfig::new("127.0.0.1", bastion, "ops", auth())];
    let conn = SshConnection::connect(&cfg).await.unwrap();
    let sftp = SftpClient::open(&conn).await.unwrap();
    assert_eq!(sftp.list("/").await.unwrap().entries[0].name, "x");

    // Un equipo sin SFTP (el bastión del simulador no lo sirve): error claro.
    let plain = SshConnection::connect(&SshConfig::new("127.0.0.1", bastion, "ops", auth()))
        .await
        .unwrap();
    assert!(matches!(
        SftpClient::open(&plain).await,
        Err(SftpError::Unavailable(_))
    ));
}

#[tokio::test]
async fn read_tail_starts_at_a_whole_line() {
    let root = temp("tail");
    std::fs::write(root.join(".bash_history"), b"uno\ndos\ntres\n").unwrap();
    let (_conn, sftp) = client(&root).await;
    assert_eq!(
        sftp.read_tail("/.bash_history", 100).await.unwrap(),
        b"uno\ndos\ntres\n"
    );
    assert_eq!(
        sftp.read_tail("/.bash_history", 7).await.unwrap(),
        b"tres\n"
    );
    assert!(matches!(
        sftp.read_tail("/no-existe", 100).await,
        Err(SftpError::NotFound(_))
    ));
}
