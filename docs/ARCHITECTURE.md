# TermX · Arquitectura, plan y prueba de concepto

> **Veredicto:** el stack Rust + Tauri v2 + Tokio + russh es el adecuado para TermX. Cumple los tres objetivos (poca RAM, alta concurrencia, UI sin bloqueos) **si se respetan seis reglas de diseño** (abajo). La PoC de este repositorio ya demuestra el camino crítico: SSH con PTY → motor de fingerprinting en 4 capas → contexto para una IA local que se puede apagar. 131 tests en verde, incluidas sesiones SSH, Telnet y serie reales contra un simulador de equipos. La Fase 0 dejó la app de escritorio con pestañas xterm.js y CI en Windows, macOS y Linux; la Fase 1 suma `known_hosts`, bóveda cifrada, árbol de sesiones con herencia, Ctrl+K, split panes, logs, reconexión y control de flujo de punta a punta; la Fase 2 añade bastiones encadenados, túneles L/R/D, SFTP, Telnet, puerto serie y snippets; la Fase 3 integra el fingerprinting en la interfaz (distintivo y color de pestaña), resalta la salida en tiempo real y añade Multi-Exec con advertencias; la Fase 4 añade la IA local opcional (interruptor maestro, detección de Ollama / LM Studio / llama.cpp, copiloto que inserta y nunca ejecuta) sin coste medible cuando está apagada; la Fase 5 la convierte en producto: licencias Free/Pro/Enterprise verificadas sin conexión, scripts Lua y Python, exportación portable de la bóveda, actualizaciones firmadas e instaladores firmados en los 3 SO (a falta de los certificados de Apple y Windows).

## 1. Validación del stack tecnológico

| Pieza | Veredicto | Por qué |
|---|---|---|
| Rust + Tokio | ✅ Sí | Sin GC, memoria predecible. Una sesión inactiva cuesta unos KB (tareas Tokio, no hilos del SO). |
| Tauri v2 (2.13) | ✅ Sí | Usa el WebView del sistema: instalador de ~10 MB y una fracción de la RAM de Electron. Capabilities v2 para restringir qué comandos puede invocar la UI. |
| russh 0.66 (+ russh-sftp 4) | ✅ Sí, con matriz de pruebas | Async nativo sobre Tokio, multiplexa PTY + SFTP + túneles sobre una conexión, `connect_stream` permite ProxyJump encadenado. Riesgo: equipos muy antiguos (solo `ssh-dss`/DH-group1). Se mitiga con el modo `legacy_algorithms` y probando pronto contra hardware real. |
| xterm.js 6 + addons WebGL / fit / search | ✅ Sí | El estándar de VS Code. En Linux (WebKitGTK) el WebGL puede fallar: caer a renderer DOM automáticamente. |
| serialport 4 | ⚠️ Con matiz | Es bloqueante. Usar `tokio-serial` o un hilo dedicado por puerto; nunca dentro de un comando async. |
| reqwest 0.13 | ✅ Sí | Sin TLS por defecto (solo loopback) → binario más pequeño. TLS solo si algún día hay proveedores remotos. |
| regex 1.13 | ✅ Sí | Motor de autómatas finitos sin backtracking: tiempo lineal garantizado, apto para ejecutarse sobre cada paquete. |

### Las seis reglas para RAM baja, concurrencia y cero bloqueos

1. **Un solo runtime.** Reutilizar el runtime Tokio de Tauri (`tauri::async_runtime`); no crear un segundo runtime.
2. **Comandos finos y async.** Los `#[tauri::command]` solo validan y envían mensajes a actores. CPU pesada (Argon2, búsquedas en logs grandes) va a `spawn_blocking`. El hilo principal (event loop del WebView) nunca espera.
3. **Un actor por sesión.** Cada sesión es una tarea Tokio dueña de su estado; la UI le habla por canales. Sin `Mutex` global sobre las sesiones.
4. **Streaming por `tauri::ipc::Channel`, no por eventos.** La salida del PTY se agrupa (≈8 ms o 32 KB) y se envía como bytes crudos por un `Channel` ordenado. Esto reduce miles de mensajes IPC por segundo a ~120.
5. **Backpressure de punta a punta.** Colas `mpsc` acotadas en Rust + control de flujo por *watermarks* de xterm.js (`write(data, callback)`): si la pestaña no da abasto, se deja de leer del socket y el servidor SSH frena. Un `cat` de 1 GB no congela nada ni dispara la RAM.
6. **Trabajo opcional = cero coste cuando está apagado.** El fingerprinting usa `try_send` (si se atrasa, descarta análisis, nunca pantalla). La IA no tiene ni cliente HTTP ni tareas cuando el interruptor está en OFF, y su panel React se carga con `React.lazy`.

Además: limitar el *scrollback* por pestaña (10 000 líneas por defecto, el mayor consumo de RAM real) y mandar los logs a disco; perfil release con `lto = "thin"`, `codegen-units = 1`, `strip = true`; verificar llaves de host con `known_hosts` propio (TOFU) usando `russh::keys::check_known_hosts`.

### Multilenguaje (requisito transversal)

TermX se distribuye al menos en **español e inglés**, y cada idioma nuevo debe costar solo un archivo de traducción.

- **UI:** módulo propio y sin dependencias en `apps/desktop/ui/src/i18n/`. `es.ts` es el idioma de referencia y `en.ts` está tipado como `Messages`: si falta o sobra una clave, no compila. `t("vault.unlockTitle", { path })` con claves comprobadas por TypeScript e interpolación `{x}`.
- **Idioma activo:** el que elija el usuario (selector en la barra de estado o con Ctrl+K, guardado entre sesiones) o, la primera vez, el del sistema; si no es uno soportado, inglés. `<html lang>` se actualiza. Cambiar de idioma no cierra sesiones: la UI se vuelve a pintar al momento.
- **Rust no traduce:** los comandos devuelven un `code` estable (`vaultLocked`, `authRejected`, `needsPassword`…) y la UI lo convierte al idioma activo (`i18n/errors.ts`). El `message` en español queda como detalle técnico para errores genéricos (SSH, E/S). El fingerprint llega como datos (fabricante, modo, hostname) y la pestaña lo muestra traducido.
- **Fuera de la UI:** las salidas del equipo nunca se traducen. Las notas de TermX en los logs de sesión y los mensajes del CLI de la PoC siguen en español (pendiente: idioma configurable para los logs).
- **Añadir un idioma:** copiar `en.ts`, traducir, registrarlo en `LANGUAGES` de `i18n/index.tsx`.

## 2. Arquitectura del sistema

```text
┌─ FRONTEND · WebView del SO · React 19 + TypeScript + Tailwind ───────────────────────────────┐
│                                                                                              │
│ Árbol de sesiones + Ctrl+K   Pestañas / split panes   Panel SFTP     Panel IA (lazy)         │
│ herencia de propiedades      xterm.js + WebGL         drag & drop    oculto si IA = OFF      │
└───────┬─────────────────────────────────────────────────┴────────────────────────────────────┘
        │ invoke(): connect, write, resize,               ▲ Channel<bytes>: salida del PTY
        │ multi_exec, sftp_*, ai_suggest                  │ Channel<Fingerprint>: vendor/OS/modo
════════╪═════ IPC Tauri v2 · solo comandos permitidos ═══╪═════════════════════════════════════
        ▼                                                 │
┌───────┴─ BACKEND RUST · runtime Tokio de Tauri ─────────┴────────────────────────────────────┐
│                                                                                              │
│ commands/ (capa fina) ──► AppState { SessionManager, Vault, AiController, License }          │
│                                                                                              │
│ ┌─ SessionManager · 1 actor Tokio por sesión ──────────────────────────────────────────────┐ │
│ │ Transport: SSH (russh) | Telnet | Serial                                                 │ │
│ │ salida PTY ─┬─► Batcher (8 ms / 32 KB) ─► Channel ─► xterm.js                            │ │
│ │             ├─► try_send ─► actor de fingerprinting ─► watch<Fingerprint> ─► UI          │ │
│ │             └─► Logger (archivo con timestamps)                                          │ │
│ │ PtyWriter ◄── teclado | snippets | Multi-Exec | "Insertar" de la IA                      │ │
│ └───────────────────┬──────────────────────────────────────────────────────────────────────┘ │
│                     │ snapshot bajo demanda (solo si IA = ON)                                │
│                     ▼                                                                        │
│ ┌─ Motor de Fingerprinting ────────────────┐      ┌─ AiController (interruptor) ───────────┐ │
│ │ C1 banner SSH                            │      │ OFF: sin adaptador, 0 RAM / 0 CPU      │ │
│ │ C2 prompt / MOTD                         │ ──►  │ ON : Sanitizer ─► AiAdapter (trait)    │ │
│ │ C3 errores de sintaxis                   │      │      Ollama | LM Studio | llama.cpp    │ │
│ │ C4 metadatos manuales                    │      │ Sugerencia + riesgo ─► "Insertar"      │ │
│ └──────────────────────────────────────────┘      └────────────────────┬───────────────────┘ │
│ Vault (Argon2id + AES-256-GCM) · License (Ed25519 offline) · Settings  │                     │
└───────┬────────────────────────────────────────────────────────────────┬─────────────────────┘
        │ SSH / Telnet / Serial                                          │ HTTP solo 127.0.0.1
        ▼                                                                ▼
  Linux · Cisco · Huawei · Juniper · Nokia ·                   Ollama :11434 · LM Studio :1234
  MikroTik · FortiGate · HP Comware / Aruba                    llama.cpp :8080 (procesos locales)
```

**Puntos clave**

- **Camino caliente** (salida del equipo a la pantalla): PTY → batcher → `Channel` → xterm.js. Nada más se interpone; el fingerprinting y el logger reciben una copia (`Bytes::clone` = un contador de referencias, sin copiar memoria).
- **Fingerprinting** es una máquina de estados pura y síncrona (sin I/O, sin async) dentro de su propio actor. Publica cambios por `watch`, que la UI usa para el distintivo de la pestaña, el color y las advertencias de Multi-Exec.
- **La IA nunca escucha en segundo plano.** El contexto (fabricante, OS, modo, últimas N líneas) se construye **bajo demanda** cuando el usuario pide ayuda, se sanitiza y se envía solo a `127.0.0.1`. La respuesta vuelve como texto para **insertar**; no existe ninguna ruta de código que la ejecute.
- **Desacople real:** `termx-ai` no depende de `termx-ssh` ni de `termx-fingerprint`. Recibe un DTO (`DeviceContext`). El puente (`to_ai_context`) vive en la app. Compilando con `--no-default-features` la IA ni siquiera entra en el binario.

### Motor de fingerprinting (cascada)

| Capa | Entrada | Ejemplos | Confianza |
|---|---|---|---|
| C1 Handshake | Banner `SSH-2.0-…` | `Cisco-1.25`, `HUAWEI-1.5`, `Comware-7.1`, `ROSSSH` | 0.7 (OpenSSH solo 0.25: también lo usan Junos, SR OS, AOS-CX) |
| C2 Prompt / MOTD | Última línea sin terminar (≤ 256 B) y textos de bienvenida, `show version` y avisos de modo (`System View: return to User View with Ctrl+Z.` = Comware) | `<HW>` / `[HW]`, `R1(config)#`, `user@mx>`, `A:PE#`, `[admin@MikroTik] >`, `FGT (interface) #` | 0.8 si la sintaxis es única; 0.6 si es compartida (Cisco/Aruba, Huawei/Comware) |
| C3 Errores | Líneas completas | `% Invalid input detected`, `Error: Unrecognized command`, `syntax error, expecting`, `bad command name` | 0.95 |
| C4 Manual | Etiqueta de la sesión | Vendor/OS configurado por el usuario | Desempata; con `force` gana siempre |

El **modo** (usuario / privilegiado / configuración) siempre sale del prompt. El prompt define una *familia sintáctica* y las demás capas eligen el fabricante dentro de ella: por ejemplo `<HPE-5130>` + banner `Comware` = HPE Comware, no Huawei. Si la familia cambia (saltaste de un bastion Linux a un router), la evidencia de errores anterior se descarta.

## 3. Estructura de carpetas

Lo marcado con ✅ ya existe en el repositorio.

```text
termx/
├── Cargo.toml                    ✅ workspace (edición 2024, perfil release optimizado)
├── package.json · pnpm-workspace.yaml
├── apps/
│   ├── desktop/                  ✅ aplicación Tauri v2 (esqueleto Fase 0)
│   │   ├── src-tauri/            ✅
│   │   │   ├── tauri.conf.json   ✅
│   │   │   ├── capabilities/     ✅ permisos por ventana (principio de mínimo privilegio)
│   │   │   └── src/
│   │   │       ├── main.rs · lib.rs      # builder, plugins, AppState
│   │   │       ├── state.rs              ✅ sesiones, bóveda, perfiles, known_hosts, IA (solo con feature `ai`), licencia, scripts en curso
│   │   │       ├── commands/             ✅ session, vault, profiles, known_hosts, host_key, tunnels, sftp, serial, snippets, highlight, multiexec, ai, license, scripts, updates
│   │   │       └── ipc/                  # batcher + Channel<bytes>, tipos exportados a TS
│   │   └── ui/                   ✅ Vite + React 19 + TypeScript + Tailwind 4
│   │       └── src/
│   │           ├── app/                  # layout, rutas, providers, atajos globales
│   │           ├── features/
│   │           │   ├── profiles/ · palette/ ✅ árbol con herencia, paleta Ctrl+K
│   │           │   ├── terminal/         # xterm.js, pestañas, splits, resaltado
│   │           │   ├── multiexec/        ✅ comando o teclado espejo a varias sesiones, con advertencias por fabricante/modo
│   │           │   ├── fingerprint/ · highlight/ ✅ distintivo y menú de fabricante en la pestaña, panel de resaltado
│   │           │   ├── vault/ · hostkey/ ✅ bóveda, diálogo TOFU, known_hosts
│   │           │   ├── sftp/ · snippets/ · tunnels/ · serial/ ✅ · license/ ✅ licencia y actualizaciones · scripts/ ✅ editor y registro
│   │           │   └── ai/               ✅ ajustes de IA y copiloto: chunks lazy, no se descargan si IA = OFF
│   │           ├── i18n/                 ✅ es (referencia) · en · errores por código
│   │           ├── ipc/                  # bindings tipados (generados)
│   │           └── stores/               # zustand, un store por feature
│   ├── termx-poc/                ✅ CLI de la PoC + simulador SSH de equipos
│   └── termx-license-tool/       ✅ herramienta del emisor: keygen, issue, verify (no se distribuye)
├── crates/
│   ├── termx-core/               ✅ tipos comunes a los transportes (TermEvent, Protocol)
│   ├── termx-session/            ✅ sesión SSH/Telnet/serie + actor de fingerprinting + salida agrupada + resaltado + log con marcas de tiempo + control de flujo + avisos de Multi-Exec
│   ├── termx-profiles/           ✅ árbol con herencia (incl. protocolo, bastión, túneles, serie), Ctrl+K, snippets
│   ├── termx-import/             ✅ sesiones de OpenSSH, PuTTY, MobaXterm y SecureCRT → ajustes de TermX, con bastiones y avisos
│   ├── termx-ssh/                ✅ russh: auth, PTY, banner, legacy, known_hosts (TOFU), ProxyJump encadenado, túneles L/R/D (SOCKS5)
│   ├── termx-sftp/               ✅ russh-sftp: listar, crear, renombrar, borrar recursivo, subir/bajar con avance y cancelación
│   ├── termx-serial/             ✅ tokio-serial (sin libudev): lista de puertos, 8N1 configurable, control de flujo
│   ├── termx-telnet/             ✅ negociación IAC (ECHO, SGA, NAWS, TTYPE), login automático, también vía bastión
│   ├── termx-fingerprint/        ✅ motor de 4 capas (puro, sin I/O)
│   ├── termx-highlight/          ✅ reglas regex → ANSI (respeta colores del equipo, se desactiva en pantalla alternativa: vim, top), reglas propias
│   ├── termx-risk/               ✅ riesgo de comandos con reglas locales (Multi-Exec y copiloto IA)
│   ├── termx-history/            ✅ historial de comandos del autocompletado, sin secretos
│   ├── termx-logging/            # logs por sesión con timestamps y rotación
│   ├── termx-scripting/          ✅ Lua 5.4 embebido y aislado (mlua) + Python externo por JSON-RPC, misma API (send/cmd/expect/wait/log/session)
│   ├── termx-vault/              ✅ Argon2id + AES-256-GCM, zeroize, exportación portable cifrada (fusiona sin borrar)
│   ├── termx-license/            ✅ licencias firmadas Ed25519, verificación offline, niveles y `Gate`
│   ├── termx-testkit/            ✅ simulador de 9 equipos: SSH (bastión, túneles, SFTP), Telnet y consola serie · LLM simulado (Ollama + API OpenAI)
│   └── termx-ai/                 ✅ OPCIONAL: interruptor, adaptadores, sanitizador, riesgo, idioma, líneas insertables sin Enter
│       └── src/providers/        ✅ ollama.rs · openai_compat.rs (LM Studio, llama.cpp)
├── samples/                      ✅ capturas de consola para `termx-poc replay` y tests · battery/: 99 capturas etiquetadas (criterio de la Fase 3)
├── docs/                         ✅ este documento · ADRs
└── .github/workflows/          ✅ ci.yml (fmt, clippy, tests en 3 SO) · release.yml (instaladores firmados y latest.json en etiqueta; ensayo con firmas de prueba en main/PR)
```

Por qué así: cada protocolo y cada capacidad es un crate independiente que se prueba sin UI. `apps/desktop` solo compone. Los *tiers* comerciales se aplican en dos niveles: features de Cargo para lo que no se distribuye en un binario y un `LicenseGate` en runtime para lo que se desbloquea con licencia.

## 4. Plan de desarrollo por fases

Estimaciones para 1–2 desarrolladores a tiempo completo; ajustar según el equipo.

| Fase | Duración | Entrega | Criterio de salida |
|---|---|---|---|
| **0 · Cimientos** | 1–2 sem | ✅ Workspace, ✅ CI en 3 SO, ✅ esqueleto Tauri con pestañas xterm.js conectadas a `termx-ssh` | ⏳ Conecta a un Linux y a un Cisco reales desde la app (pendiente de probar con equipos) |
| **1 · MVP núcleo SSH ultrarrápido** | 6–8 sem | ✅ Password y llaves (Ed25519, RSA), ✅ pestañas, ✅ split panes, ✅ árbol de sesiones con herencia, ✅ Ctrl+K, ✅ `known_hosts`, ✅ bóveda v1, ✅ logging con timestamps, ✅ reconexión, ✅ modo legacy | ✅ `cat` de 1 GB sin congelar la UI; ✅ sesión abierta < 1 s en LAN; ⚠️ 50 pestañas < 300 MB (598 MiB en Linux/Xvfb, ver abajo) |
| **2 · Conectividad** | 5–6 sem | ✅ ProxyJump/bastion encadenado, ✅ port forwarding L/R/D, ✅ panel SFTP con drag & drop, ✅ Serial, ✅ Telnet, ✅ barra de snippets | ✅ Matriz con los 7 fabricantes en verde **en el simulador** (45/45); ⏳ falta repetirla con equipos reales |
| **3 · Inteligencia pasiva** | 4–5 sem | ✅ Fingerprinting integrado (distintivo, color de pestaña, fabricante a mano), ✅ resaltado regex en tiempo real, ✅ Multi-Exec con advertencias (sesiones en modo config, fabricantes mezclados, sintaxis ajena, comandos peligrosos) | ✅ 99,0 % (98/99) sobre la batería de `samples/battery` **sintética**; ⏳ falta sumar capturas de equipos reales |
| **4 · IA local opcional** | 4–6 sem | Interruptor maestro, detección de Ollama / LM Studio / llama.cpp, panel copiloto, "Insertar en terminal", explicar error, clasificación de riesgo | Con IA en OFF, 0 MB y 0 % CPU adicionales medidos |
| **5 · V1.0 comercial** | 4–6 sem | ✅ Licencias Free/Pro/Enterprise, ✅ scripting Lua/Python, ✅ exportación portable de la bóveda, ✅ firma de código e instaladores en CI, ✅ auto-updater | ✅ Licencias verificadas offline; ⚠️ instaladores firmados en los 3 SO: el flujo está listo y probado con firmas de prueba, faltan los certificados de Apple y Windows (ver abajo) |
| **V2** | continuo | Sincronización cifrada de extremo a extremo, equipos y bóvedas compartidas, SSO, grabación y auditoría de sesiones, adaptadores IA externos con sanitización obligatoria, reglas de fingerprint y resaltado compartibles | — |

**Reparto por niveles (aplicado en la Fase 5):** Free = SSH, Telnet, Serial, SFTP, túneles, pestañas, bóveda local y su exportación, fingerprinting, resaltado, snippets. Pro = Multi-Exec (y teclado espejo), scripting, copiloto IA local. Enterprise = sincronización y bóvedas de equipo, políticas centralizadas, auditoría, SSO, proveedores IA corporativos.

### Estado de la Fase 0

| Punto | Estado |
|---|---|
| Workspace Cargo | ✅ 7 crates: `termx-ssh`, `termx-fingerprint`, `termx-ai`, `termx-session`, `termx-testkit`, `termx-poc`, `termx-desktop` |
| CI en 3 SO | ✅ `.github/workflows/ci.yml`: `cargo fmt --check`, `clippy -D warnings`, tests y build sin IA en Ubuntu, Windows y macOS; la UI se tipa y compila en los tres |
| Instaladores de prueba | ✅ `.github/workflows/bundle.yml` (manual o en push a `main`): `.deb`/`.AppImage`, `.msi`/`.exe` y `.dmg` **sin firmar**, como artefactos de Actions. En la Fase 5 lo sustituye `release.yml` |
| Esqueleto Tauri + xterm.js | ✅ `apps/desktop`: formulario de conexión rápida (password o llave, modo legacy), pestañas, xterm.js con WebGL y `fit`, título de pestaña con el fingerprint en vivo |
| Salida sin JSON | ✅ La salida viaja por `ipc::Channel` como `InvokeResponseBody::Raw` (ArrayBuffer), agrupada en lotes de hasta 64 KiB |
| Probado contra el simulador | ✅ App real en Linux (Xvfb) contra `termx-fake-device --persona cisco`: `enable` → `conf t` → error → `exit`; la pestaña pasa a `Cisco CiscoIos · modo Config · LAB-RT01` y muestra el cierre |
| Criterio de salida | ⏳ Conectar desde la app a un Linux y a un Cisco **reales** (necesita equipos) |

Fuera de la Fase 0 a propósito: `known_hosts` (la app acepta cualquier llave de host y muestra su huella, igual que la PoC), bóveda, perfiles guardados y bindings TS generados. Todo eso (salvo los bindings generados) está en la Fase 1.

### Estado de la Fase 1

| Punto | Estado |
|---|---|
| `known_hosts` (TOFU) | ✅ `termx-ssh::known_hosts`: archivo propio en formato OpenSSH (nunca toca `~/.ssh/known_hosts`), `HostKeyVerifier` asíncrono en russh. Host nuevo → diálogo con la huella (rechazar · solo esta vez · confiar y guardar). Llave distinta a la guardada → aviso rojo con la huella anterior. La app ya no acepta llaves a ciegas. Lista y borrado desde «Bóveda y seguridad» |
| Bóveda v1 | ✅ `termx-vault`: Argon2id (64 MiB, t=3) + AES-256-GCM, nonce nuevo en cada guardado, cabecera (sal, coste, versión) autenticada como AAD, `zeroize`, escritura atómica con permisos `0600`. Guarda contraseñas y llaves (pegadas, leídas de archivo o generadas Ed25519). La UI solo recibe metadatos; los secretos van de Rust a russh. Argon2 corre en `spawn_blocking` |
| Password y llaves | ✅ Password, llave en disco, llave de la bóveda (`SshAuth::PrivateKeyPem`), passphrase desde la bóveda. RSA negocia `rsa-sha2-256/512`. Llaves validadas al importarlas (`inspect_private_key`) |
| Árbol de sesiones con herencia | ✅ `termx-profiles`: carpetas y sesiones; todo campo vacío se hereda (host, puerto, usuario, autenticación, legacy, fabricante, log, reconexión, color, keepalive). `resolve` dice de dónde sale cada valor y el editor lo muestra («Heredar: sí (de Laboratorio)»). Arrastrar para mover, duplicar con contenido, borrar en cascada, `profiles.json` con escritura atómica |
| Ctrl+K | ✅ Paleta con búsqueda difusa por nombre, carpeta e IP + acciones. Dentro del terminal es `Ctrl+Shift+K` (`⌘K` en macOS): `Ctrl+K` a secas borra la línea en bash e IOS y se le pasa al equipo |
| Pestañas y split panes | ✅ Hasta 4 paneles por pestaña (`Ctrl+Shift+D` derecha, `Ctrl+Shift+E` abajo, `Ctrl+Shift+W` cerrar), color de pestaña por perfil, título con el fingerprint del panel activo |
| Logging con timestamps | ✅ `termx-session::log`: copia por `try_send` a un hilo de disco; texto plano sin ANSI, `[AAAA-MM-DD hh:mm:ss.mmm]` por línea, cabecera con host, banner y huella; nunca dos sesiones en el mismo archivo |
| Reconexión | ✅ `CloseReason` distingue `exited` (el equipo cerró), `connectionLost` (red/keepalive) y `local`. Enter o el botón reconectan en el mismo terminal (se conserva el scrollback); con «Reconectar si se cae» reintenta solo a 1, 2, 5, 10 y 20 s, y solo en `connectionLost` |
| Control de flujo | ✅ Regla 5 completa: xterm.js confirma (`ack_session`) lo pintado; con más de 2 MiB sin confirmar Rust deja de leer el canal hasta bajar de 512 KiB. Probado: 8 MiB sin acks se detiene en ~2 MiB y se reanuda al confirmar |
| Modo legacy | ✅ Ya existía; ahora es heredable por carpeta |
| Pruebas | ✅ 54 tests (`cargo test --workspace`) + E2E de la app real con WebDriver (`apps/desktop/e2e/`): crea bóveda y credencial, carpeta con herencia, sesión, diálogo TOFU, `enable`/`conf t`, split sin volver a preguntar, Ctrl+K, caída de red, aviso de llave cambiada al volver el equipo con otra llave, y reconexión automática |
| Pendiente | ⏳ Bindings TS generados (siguen a mano en `ui/src/ipc/`); auto-bloqueo de la bóveda por inactividad; paneles redimensionables; probar contra un Linux y un Cisco **reales** |

**Medidas** (binario release, Linux, Xvfb con render por software, 4 CPU; `apps/desktop/e2e/perf.mjs`):

| Criterio | Resultado |
|---|---|
| `cat` de 1 GB sin congelar | ✅ 1 GiB en 35,9 s (28,5 MiB/s). Fotogramas de la UI durante el volcado: mediana 32 ms, p99 63 ms, máximo 89 ms. Memoria pico 639 MiB con 400 MiB y con 1 GiB: no crece con el volumen |
| Sesión abierta < 1 s en LAN | ✅ ~0,3 s del clic al prompt contra el simulador local (incluye el sondeo de WebDriver) |
| 50 pestañas < 300 MB | ⚠️ 598 MiB en total: el backend Rust pasa de 96 a 108 MiB (≈0,25 MiB por sesión); el resto es el WebView: 241 MiB vacío en Xvfb, ~85 MiB el primer contexto WebGL y ~3 MiB por terminal. Ya se aplicó WebGL solo en la pestaña visible (−40 MiB). Hay que medirlo en Windows (WebView2) y macOS (WKWebView) con GPU real antes de decidir más cambios (terminales perezosos para pestañas nunca vistas, scrollback menor en segundo plano) |

### Estado de la Fase 2

| Punto | Estado |
|---|---|
| ProxyJump encadenado | ✅ `SshConfig.jump`: cada salto abre `direct-tcpip` en el anterior y monta el SSH siguiente encima (`connect_stream`). Cada salto verifica su llave con `known_hosts` (un diálogo por host nuevo) y los errores dicen qué bastión falló. En perfiles, «Saltar por» apunta a otra sesión guardada (heredable por carpeta; ciclos y más de 8 saltos se rechazan). Telnet también puede salir por un bastión |
| Túneles L/R/D | ✅ `termx-ssh::forward`: local (`-L`), remoto (`-R`, `tcpip-forward`) y dinámico SOCKS5 (`-D`, CONNECT IPv4/IPv6/dominio, sin auth). Contadores de conexiones y bytes, puerto 0 = asignado. Los del perfil se abren al conectar (si uno falla, la sesión sigue y el terminal lo avisa); el panel «Túneles» abre y cierra más en caliente. Escuchar fuera de loopback muestra aviso |
| SFTP | ✅ `termx-sftp` sobre la misma conexión SSH (también vía bastión). Panel lateral: navegar, crear carpeta, renombrar, borrar recursivo, descargar a la carpeta de descargas (o la personal), subir desde el diálogo o **soltando archivos del sistema** sobre el panel, y **arrastrar una fila sobre una carpeta** para moverla. Transferencias en segundo plano con avance, cancelación y escritura a `.part` |
| Telnet | ✅ `termx-telnet`: IAC con ECHO/SGA, NAWS (tamaño de ventana) y TTYPE, CR→CR NUL, login automático opcional con usuario/contraseña |
| Serie | ✅ `termx-serial`: velocidad, bits, paridad, parada y control de flujo; lista de puertos; perfiles de serie heredables. Sin dependencia de `libudev` (en Linux lee `sysfs`) |
| Snippets | ✅ Barra bajo el terminal: clic escribe en el panel activo (Enter opcional), clic derecho edita; filtro por fabricante detectado; también en Ctrl+K como «Snippet: nombre» |
| Matriz de fabricantes | ✅ `crates/termx-session/tests/matrix.rs`: 9 perfiles (Cisco, Huawei, HPE Comware, HPE Aruba, Juniper, Nokia, MikroTik, FortiGate, Linux) × SSH directo, SSH por 2 bastiones, Telnet, Telnet vía bastión y serie (pty) = **45/45** con fabricante y modo correctos y confianza ≥ 95 % |
| Pruebas | ✅ 89 tests + E2E de la app real (`apps/desktop/e2e/phase2.mjs`): perfil con bastión y túnel, dos diálogos de llave, túnel `-L` y SOCKS5 usados desde fuera, SFTP (carpeta nueva, subida, mover arrastrando, descarga), snippet filtrado por fabricante, Telnet con login automático e interfaz en inglés |
| Pendiente | ⏳ Repetir la matriz con **equipos reales** de los 7 fabricantes y con adaptadores USB-serie reales; ⏳ en Windows, `dragDropEnabled` de Tauri (activo para soltar archivos del sistema) desactiva el drag & drop HTML5 dentro del WebView: mover filas del SFTP y del árbol arrastrando hay que comprobarlo en WebView2 (alternativa: menú «Mover a…»); ⏳ BREAK en serie y reenvío de agente SSH |

Corregido de paso: el fabricante MikroTik se serializaba como `mikro_tik` y la UI esperaba `mikrotik` (salía «?» en la pestaña y el fingerprint manual de MikroTik no se podía guardar). Ahora es `mikrotik` y se sigue aceptando el valor antiguo.

### Estado de la Fase 3

| Punto | Estado |
|---|---|
| Batería de capturas | ✅ `samples/battery/`: 99 capturas etiquetadas (fabricante, modo, hostname y banner) de los 7 fabricantes + Linux y 9 saltos entre equipos (bastión → router, servidor de consolas → Junos, Cisco → Telnet a MikroTik…). Incluyen ANSI, paginación `--More--`, redibujados con CR y retroceso, syslog intercalado, IOS XR, ASA, NX-OS, AireOS, ArubaOS-Switch, VRP8, SR OS clásico y MD-CLI, VDOM de FortiGate, BusyBox y Kali. `crates/termx-fingerprint/tests/battery.rs` las pasa enteras y troceadas en fragmentos de 1 a 13 bytes: un caso solo acierta si las dos formas coinciden. **Son capturas escritas a partir de la sintaxis documentada de cada CLI, no grabadas de equipos reales**: para añadir una real basta con copiar la sesión a un `.txt` con la cabecera `#! vendor:` / `#! mode:` |
| Criterio ≥ 95 % | ✅ 98/99 = **99,0 %** (antes de esta fase, el mismo motor sacaba 83/99 = 83,8 %). El fallo que queda es honesto: un AOS-CX sin banner, MOTD ni errores tiene un prompt idéntico al de Cisco; se resuelve con el fabricante a mano |
| Mejoras del motor | ✅ Capa C2b de textos (MOTD, `show version`, avisos de modo) con lista de fabricantes que la familia del prompt filtra; se conserva al saltar de equipo si llegó después del último prompt del anterior. ✅ CR sin LF = redibujado de línea. ✅ IOS XR (`RP/0/RSP0/CPU0:PE1#`), AireOS (`(Cisco Controller) >`), BusyBox (`host:~#`), Kali en dos líneas. ✅ Cualquier contexto entre paréntesis es configuración (`(vlan-10)`, `(eth-A1)` de ArubaOS-Switch). ✅ Más errores: ASA, `% Ambiguous command`, `Too many parameters` de VRP/Comware, `MINOR: MGMT_CORE #…` de MD-CLI, `command parse error` de FortiOS |
| Distintivo y color de pestaña | ✅ Distintivo con el color del fabricante (`CSCO`, `HW`, `JNPR`…) y el modo (`usuario`, `priv`, `CONFIG` en rojo). La pestaña lleva un acento inferior rojo si algún panel está en configuración y ámbar si está en privilegiado. La barra de estado y el tooltip dicen qué capa decidió (`banner SSH`, `prompt / MOTD`, `mensaje de error`, `manual`) |
| Fabricante a mano | ✅ Clic derecho en la pestaña (o Ctrl+K, «Fabricante de la pestaña: …»): fuerza el fabricante (capa 4 con `force`, distintivo con `*`) o vuelve a la detección automática con la pista del perfil. Se conserva al reconectar |
| Resaltado en tiempo real | ✅ `termx-highlight` en el camino de salida de `termx-session`, **después** de copiar los bytes al fingerprinting y al log (el log no lleva colores de TermX). VT mínimo: solo pinta texto que el equipo no coloreó (SGR por defecto), se apaga en la pantalla alternativa (`?1049h`, `?1047h`, `?47h`: vim, top, less) y respeta secuencias partidas entre lotes. En volcados grandes retiene la última palabra hasta el lote siguiente (como mucho 10 ms) para no cortar `GigabitEthernet0/1`; el eco del teclado nunca espera. 12 reglas de serie (errores, avisos, syslog por severidad, estados malos/intermedios/buenos, IPv4, IPv6, MAC, interfaces) y reglas propias con color, negrita, mayúsculas y filtro por fabricante. Crate `regex`: sin retroceso, así que una regla mal escrita no puede congelar la sesión. Medido: 108 MiB/s en release, muy por encima de los 28 MiB/s del volcado de la Fase 1 |
| Configuración del resaltado | ✅ Panel «Resaltado»: interruptor general, encender/apagar cada regla, crear/editar/borrar reglas propias con validación en Rust mientras se escribe. Se guarda en `highlight.json` y llega al momento a todas las sesiones abiertas (canal `watch` con las reglas compiladas) |
| Autocompletado | ✅ Sin IA. `ui/src/features/completion` lee de la pantalla de xterm.js lo que hay entre el prompt y el cursor (no las teclas: una contraseña sin eco nunca se ve), así que funciona igual por SSH, Telnet, serie o local. **Historial** (`termx-history`, `history.json`): lo usado en este equipo y en otros del mismo fabricante y modo; no guarda lo que parece llevar un secreto ni lo que el equipo rechazó. **Rutas** y `.bash_history`/`.zsh_history`: por el canal SFTP de la sesión, y solo si es SSH, el fingerprint dice Linux y el prompt es de una shell del equipo al que se conectó; en equipos de red no se abre ningún canal, porque algunos cortan la conexión. Si un servidor la corta al abrirlo, no se reintenta con él. Aceptar inserta y nunca envía Enter; un comando destructivo solo sale en la lista, marcado |
| Multi-Exec | ✅ Barra Multi-Exec (botón de la barra de estado, Ctrl+K o `Ctrl+Shift+B`): destinos de cualquier pestaña con su distintivo, comando de una o varias líneas, o **teclado espejo** (lo que se escribe en el panel enfocado va a todos los destinos). `termx-session::multiexec` avisa de sesiones en modo configuración, fabricantes mezclados, **sintaxis de otro fabricante** (`display` hacia un Cisco, `show` hacia un Huawei), fabricante sin detectar, comando de configuración y comando destructivo (`termx-risk`, compartido con el copiloto IA). Lo grave pide confirmación con botón rojo. Escritura en paralelo; si una sesión falla, las demás siguen y la barra de estado dice a cuáles no llegó |
| Corregido de paso | ✅ Las pulsaciones podían llegar desordenadas al equipo (cada `invoke` es asíncrono; WebDriver lo provocó: `show ip interfaec`). Ahora hay una sola escritura en vuelo por sesión y lo tecleado mientras tanto se junta. ✅ Una pestaña oculta medía 0×0 y reajustaba el PTY a ~10 columnas: la salida de las pestañas en segundo plano llegaba partida. Ya no se ajusta mientras está oculta. ✅ El título de una conexión rápida incluye el puerto si no es el habitual |
| Pruebas | ✅ 104 tests (`cargo test --workspace`) + E2E de la app real (`apps/desktop/e2e/phase3.mjs`): Cisco, Huawei y Juniper a la vez; colores de IPv4, estados, interfaces y errores leídos del buffer de xterm.js; sin colores dentro de `pager` (pantalla alternativa); acento rojo de la pestaña Huawei en `system-view`; Multi-Exec con los tres avisos y la confirmación; envío sin confirmación cuando solo hay fabricantes mezclados; teclado espejo; fabricante a mano; regla propia aplicada en caliente; avisos en inglés. `phase1.mjs` y `phase2.mjs` siguen pasando |
| Pendiente | ⏳ Capturas de **equipos reales** en la batería (sobre todo AOS-CX, ArubaOS-Switch y Comware, los pares que comparten sintaxis); ⏳ snippets hacia los destinos de Multi-Exec; ⏳ importar/exportar reglas de resaltado (previsto en V2 como reglas compartibles) |

### Estado de la Fase 4

| Punto | Estado |
|---|---|
| Interruptor maestro | ✅ Ajustes → IA (botón «IA» de la barra de estado o Ctrl+K). **Apagada por defecto.** Apagada, `AiController` es un `RwLock` con `Disabled`: sin adaptador, sin cliente HTTP, sin tareas y sin sondeos. Se guarda en `ai.json`; si el usuario la dejó encendida, al arrancar se vuelve a encender en segundo plano (la UI muestra el punto parpadeando mientras tanto). Al apagar se pide a Ollama soltar el modelo (`keep_alive: 0`) y el panel se cierra |
| Opcional también al compilar | ✅ Feature `ai` en `termx-desktop` (activo por defecto). Con `--no-default-features` el crate `termx-ai` no entra en el binario y Ajustes → IA dice «no disponible»; la CI compila y pasa clippy también así |
| Detección | ✅ Botón «Detectar»: sondea en paralelo Ollama (`:11434`, `/api/tags`), LM Studio (`:1234`) y `llama-server` (`:8080`) (`/v1/models`), como mucho ~2 s, y lista los modelos. Solo cuando el usuario lo pulsa. Solo se aceptan direcciones de loopback (`localhost`, `127.0.0.1`, `::1`); cualquier otra se rechaza antes de abrir una conexión |
| Copiloto | ✅ Panel lateral (`Ctrl+Shift+G` / `⌘G`): pregunta en lenguaje natural o «Explicar el último error». El contexto se construye **en ese momento** (fingerprint + últimas N líneas, por defecto 40) y se sanitiza (secretos de Cisco, Huawei, Junos, FortiOS, llaves y tokens). Responde en el idioma de la UI. Cada respuesta dice con qué contexto se pidió (fabricante, modo, host, líneas). Las preguntas son de su sesión: en otra pestaña no aparecen, así que nunca se inserta en un equipo lo pensado para otro |
| Insertar, nunca ejecutar | ✅ `ai_insert` escribe **una línea** sin `\r`/`\n`, sin secuencias de escape ni caracteres de control (`termx_ai::insertable_line`); los saltos de línea que meta el modelo se convierten en comandos separados. El usuario pulsa Enter. Verificado en la app: tras insertar, la última línea del terminal es `<LAB-HW01>display interface brief` y el equipo no ha respondido |
| Riesgo de comandos | ✅ Calculado en local con `termx-risk` (las mismas reglas que Multi-Exec), por comando y para el conjunto; el modelo no decide. Configuración = etiqueta ámbar y aviso; destructivo = etiqueta roja, aviso, y **doble clic** para insertarlo («¿Seguro? Insertar») |
| Criterio «IA apagada = 0 MB y 0 % CPU» | ✅ Medido con `e2e/ai-perf.mjs` en release, Linux/Xvfb, 10 pestañas, 3 rondas alternas. Mediana con IA compilada y apagada frente al binario sin IA: memoria en reposo **530,0 frente a 535,8 MiB**, CPU en reposo **7,93 % frente a 7,90 %**, CPU de un volcado de 50 MiB **7,77 frente a 7,95 s**, hilos del proceso **27 y 27**. Las diferencias están dentro del ruido entre rondas (±5 MiB, ±1 punto). En todas las rondas: **0 peticiones** al motor simulado y **0 módulos de IA** descargados por la UI (`AiSettingsPanel` y `CopilotPanel` son chunks diferidos de 5–6 KB). El binario en disco pesa 0,9 MB más con IA (16,6 frente a 15,6 MB). El ~8 % de CPU en reposo es el renderizado por software de WebKit en Xvfb y aparece igual en los dos. Test de Rust: apagada no hay tareas vivas en el runtime; tras encender, usar y apagar se vuelve al mismo número |
| Simulador de LLM | ✅ `termx-testkit::llm` y el binario `termx-fake-llm`: habla la API de Ollama y la compatible con OpenAI en el mismo puerto, responde con reglas por fabricante e idioma, y `GET /__stats` cuenta las peticiones (así las pruebas comprueban que apagada no hay tráfico) |
| Pruebas | ✅ 112 tests (`cargo test --workspace`): parseo y saneado de respuestas, prompts en los dos idiomas, Ollama, LM Studio y llama.cpp contra el simulador, detección, cero tareas al apagar, ajustes que sobreviven a un reinicio. E2E `phase4.mjs` contra la app real: 0 tráfico apagada → detectar → encender → explicar un error de Huawei → insertar sin ejecutar → aviso destructivo con doble confirmación → Cisco con sintaxis de Cisco → inglés → apagar y comprobar que no hay más tráfico |
| Pendiente | ⏳ **Probar con modelos reales** (Ollama, LM Studio y `llama-server`): calidad de las respuestas por fabricante, tiempos con CPU y GPU, y qué modelos recomendar. ⏳ LM Studio y llama.cpp no tienen una API estándar para descargar el modelo al apagar: TermX suelta sus conexiones pero el modelo sigue cargado en esos motores. ⏳ Respuesta en streaming y cancelación real (ahora «Cancelar» descarta la respuesta, pero el motor termina de generarla). ⏳ Medir el criterio en Windows y macOS |

### Estado de la Fase 5

| Punto | Estado |
|---|---|
| Licencias | ✅ `termx-license`: texto `TERMX1.<JSON>.<firma Ed25519>` con titular, nivel, puestos, caducidad, «actualizaciones hasta» y complementos. La app solo lleva **llaves públicas**, fijadas al compilar (`TERMX_LICENSE_PUBKEYS`, varias para poder rotar); sin ellas, la de desarrollo. Verificación local, sin servidor de activación ni telemetría. Caducada o no cubierta = la app sigue en **Free**: nunca se bloquean sesiones ni bóveda. Una licencia alterada o de otro emisor se rechaza (`licenseSignature`). Se guarda en `license.key` tal cual y se aplica al momento, sin reiniciar |
| Niveles en la app | ✅ `AppState::require(Feature)` en Rust: Multi-Exec (también el teclado espejo), copiloto IA (encender, preguntar y el encendido al arrancar) y scripts devuelven `needsLicense` en Free. La UI muestra la función con un aviso «es de TermX Pro» y un botón a la licencia, en lugar de esconderla. Distintivo del nivel en la barra de estado |
| Herramienta del emisor | ✅ `termx-license keygen / issue / verify` (`apps/termx-license-tool`, no se distribuye). Guía en [docs/RELEASE.md](RELEASE.md) |
| Scripts | ✅ `termx-scripting`: **Lua 5.4** embebido (mlua, compilado dentro) sin `io`/`os`/`package`/`debug`, con tope de memoria (64 MiB) y cancelable en cualquier instrucción; **Python** del sistema (`python3`, `python` o `py -3`) con un módulo `termx` que habla JSON-RPC por stdin/stdout (`print` va al panel, no al equipo); cancelar mata el proceso. Misma API: `send`, `cmd`, `expect`, `wait`, `log`, `session`. `cmd` envía el comando, **pasa la paginación** (`--More--`, `---- More ----`, `---(more)---`, MikroTik) y devuelve la salida sin eco ni prompt. Regex del crate `regex` en los dos lenguajes (sin retroceso). La salida llega por una suscripción nueva de `SessionHandle::subscribe_output` (`broadcast`, sin coste si nadie escucha). Panel lateral con editor, ejemplos (`interfaces-caidas.lua`, `version.py`), ejecución contra la pestaña enfocada, registro y «Detener». Los scripts viven en `scripts/` del directorio de datos |
| Exportación de la bóveda | ✅ Archivo `.termx-vault` cifrado con una contraseña propia (Argon2id + AES-256-GCM, cabecera autenticada con fecha y número). En claro solo van la fecha y cuántas credenciales hay. Importar **fusiona**: añade las nuevas, gana la modificada más tarde, no duplica ni borra. Argon2id corre fuera del lock de la bóveda. Es Free |
| Actualizaciones | ✅ `tauri-plugin-updater` (con TLS del sistema): llave pública y dirección fijadas al compilar (`TERMX_UPDATER_PUBKEY`, `TERMX_UPDATER_ENDPOINT`). Sin llave, la app dice «sin actualizaciones automáticas» y no se conecta a nada. Con llave: consulta al arrancar (se puede apagar), muestra versión, fecha y notas, avisa si la licencia no cubre la versión nueva, descarga con progreso, **comprueba la firma** e instala; luego «Reiniciar». En depuración, las mismas variables en tiempo de ejecución apuntan a un servidor local (E2E) |
| Instaladores firmados | ✅ `release.yml` sustituye a `bundle.yml`. En etiqueta `vX.Y.Z`: exige llaves y certificados (si falta uno, falla), firma Authenticode con sello de tiempo, Developer ID + notarización + binario universal en macOS, paquetes del actualizador firmados, y crea un **borrador** de Release con `latest.json` y `SHA256SUMS`. En `main`, PR de empaquetado o a mano: **ensayo** con firma ad-hoc, certificado autofirmado y llave efímera, y `scripts/verify-bundle.mjs` comprueba cada firma. ⏳ **Faltan los certificados reales** (Apple Developer Program y un certificado de firma de código de Windows o Azure Trusted Signing): sin ellos el criterio «instaladores firmados en los 3 SO» no se puede cerrar |
| Corregido de paso | ✅ El actualizador con `rustls` activaba en todo el workspace un `reqwest` sin proveedor criptográfico y el cliente HTTP de la IA local entraba en pánico al crearse; se usa TLS del sistema (`native-tls`). ✅ El simulador pagina `show version` (Cisco) y `display version` (Huawei) |
| Pruebas | ✅ 131 tests (`cargo test --workspace`): firma, alteración, rotación, caducidad inclusiva, «actualizaciones hasta», complementos; Lua aislado (sin `io`/`os`/`require`, sin memoria infinita), cancelar bucles y esperas, Python con la misma API, excepciones y cancelación; **scripts contra sesiones SSH reales** del simulador (paginación de Cisco y Huawei, modo configuración, Junos); exportación cifrada sin texto en claro, contraseña incorrecta, cabecera alterada, fusión. E2E `phase5.mjs` contra la app real: Free con avisos Pro → licencia alterada rechazada → licencia Pro activada en caliente → actualización 0.2.0 encontrada y avisada como no cubierta → script Lua y Python contra Cisco → detener → Multi-Exec habilitado → exportar e importar la bóveda → inglés. `phase3.mjs` y `phase4.mjs` instalan una licencia Pro de desarrollo y siguen pasando |
| Pendiente | ⏳ Certificados de Apple y Windows y primera publicación real. ⏳ Si el repositorio sigue privado, un sitio público para `latest.json` y los instaladores. ⏳ Probar el ensayo de `release.yml` en los 3 SO (se ejecuta en el PR). ⏳ Instalar una actualización de punta a punta (en las E2E solo se consulta). ⏳ Snippets y scripts hacia los destinos de Multi-Exec |

## 5. Prueba de concepto

### Qué hace

```text
termx-poc connect admin@10.0.0.1 [-k ~/.ssh/id_ed25519] [--legacy] [--vendor huawei] [--ai]
termx-poc replay samples/huawei_vrp.txt [--banner SSH-2.0-HUAWEI-1.5] [--ai --ask "apaga la Gi0/0/2"]
termx-fake-device --persona cisco|huawei|comware|juniper|mikrotik|linux --port 2222
```

1. Conecta con russh, captura el banner (C1) y abre un PTY con shell.
2. Cada fragmento de salida va a la pantalla **y**, sin bloquear, al actor de fingerprinting (C2, C3). El título de la ventana muestra en vivo `Cisco CiscoIos · modo Config · LAB-RT01 · 95%`.
3. Con `--ai`, detecta el proveedor local, lista modelos y deja la IA lista. `Ctrl+G` construye el contexto en ese momento, pide la sugerencia y la **inserta** en la línea de comandos sin pulsar Enter. Sin `--ai` no se crea nada.

### Cómo se verificó

- `cargo test --workspace`: 21 tests. 10 del motor (prompts de los 7 fabricantes + Linux, desempate por banner, errores con prompt personalizado, salto bastion → router, prompts partidos entre paquetes, hostnames con guiones en VRP), 6 de la IA (solo loopback, interruptor apagado por defecto, sanitización de secretos, riesgo, parseo), 4 de punta a punta con SSH real contra el simulador y 1 con un Ollama simulado que confirma que el contexto viaja y los secretos no.
- Sesión interactiva real contra el simulador Cisco: `enable` → `conf t` → `end` → error → `exit`; el estado pasó por User → Privileged → Config → Privileged y la capa de errores subió la confianza al 95 %.
- `cargo clippy --all-targets` sin avisos; compila también con `--no-default-features` (binario sin IA).
- **No probado aún:** hardware real de cada fabricante ni un Ollama real (no había uno disponible en el entorno). Es lo primero de la Fase 0.

### Código clave

**Actor de fingerprinting por sesión** (`crates/termx-session/src/fingerprint.rs`): el camino caliente nunca espera.

```rust
pub fn observe(&self, chunk: &Bytes) {
    let _ = self.data_tx.try_send(chunk.clone()); // refcount, sin copia; si está lleno se descarta el análisis
}

tokio::spawn(async move {
    loop {
        tokio::select! {
            biased;
            Some(cmd) = cmd_rx.recv() => match cmd {
                Command::Banner(b) => publish(&state_tx, engine.on_banner(&b)),
                Command::Hint(h) => publish(&state_tx, engine.set_manual_hint(h)),
                Command::Snapshot { lines, reply } => {
                    while let Ok(chunk) = data_rx.try_recv() { publish(&state_tx, engine.feed(&chunk)); }
                    let _ = reply.send(SessionSnapshot {
                        fingerprint: engine.current().clone(),
                        recent_lines: engine.recent_lines(lines),
                    });
                }
            },
            chunk = data_rx.recv() => match chunk {
                Some(chunk) => publish(&state_tx, engine.feed(&chunk)),
                None => break,
            },
        }
    }
});
```

**Bucle de sesión** (`apps/termx-poc/src/main.rs`): un único escritor de pantalla.

```rust
let exit_status = loop {
    tokio::select! {
        ev = pty.events.recv() => match ev {
            Some(PtyEvent::Data(chunk)) => {
                stdout.write_all(&chunk).await?;   // en la app: batcher → Channel → xterm.js
                stdout.flush().await?;
                fp.observe(&chunk);                // copia no bloqueante al motor
            }
            Some(PtyEvent::Closed { exit_status }) => break exit_status,
            None => break None,
        },
        Ok(()) = fp_updates.changed() => {
            let title = status_line(&fp_updates.borrow_and_update());
            stdout.write_all(format!("\x1b]0;{title}\x07").as_bytes()).await?;
        }
        Some(notice) = notice_rx.recv() => stdout.write_all(notice.as_bytes()).await?,
    }
};
```

**Reglas de prompt** (`crates/termx-fingerprint/src/rules.rs`, extracto): de lo más específico a lo más genérico.

```rust
r(Family::RouterOs,  r"^\[(?P<user>[^@\]\s]+)@(?P<host>[^\]]+)\]\s*(?P<path>/[^>]*)?>\s*$", ...),
r(Family::SrosMd,    r"^\*?[AB]:(?P<user>[\w.\-]+)@(?P<host>[\w.\-]+)#\s*$", ...),
r(Family::Junos,     r"^(?P<user>[\w.\-]+)@(?P<host>[\w.\-]+)(?::[\w\-:]+)?(?P<sym>[>#])\s*$", ...),
r(Family::FortiOs,   r"^(?P<host>[\w.\-]+)\s(?:\((?P<ctx>[\w.\-]+)\)\s)?[#$]\s*$", ...),
r(Family::VrpHuawei, r"^\[[~*](?P<host>[^\[\]\s]+)\]\s*$", ...),           // VRP8: solo Huawei
r(Family::VrpLike,   r"^<(?P<host>[A-Za-z0-9][^<>\s]*)>\s*$", ...),        // Huawei o Comware
r(Family::CiscoLike, r"^(?P<host>[A-Za-z0-9][\w.\-/:]*)(?:\((?P<ctx>[^()]+)\))?(?P<sym>[>#])\s*$", ...),
```

**Interruptor de IA** (`crates/termx-ai/src/controller.rs`): apagado no existe nada.

```rust
enum State {
    Disabled,                                       // sin adaptador, sin cliente HTTP, sin tareas
    Enabled { adapter: Arc<dyn AiAdapter>, model: String, context_lines: usize },
}

pub async fn disable(&self) {
    let previous = std::mem::replace(&mut *self.state.write().expect("lock IA"), State::Disabled);
    if let State::Enabled { adapter, .. } = previous {
        adapter.release().await;                    // Ollama: keep_alive = 0 → descarga el modelo
    }
}
```

**Puerto de adaptadores** (`crates/termx-ai/src/adapter.rs`): añadir un proveedor es implementar esto.

```rust
#[async_trait]
pub trait AiAdapter: Send + Sync {
    fn kind(&self) -> ProviderKind;
    async fn probe(&self) -> Result<ProviderInfo, AiError>;   // disponibilidad + modelos
    async fn suggest(&self, ctx: &DeviceContext, task: &CopilotTask) -> Result<Suggestion, AiError>;
    async fn release(&self) {}
}
```

### Del CLI a Tauri (siguiente paso)

En la app, el bucle de salida cambia `stdout` por un `tauri::ipc::Channel`:

```rust
#[tauri::command]
async fn open_session(state: State<'_, AppState>, profile_id: String,
                      on_data: Channel<InvokeResponseBody>,
                      on_fingerprint: Channel<Fingerprint>) -> Result<SessionId, String> {
    state.sessions.open(profile_id, on_data, on_fingerprint).await.map_err(|e| e.to_string())
}
```

`on_data` recibe bloques agrupados como `InvokeResponseBody::Raw(Vec<u8>)` (ArrayBuffer en JS, sin JSON) que se escriben directamente con `term.write(new Uint8Array(buf))`.
