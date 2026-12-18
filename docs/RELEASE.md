# Publicar TermX: licencias, firma de código y actualizaciones

Esta guía es para quien publica TermX. Hay **cuatro llaves**, y ninguna está en el repositorio:

| Llave | Para qué | Dónde vive |
|---|---|---|
| Emisor de licencias (Ed25519) | Firmar licencias Pro/Enterprise | Solo en el equipo de quien vende las licencias (mejor en un gestor de contraseñas o HSM) |
| Actualizador (minisign de Tauri) | Firmar los paquetes que descarga el auto-updater | Secreto de GitHub `TAURI_SIGNING_PRIVATE_KEY` |
| Apple Developer ID Application | Firmar y notarizar la app de macOS | Secretos `APPLE_*` |
| Certificado de firma de código de Windows | Firma Authenticode del `.exe` y del `.msi` | Secreto `WINDOWS_CERTIFICATE` |

Si alguna de las llaves privadas se filtra, hay que rotarla: las licencias y el actualizador
aceptan varias llaves públicas a la vez (ver «Rotar una llave»).

## 1. Llave del emisor de licencias

```bash
cargo run -p termx-license-tool -- keygen --out ~/termx-emisor.key
# Semilla privada: ~/termx-emisor.key
# Llave pública:   pN7…=
```

En GitHub → *Settings → Secrets and variables → Actions → Variables*, crea
`TERMX_LICENSE_PUBKEYS` con la llave pública. Es una **variable**, no un secreto: es pública y va
dentro del binario. El flujo de publicación se niega a compilar sin ella; las compilaciones sin
esa variable (desarrollo, pruebas) solo aceptan licencias firmadas con la llave de desarrollo,
cuya privada sí está en el repositorio (`crates/termx-license/src/issuer.rs`).

### Emitir una licencia

```bash
cargo run -p termx-license-tool -- issue --key ~/termx-emisor.key \
  --licensee "ACME Networks S.A." --email noc@acme.example \
  --tier pro --seats 10 --expires 2027-12-31 --updates-until 2027-12-31 > acme.lic

cargo run -p termx-license-tool -- verify acme.lic --pubkey pN7…=
```

* `--tier`: `free`, `pro` o `enterprise`. `--feature scripting` añade una función suelta a otro nivel.
* `--expires`: último día de validez. Sin ella, perpetua. Al caducar, la app vuelve a **Free** (no se bloquea nada).
* `--updates-until`: la licencia cubre las versiones **publicadas** hasta ese día. Una versión
  posterior funciona en Free con esa licencia y el actualizador avisa antes de instalarla.
* El cliente pega el texto `TERMX1.…` o abre el archivo `.lic` en *Licencia y actualizaciones*.
  La comprobación es local; no hay servidor de activación. `--seats` es informativo.

## 2. Llave del actualizador

```bash
cd apps/desktop
pnpm tauri signer generate -w ~/termx-updater.key       # pide una contraseña
```

* Secreto `TAURI_SIGNING_PRIVATE_KEY`: el contenido de `~/termx-updater.key`.
* Secreto `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: su contraseña.
* Variable `TERMX_UPDATER_PUBKEY`: el contenido de `~/termx-updater.key.pub`.
* Variable opcional `TERMX_UPDATER_ENDPOINT`: dónde está `latest.json`. Por defecto
  `https://github.com/iAlexDx/termx/releases/latest/download/latest.json`. **Si el repositorio es
  privado, los clientes no pueden descargar de sus Releases**: publica las versiones en un
  repositorio público solo de descargas, o en un bucket/CDN, y apunta esta variable allí.

Sin la llave privada no se pueden publicar actualizaciones para las instalaciones existentes:
guárdala con copia de seguridad.

## 3. macOS: Developer ID y notarización

Hace falta una cuenta del Apple Developer Program (99 USD/año).

1. Crea un certificado **Developer ID Application** y expórtalo desde Llavero como `.p12`.
2. Secretos:
   * `APPLE_CERTIFICATE`: `base64 -i certificado.p12 | pbcopy`
   * `APPLE_CERTIFICATE_PASSWORD`: la contraseña del `.p12`
   * `APPLE_SIGNING_IDENTITY`: p. ej. `Developer ID Application: Tu Nombre (TEAMID1234)`
3. Notarización, una de las dos:
   * Apple ID: `APPLE_ID`, `APPLE_PASSWORD` (contraseña de app de appleid.apple.com) y `APPLE_TEAM_ID`.
   * API de App Store Connect: `APPLE_API_ISSUER`, `APPLE_API_KEY` (id de la llave) y
     `APPLE_API_KEY_P8` (contenido del `.p8`).

Tauri importa el certificado en un llavero temporal, firma con *hardened runtime*, notariza y
grapa el ticket. El flujo comprueba después `codesign --verify`, `spctl --assess` y
`stapler validate`. La publicación sale como binario universal (Apple Silicon + Intel).

## 4. Windows: Authenticode

Un certificado de firma de código OV o EV de una CA reconocida (DigiCert, Sectigo, SSL.com…),
exportado como `.pfx`:

* `WINDOWS_CERTIFICATE`: `base64 -w0 certificado.pfx`
* `WINDOWS_CERTIFICATE_PASSWORD`
* Variable opcional `WINDOWS_TIMESTAMP_URL` (por defecto `http://timestamp.digicert.com`).

El flujo lo importa en el almacén del usuario, firma `.exe` y `.msi` con SHA-256 y sello de
tiempo, y comprueba con `Get-AuthenticodeSignature` que el estado es `Valid`.

Desde 2023 los certificados nuevos se entregan en un token físico o en un HSM en la nube, así
que el `.pfx` solo sirve con certificados antiguos o con proveedores que lo permiten. Si el tuyo
está en un HSM (o usas **Azure Trusted Signing**, más barato y con buena reputación en
SmartScreen), cambia el paso «Certificado Authenticode» por un `bundle.windows.signCommand`
que llame a la herramienta del proveedor; el resto del flujo no cambia.

## 5. Linux

`.deb`, `.rpm` y `.AppImage`. Las actualizaciones automáticas (AppImage) van firmadas con la llave
del actualizador. El borrador de la versión incluye `SHA256SUMS` para comprobar las descargas a mano.

## 6. Publicar una versión

1. Sube la versión en `apps/desktop/src-tauri/tauri.conf.json` y en `Cargo.toml`
   (`workspace.package.version`), con el mismo número.
2. `git tag v1.0.0 && git push origin v1.0.0`
3. Actions → *Instaladores y publicación*: comprueba secretos y versión, compila y firma en los 3
   SO, verifica cada firma y crea un **borrador** de Release con instaladores, `.sig`,
   `latest.json` y `SHA256SUMS`.
4. Revisa el borrador, escribe las notas (salen en la app) y publícalo. Desde ese momento, las
   instalaciones con «Buscar actualizaciones al iniciar» la verán.

En cada push a `main`, en los PR que tocan el empaquetado y a mano (*Run workflow*), el mismo
flujo hace un **ensayo**: firma ad-hoc en macOS, certificado autofirmado en Windows y una llave
del actualizador de usar y tirar, y comprueba que todas las firmas están. Esos instaladores se
quedan 14 días como artefactos y **no** sirven para distribuir (Gatekeeper y SmartScreen los avisan).

## Rotar una llave

* **Licencias**: genera una llave nueva y pon las dos en `TERMX_LICENSE_PUBKEYS` separadas por
  comas. Las licencias antiguas siguen valiendo; emite las nuevas con la llave nueva. Cuando ya no
  quede ninguna licencia antigua en uso, quita la llave vieja.
* **Actualizador**: la app solo conoce la llave con la que se compiló. Publica primero una
  versión firmada con la llave **vieja** que ya lleve la **nueva** en `TERMX_UPDATER_PUBKEY`; las
  siguientes se firman con la nueva.
