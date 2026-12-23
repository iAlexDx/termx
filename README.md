# termx

Cliente SSH comercial para ingenieros de redes y DevOps (Rust + Tauri v2).
Arquitectura, plan por fases y detalles de la PoC: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
Métodos de acceso SSH (2FA, agente, certificados, llaves físicas, proxy): [docs/ACCESO-SSH.md](docs/ACCESO-SSH.md).

## App de escritorio

```bash
cd apps/desktop
pnpm install
pnpm tauri dev        # abre TermX; conecta a un equipo real o al simulador de abajo
pnpm tauri build      # instalador local (sin firmar)
```

En Linux hacen falta `libwebkit2gtk-4.1-dev`, `librsvg2-dev`, `libudev-dev` y `patchelf` (ver `.github/workflows/ci.yml`).

Qué hay (Fase 1): árbol de sesiones con herencia por carpetas, bóveda cifrada para contraseñas y
llaves, verificación de llaves de host (`known_hosts` propio), paleta `Ctrl+Shift+K`, split panes
(`Ctrl+Shift+D` / `Ctrl+Shift+E`), logs con marcas de tiempo y reconexión. Los datos viven en el
directorio de datos del SO (`TERMX_DATA_DIR` lo cambia). Idiomas: español e inglés (selector en la barra
de estado; la primera vez usa el del sistema). Para añadir uno, ver `apps/desktop/ui/src/i18n/`. Pruebas de la app real: [apps/desktop/e2e](apps/desktop/e2e/README.md).
Fase 2: SSH, Telnet y puerto serie; bastiones encadenados (ProxyJump), túneles `-L`/`-R`/`-D` (SOCKS5)
guardados en el perfil o abiertos en caliente, panel SFTP (soltar archivos para subir, arrastrar para mover)
y barra de snippets filtrada por fabricante.
Fase 5: licencias Free/Pro/Enterprise verificadas sin conexión (Multi-Exec, scripts y copiloto IA
son Pro), scripts Lua y Python contra la pestaña (`termx.cmd("show version")` pasa la paginación),
exportación portable de la bóveda y actualizaciones firmadas. Los instaladores salen de Actions →
**Instaladores y publicación** (ensayo en cada push a main; firmados al etiquetar `vX.Y.Z`, ver
[docs/RELEASE.md](docs/RELEASE.md)). Edición **Lite portable** sin instalación (datos en `TermX-data/` junto al
ejecutable; qué funciones incluye se configura en `editions.json`): [docs/EDITIONS.md](docs/EDITIONS.md). Licencia Pro de desarrollo para probar:
`cargo run -p termx-license-tool -- issue --dev --licensee "Mi laboratorio" --tier pro`.

## Prueba de concepto

```bash
cargo test --workspace                     # 131 tests (SSH, Telnet y serie reales contra un simulador)

# Simulador de equipos (acepta cualquier contraseña, solo 127.0.0.1)
cargo run --bin termx-fake-device -- --persona huawei --port 2222
# … con SFTP y Telnet: --sftp-root /tmp/sftp --telnet-port 2323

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
| `crates/termx-ssh` | Conexión russh, auth, banner, PTY con backpressure, algoritmos legacy, `known_hosts` (TOFU) |
| `crates/termx-fingerprint` | Motor pasivo de 4 capas: banner → prompt → errores → manual |
| `crates/termx-ai` | IA local opcional: interruptor, adaptadores Ollama / LM Studio / llama.cpp, sanitizador, riesgo |
| `crates/termx-session` | Sesión completa: SSH/PTY + fingerprinting + salida agrupada + log + control de flujo |
| `crates/termx-vault` | Bóveda local: Argon2id + AES-256-GCM para contraseñas y llaves |
| `crates/termx-profiles` | Árbol de sesiones guardadas con herencia por carpetas y búsqueda |
| `crates/termx-import` | Lee sesiones guardadas de otros clientes: `~/.ssh/config`, PuTTY, MobaXterm y SecureCRT |
| `crates/termx-testkit` | Simulador SSH de equipos (Cisco, Huawei, Comware, Juniper, MikroTik, Linux) |
| `crates/termx-license` | Licencias Ed25519 verificadas sin conexión, niveles y funciones |
| `crates/termx-scripting` | Scripts Lua (embebido, aislado) y Python (JSON-RPC) contra una sesión |
| `apps/termx-poc` | CLI de la PoC |
| `apps/termx-license-tool` | Herramienta del emisor de licencias (`keygen`, `issue`, `verify`) |
| `apps/desktop` | App Tauri v2: React + Tailwind + xterm.js; comandos IPC de sesión, bóveda, perfiles y known_hosts |
