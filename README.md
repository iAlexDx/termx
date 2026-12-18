# termx

Cliente SSH comercial para ingenieros de redes y DevOps (Rust + Tauri v2).
Arquitectura, plan por fases y detalles de la PoC: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Prueba de concepto

```bash
cargo test --workspace                     # 21 tests (incluye SSH real contra un simulador)

# Simulador de equipos (acepta cualquier contraseña, solo 127.0.0.1)
cargo run --bin termx-fake-device -- --persona huawei --port 2222

# Sesión interactiva: el título de la ventana muestra fabricante · OS · modo en vivo
cargo run --bin termx-poc -- connect admin@127.0.0.1 -p 2222

# Reproducir una captura sin red
cargo run --bin termx-poc -- replay samples/bastion_to_juniper.txt

# IA local opcional (Ollama en localhost:11434). Ctrl+G inserta una sugerencia, nunca la ejecuta
cargo run --bin termx-poc -- connect admin@10.0.0.1 --ai --ask "muestra las interfaces caídas"

# Binario sin módulo de IA
cargo build -p termx-poc --no-default-features
```

| Crate | Papel |
|---|---|
| `crates/termx-ssh` | Conexión russh, auth, banner, PTY con backpressure, algoritmos legacy |
| `crates/termx-fingerprint` | Motor pasivo de 4 capas: banner → prompt → errores → manual |
| `crates/termx-ai` | IA local opcional: interruptor, adaptadores Ollama / LM Studio / llama.cpp, sanitizador, riesgo |
| `apps/termx-poc` | CLI de la PoC, actor de fingerprinting por sesión y simulador SSH |
