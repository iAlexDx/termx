# Ediciones de TermX: Full y Lite portable

TermX se compila en dos **ediciones**. Son independientes de la **licencia** (Free/Pro/Enterprise):
una función tiene que estar en la edición *y* en el nivel de la licencia para usarse.

| | Full | Lite |
|---|---|---|
| Instalación | Instalador (`.msi`/`-setup.exe`, `.dmg`, `.deb`/`.rpm`/AppImage) | **Ninguna**: un archivo que se ejecuta donde esté |
| Datos | Directorio del SO (`%APPDATA%\com.termx.desktop`, `~/Library/Application Support/…`, `~/.local/share/…`) | Carpeta `TermX-data/` junto al ejecutable (USB, carpeta compartida…) |
| Actualizaciones | Automáticas y firmadas | Manuales: se descarga la nueva y se reemplaza el ejecutable |
| Identificador | `com.termx.desktop` | `com.termx.lite` (convive con la Full en el mismo equipo) |
| Funciones | Todas | Las de Full menos las que liste `editions.json` |

## Qué incluye cada edición

El recorte está en [`apps/desktop/src-tauri/editions.json`](../apps/desktop/src-tauri/editions.json),
no en el código:

```json
{
  "full": { "disabled": [] },
  "lite": { "disabled": ["updater"] }
}
```

Nombres válidos: `ai`, `multiExec`, `scripting`, `sftp`, `tunnels`, `serial`, `telnet`, `updater`.
Cambiar la lista y recompilar basta: los comandos de Rust de una función fuera de la edición responden
`notInEdition` (la UI lo traduce) y la interfaz esconde sus botones, sus acciones de la paleta y, en el
caso de Telnet/serie, la opción de protocolo. Un nombre desconocido hace fallar los tests
(`cargo test -p termx-desktop edition`), así que un error tipográfico no llega a una versión.

Lite solo deja fuera el actualizador, que no tiene sentido sin instalador. El recorte comercial no va
en esa lista sino en los **topes por nivel** (`termx_license::Limits`), porque una licencia Pro los quita
también en la versión portable:

| Sin licencia de pago | Free (instalable) | Lite (portable) |
|---|---|---|
| Sesiones guardadas | Sin límite | 25 |
| Snippets | Sin límite | 10 |
| Túneles abiertos a la vez (todas las sesiones) | 3 | 0 |
| IA local (explicar errores; el copiloto completo es Pro) | Sí | No |

Con Pro o Enterprise no hay topes en ninguna edición. Los comandos responden `limitProfiles`,
`limitSnippets`, `limitTunnels` (con el número en `limit`) o `aiNotInPlan`, y la UI los traduce.
Una función de `editions.json` queda fuera de la edición aunque haya licencia.
Si Lite deja fuera la IA, compilarla además con `--no-default-features --features lite` saca el crate
`termx-ai` del binario (más pequeño).

## Modo portable

* Lite siempre es portable (feature de Cargo `portable`, activada por `lite`).
* Cualquier compilación, también la Full, pasa a portable si junto al ejecutable hay un archivo vacío
  `TermX.portable`.
* La carpeta de datos es `TermX-data/` junto a:
  * Windows: el `.exe`.
  * Linux: el archivo `.AppImage` (no el montaje temporal desde el que corre).
  * macOS: la carpeta que contiene `TermX Lite.app`.
* Ahí van la bóveda cifrada, perfiles, `known_hosts`, licencia, scripts, registros y los datos del
  webview (WebView2 en Windows, WebKitGTK en Linux). En macOS, WebKit guarda sus datos internos
  (preferencias de la UI como tema e idioma) en `~/Library/WebKit/com.termx.lite`; las sesiones y
  credenciales sí van en `TermX-data/`.
* Si la carpeta no admite escritura (USB protegido, `.app` en cuarentena de Gatekeeper), TermX usa el
  directorio del SO y lo avisa en la barra de estado.
* `TERMX_DATA_DIR` sigue teniendo prioridad (pruebas).
* La barra lateral muestra los distintivos **Lite** y **Portable** (con la ruta de datos al pasar el ratón).

## Compilar

```bash
cd apps/desktop
# Linux → AppImage
pnpm tauri build --features lite --config src-tauri/tauri.lite.json --bundles appimage
# macOS → TermX Lite.app
pnpm tauri build --features lite --config src-tauri/tauri.lite.json --bundles app
# Windows → .exe suelto
pnpm tauri build --features lite --config src-tauri/tauri.lite.json --no-bundle
# Empaquetar como en la CI (zip / AppImage renombrado en dist-portable/)
node scripts/package-portable.mjs Linux ../../dist-portable
```

En CI, el flujo **Instaladores y publicación** compila las dos ediciones en los 3 SO. Lite sale como
artefacto `termx-lite-<SO>`:

* `TermX-Lite_<versión>_windows_x64.zip` → carpeta `TermX-Lite/` con `TermX Lite.exe` y `PORTABLE.txt`.
* `TermX-Lite_<versión>_linux_x86_64.AppImage`.
* `TermX-Lite_<versión>_macos_<arm64|universal>.zip` → `TermX Lite.app` y `PORTABLE.txt`.

Se firman igual que la Full (Authenticode, Developer ID + notarización; firmas de prueba en el ensayo).
Al etiquetar `vX.Y.Z` van al mismo borrador de versión, fuera de `latest.json` (Lite no se actualiza sola).

Requisitos: Windows necesita WebView2 (incluido en Windows 10/11 actualizados); el AppImage necesita FUSE
(o `--appimage-extract-and-run`).
