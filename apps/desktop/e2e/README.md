# Pruebas de la app real (Linux)

Conducen el binario de TermX con WebDriver (`tauri-driver` + `WebKitWebDriver`), sin mocks:
la UI habla con Rust y Rust con el simulador SSH.

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev webkit2gtk-driver xvfb
cargo install tauri-driver --locked

Xvfb :99 -screen 0 1400x860x24 &
cargo build -p termx-desktop -p termx-poc
(cd apps/desktop && pnpm dev) &                       # el binario debug carga la UI de Vite
target/debug/termx-fake-device --persona cisco --port 2222 &
DISPLAY=:99 TERMX_DATA_DIR=/tmp/termx-e2e-data tauri-driver --port 4444 &

node apps/desktop/e2e/phase1.mjs                      # capturas en /tmp/termx-e2e/shots
```

`phase1.mjs` recorre la Fase 1: crea la bóveda y una credencial, una carpeta que hereda
credencial, log, reconexión y color, una sesión dentro, acepta la llave del host, entra en
`conf t`, divide el panel (el segundo no vuelve a preguntar la llave), busca con la paleta,
mata el simulador (conexión perdida) y lo reinicia con **otra** llave: la app debe avisar del
cambio y, al aceptarlo, reconectar sola. Borra `/tmp/termx-e2e-data` antes de cada ejecución.

`perf.mjs` mide el binario release (`cargo build --release -p termx-desktop --features
tauri/custom-protocol`, con la UI compilada con `VITE_TERMX_E2E=1` para poder leer el buffer
del terminal): memoria con N pestañas, tiempo de apertura y un volcado grande.

```bash
target/release/termx-fake-device --persona cisco --port 2223 &
TABS=50 FLOOD_MB=1024 node apps/desktop/e2e/perf.mjs
```
