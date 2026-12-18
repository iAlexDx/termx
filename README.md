# termx

Cliente SSH comercial para ingenieros de redes y DevOps (Rust + Tauri v2).
Arquitectura, plan por fases y detalles de la PoC: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## App de escritorio (Fase 0)

```bash
cd apps/desktop
pnpm install
pnpm tauri dev        # abre TermX; conecta a un equipo real o al simulador de abajo
pnpm tauri build      # instalador local (sin firmar)
```

En Linux hacen falta `libwebkit2gtk-4.1-dev`, `librsvg2-dev` y `patchelf` (ver `.github/workflows/ci.yml`).
Los instaladores de prueba para los 3 SO salen de Actions → **Instaladores de prueba**.

## Prueba de concepto

```bash
cargo test --workspace                     # 25 tests (incluye SSH real contra un simulador)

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
| `crates/termx-session` | Sesión completa: SSH/PTY + actor de fingerprinting + salida agrupada para la UI |
| `crates/termx-testkit` | Simulador SSH de equipos (Cisco, Huawei, Comware, Juniper, MikroTik, Linux) |
| `apps/termx-poc` | CLI de la PoC |
| `apps/desktop` | App Tauri v2: React + Tailwind + xterm.js, comandos IPC de sesión |
