//! Python externo: el script corre con el intérprete del sistema y el módulo `termx`
//! (JSON-RPC por stdin/stdout). Cancelar mata el proceso.

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::ScriptEvent;
use crate::ops::Ops;

const HELPER: &str = include_str!("termx.py");
static RUN: AtomicU32 = AtomicU32::new(0);

/// Intérpretes a probar, en orden.
fn candidates(custom: Option<String>) -> Vec<(String, Vec<String>)> {
    if let Some(c) = custom.filter(|c| !c.trim().is_empty()) {
        return vec![(c, vec![])];
    }
    let mut v = vec![
        ("python3".to_string(), vec![]),
        ("python".to_string(), vec![]),
    ];
    if cfg!(windows) {
        v.push(("py".to_string(), vec!["-3".to_string()]));
    }
    v
}

/// Primer intérprete que responde a `--version` con Python 3.
pub async fn find_python(custom: Option<String>) -> Option<(String, Vec<String>, String)> {
    for (exe, args) in candidates(custom) {
        let out = Command::new(&exe)
            .args(&args)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .await;
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(if out.stdout.is_empty() {
                &out.stderr
            } else {
                &out.stdout
            })
            .trim()
            .to_string();
            if out.status.success() && text.starts_with("Python 3") {
                return Some((exe, args, text));
            }
        }
    }
    None
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub async fn run(source: String, ops: Arc<Ops>, custom: Option<String>) -> Result<(), String> {
    let (exe, args, _) = find_python(custom)
        .await
        .ok_or("no se encontró Python 3 (python3, python o py -3)")?;
    let dir = TempDir(std::env::temp_dir().join(format!(
        "termx-py-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(&dir.0).map_err(|e| e.to_string())?;
    std::fs::write(dir.0.join("termx.py"), HELPER).map_err(|e| e.to_string())?;
    let script = dir.0.join("script.py");
    std::fs::write(&script, source).map_err(|e| e.to_string())?;

    let mut child = Command::new(&exe)
        .args(&args)
        .arg("-u")
        .arg(&script)
        .env("PYTHONPATH", &dir.0)
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("no se pudo lanzar {exe}: {e}"))?;
    let mut stdin = child.stdin.take().expect("stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let mut stderr = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let mut last_err = String::new();
    let mut stderr_open = true;

    let mut cancel = std::pin::pin!(async {
        loop {
            if ops.is_cancelled() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });

    loop {
        tokio::select! {
            line = stdout.next_line() => match line {
                Ok(Some(line)) => {
                    let reply = match serde_json::from_str::<Value>(&line) {
                        Ok(req) => dispatch(&ops, req).await,
                        // Algo escribió en el stdout real sin pasar por `termx`: se muestra.
                        Err(_) => { ops.log(line); continue; }
                    };
                    let mut text = reply.to_string();
                    text.push('\n');
                    if stdin.write_all(text.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = stdin.flush().await;
                }
                _ => break,
            },
            line = stderr.next_line(), if stderr_open => match line {
                Ok(Some(line)) => {
                    last_err = line.clone();
                    ops.event(ScriptEvent::Stderr { text: line });
                }
                _ => stderr_open = false,
            },
            _ = &mut cancel => {
                let _ = child.kill().await;
                return Err("cancelado".into());
            }
        }
    }
    // Lo que quede en stderr (traza de una excepción).
    while stderr_open {
        match stderr.next_line().await {
            Ok(Some(line)) => {
                last_err = line.clone();
                ops.event(ScriptEvent::Stderr { text: line });
            }
            _ => stderr_open = false,
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else if ops.is_cancelled() {
        Err("cancelado".into())
    } else if last_err.is_empty() {
        Err(format!("Python terminó con {status}"))
    } else {
        Err(last_err)
    }
}

async fn dispatch(ops: &Ops, req: Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let p = req.get("params").cloned().unwrap_or(json!({}));
    let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    let f = |k: &str| p.get(k).and_then(Value::as_f64);
    let result: Result<Value, String> = match req.get("method").and_then(Value::as_str) {
        Some("send") => ops
            .send(&s("text").unwrap_or_default())
            .await
            .map(|_| Value::Null),
        Some("cmd") => ops
            .cmd(
                &s("command").unwrap_or_default(),
                s("prompt").as_deref(),
                f("timeout"),
            )
            .await
            .map(|o| json!(o)),
        Some("expect") => ops
            .expect(&s("pattern").unwrap_or_default(), f("timeout"))
            .await
            .map(|m| json!(m)),
        Some("wait") => ops
            .wait(f("seconds").unwrap_or(0.0))
            .await
            .map(|_| Value::Null),
        Some("log") => {
            ops.log(s("text").unwrap_or_default());
            Ok(Value::Null)
        }
        Some("session") => Ok(json!(ops.info())),
        other => Err(format!("método desconocido: {other:?}")),
    };
    match result {
        Ok(v) => json!({ "id": id, "result": v }),
        Err(e) => json!({ "id": id, "error": e }),
    }
}
