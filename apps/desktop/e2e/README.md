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

`phase2.mjs` recorre la Fase 2 con tres simuladores (bastión Linux, Huawei con SFTP y
MikroTik con Telnet):

```bash
mkdir -p /tmp/termx-e2e-sftp/docs /tmp/termx-e2e-upload
printf 'sysname LAB-HW01\n' > /tmp/termx-e2e-sftp/config.cfg
printf 'hostname LAB-RT01\n' > /tmp/termx-e2e-upload/running-config.txt
target/debug/termx-fake-device --persona linux --port 2230 &
target/debug/termx-fake-device --persona huawei --port 2231 --sftp-root /tmp/termx-e2e-sftp &
target/debug/termx-fake-device --persona mikrotik --port 2232 --telnet-port 2323 &
node apps/desktop/e2e/phase2.mjs
```

Crea una carpeta con credencial, un bastión y un equipo que salta por él con un túnel `-L`;
acepta las dos llaves, comprueba el túnel y un SOCKS5 abierto desde el panel, usa el SFTP
(carpeta nueva, subida por el mismo camino que soltar archivos, mover arrastrando, descarga),
crea un snippet solo para Huawei, abre Telnet con login automático contra MikroTik (el snippet
no aparece) y cambia a inglés.

`phase3.mjs` recorre la Fase 3 con tres simuladores (Cisco, Huawei y Juniper):

```bash
target/debug/termx-fake-device --persona cisco --port 2240 &
target/debug/termx-fake-device --persona huawei --port 2241 &
target/debug/termx-fake-device --persona juniper --port 2242 &
node apps/desktop/e2e/phase3.mjs
```

Abre las tres sesiones, lee del buffer de xterm.js el color de IPv4, estados, interfaces y
errores (`window.__termxColors`, solo en desarrollo o con `VITE_TERMX_E2E=1`), comprueba que
dentro de `pager` (pantalla alternativa) no se pinta nada y que la pestaña Huawei se marca en
rojo en `system-view`; usa Multi-Exec con sintaxis de Huawei hacia los tres (avisos y
confirmación), un `show` sin confirmación y el teclado espejo; fija a mano el fabricante de
una pestaña, crea una regla de resaltado propia que se aplica en caliente y termina en inglés.

`phase4.mjs` recorre la Fase 4 (IA local) con un Huawei, un Cisco y el **LLM simulado**
(`termx-fake-llm`, que habla la API de Ollama y la compatible con OpenAI de LM Studio y
llama.cpp, y responde con reglas fijas según el fabricante y el idioma del prompt):

```bash
target/debug/termx-fake-device --persona huawei --port 2250 &
target/debug/termx-fake-device --persona cisco --port 2251 &
target/debug/termx-fake-llm --port 11434 --delay-ms 700 &
node apps/desktop/e2e/phase4.mjs
```

Con la IA apagada (estado inicial) comprueba que el motor no recibe ninguna petición y que la
UI no ha descargado el código de IA. Después: Ajustes → IA → Detectar (encuentra «Ollama») →
Encender; copiloto → «Explicar el último error» tras un `show` en Huawei → insertar la
corrección y verificar que queda escrita **sin ejecutarse**; «apaga la GigabitEthernet0/0/2»
→ aviso de destructivo y `shutdown` que no se inserta al primer clic; segunda pestaña Cisco con
sintaxis de Cisco; explicación en inglés; apagar → el motor recibe la orden de soltar el modelo
y no vuelve a recibir nada.

`ai-perf.mjs` mide el criterio «IA apagada = 0 MB y 0 % de CPU». Se ejecuta con dos binarios
release, uno con IA (apagada) y otro compilado sin ella, y se comparan memoria, hilos y CPU:

```bash
cargo build --release -p termx-desktop --features tauri/custom-protocol && cp target/release/termx-desktop /tmp/termx-ai
cargo build --release -p termx-desktop --no-default-features --features tauri/custom-protocol && cp target/release/termx-desktop /tmp/termx-noai
target/release/termx-fake-device --persona cisco --port 2260 &
target/release/termx-fake-llm --port 11434 &
# tauri-driver con TERMX_DATA_DIR vacío antes de cada ejecución
APP=/tmp/termx-ai LABEL=con-ia-apagada node apps/desktop/e2e/ai-perf.mjs
APP=/tmp/termx-noai LABEL=sin-ia node apps/desktop/e2e/ai-perf.mjs
```

`builtin-ai.mjs` recorre el **motor de IA integrado**: TermX propone su propio motor, descarga
un modelo (desde un servidor local lento, para ver progreso y cancelación), importa un `.gguf`,
arranca el motor y el copiloto responde a través de él. `termx-fake-llm` hace de `llama-server`:

```bash
target/debug/termx-fake-device --persona huawei --port 2250 &
DISPLAY=:99 TERMX_DATA_DIR=/tmp/termx-e2e-data \
  TERMX_LLAMA_SERVER=$PWD/target/debug/termx-fake-llm \
  TERMX_AI_DOWNLOAD_BASE=http://127.0.0.1:8899 tauri-driver --port 4444 &
node apps/desktop/e2e/builtin-ai.mjs
```

`import.mjs` importa sesiones de otros clientes (OpenSSH, PuTTY, MobaXterm y SecureCRT) y conecta
con una a través de su bastión, los dos con una llave `.ppk`, y con otra por un proxy HTTP. Prepara ella misma los archivos en
`/tmp/termx-e2e-import-home`, que debe ser el `HOME` de la app (necesita `puttygen`):

```bash
DISPLAY=:99 HOME=/tmp/termx-e2e-import-home TERMX_DATA_DIR=/tmp/termx-e2e-data tauri-driver --port 4444 &
node apps/desktop/e2e/import.mjs
```

`themes.mjs` recorre los temas de color (Violeta, Océano, Bosque, Brasa y Claro) con un Cisco:
comprueba el fondo de cada tema, el menú de temas y que el elegido se recuerda al recargar.

```bash
target/debug/termx-fake-device --persona cisco --port 2240 &
node apps/desktop/e2e/themes.mjs
```

`phase5.mjs` recorre la Fase 5 (licencias, actualizador, scripts y exportación de la bóveda) con
un Cisco simulado y un servidor de actualizaciones local que el propio script levanta en
`127.0.0.1:8765`. El binario debe compilarse permitiendo HTTP para el actualizador (solo para esta
prueba) y `tauri-driver` debe arrancar con la llave pública de prueba:

```bash
TAURI_CONFIG='{"plugins":{"updater":{"pubkey":"","endpoints":[],"dangerousInsecureTransportProtocol":true}}}' \
  cargo build -p termx-desktop -p termx-poc -p termx-license-tool
mkdir -p /tmp/termx-e2e-updater && cd apps/desktop
pnpm tauri signer generate --ci -p "" -w /tmp/termx-e2e-updater/key
head -c 200000 /dev/urandom > /tmp/termx-e2e-updater/TermX_0.2.0_amd64.AppImage
pnpm tauri signer sign -k "$(cat /tmp/termx-e2e-updater/key)" -p "" /tmp/termx-e2e-updater/TermX_0.2.0_amd64.AppImage
cd ../..
target/debug/termx-fake-device --persona cisco --port 2260 &
DISPLAY=:99 TERMX_DATA_DIR=/tmp/termx-e2e-data TERMX_UPDATER_PUBKEY="$(cat /tmp/termx-e2e-updater/key.pub)" \
  TERMX_UPDATER_ENDPOINT=http://127.0.0.1:8765/latest.json tauri-driver --port 4444 &
node apps/desktop/e2e/phase5.mjs
```

Empieza en Free (borra el directorio de datos): Multi-Exec y scripts muestran el aviso Pro;
una licencia alterada (pro → enterprise) se rechaza y la buena activa Pro sin reiniciar; la
actualización 0.2.0 aparece y se avisa de que la licencia no la cubre; ejecuta los scripts de
ejemplo (Lua y Python) contra el Cisco con paginación y detiene uno que espera; exporta la bóveda
(el archivo no lleva nada en claro) y la reimporta sin duplicar; y cambia a inglés. Sin el `.sig`
de prueba, el tramo del actualizador se salta.

Desde la Fase 5, Multi-Exec y el copiloto son Pro: `phase3.mjs` y `phase4.mjs` escriben antes una
licencia Pro de desarrollo en el directorio de datos (`e2e/license.mjs`, necesita
`target/debug/termx-license`).

`logging.mjs` recorre los logs de sesión personalizables: ajuste global (registrar todo,
plantilla `%f/%n_%Y-%m-%d_%t.log`, marca `[%h:%M:%s.%l] `), regex inválida (la vista previa
lo dice y no se guarda), carpeta con plantilla y regex propias, sesión que hereda y cambia
fin de línea (CRLF) y «añadir al final». Conecta y comprueba el archivo real en
`$TERMX_DATA_DIR/logs/Clientes/lab-local/`. Usa el simulador Cisco del puerto 2222.

```bash
TERMX_DATA_DIR=/tmp/termx-e2e-data node apps/desktop/e2e/logging.mjs   # capturas en /tmp/termx-e2e/logging
```

`newtab.mjs` recorre la pestaña nueva con línea de comando y la terminal local (un Cisco por
SSH y un MikroTik por Telnet):

```bash
target/debug/termx-fake-device --persona cisco --port 2250 &
target/debug/termx-fake-device --persona mikrotik --port 2252 --telnet-port 2353 &
SHELL=/bin/bash node apps/desktop/e2e/newtab.mjs
```

Escribe `ssh 127.0.0.1@admin -p 2250` (usuario y host al revés: lo corrige y avisa), comprueba
que los campos se llenan y que editar el puerto reescribe el comando, conecta con Enter (pide
la contraseña), cambia a "Línea de comando" (recientes, error de puerto, Telnet), cambia a
"Terminal local" (bash real; `ssh …` escrito ahí abre su propia pestaña de TermX) y termina en
inglés. Deja el modo por defecto ("Formulario + comando") para las demás pruebas.

`access.mjs` recorre los métodos de acceso. Arranca sus propios simuladores (puertos 2270-2272)
y mete una llave de prueba en el agente que ve la app, así que conviene un `ssh-agent` aparte.
La UI tiene que ir compilada: con `pnpm dev`, React monta cada terminal dos veces y el código
se pediría dos veces.

```bash
eval "$(ssh-agent)"                                   # antes de tauri-driver: la app lo hereda
(cd apps/desktop && VITE_TERMX_E2E=1 pnpm build && pnpm exec vite preview --port 5173) &
DISPLAY=:99 TERMX_DATA_DIR=/tmp/termx-e2e-data tauri-driver --port 4444 &
node apps/desktop/e2e/access.mjs
```

Entra con contraseña de la bóveda y código por un SOCKS5 con usuario (cancelando una vez), entra
con el agente desde una sesión guardada y desde la conexión rápida, y enseña en inglés el PIN y
el aviso de tocar la llave (con eventos simulados: no hay llave física).

`completion.mjs` recorre el autocompletado y arranca él mismo un Cisco (2270) y un Linux (2271)
simulados: en el Cisco comprueba que se ofrece lo ya ejecutado, que no se guardan contraseñas ni
comandos rechazados y que la UI **no pide ningún canal SFTP**; en el Linux, rutas y `.bash_history`;
en la terminal local, que Tab sigue llegando a bash; y termina apagándolo en Ajustes.

```bash
SHELL=/bin/bash node apps/desktop/e2e/completion.mjs
```
