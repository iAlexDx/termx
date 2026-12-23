# Métodos de acceso SSH

| Método | Dónde se elige | Notas |
| --- | --- | --- |
| Contraseña + código (2FA) | Nada que configurar | Si el equipo pide un código, se abre un diálogo. La contraseña guardada se manda sola, una vez. |
| Agente SSH | Autenticación → Agente SSH | `ssh-agent`, 1Password y similares (socket), el agente de OpenSSH de Windows y Pageant. Se puede fijar una sola llave. |
| Certificados OpenSSH | Junto a la llave | En archivo se usa `<llave>-cert.pub` si existe. En la bóveda se guarda con la llave y se renueva sin tocarla. |
| Llave física (FIDO2) | Como cualquier llave privada | Tipos `sk-ssh-ed25519` y `sk-ecdsa-sha2-nistp256`. |
| Proxy HTTP CONNECT o SOCKS5 | Sesión o carpeta → Proxy | Se hereda. El nombre del equipo lo resuelve el proxy. Vale también para Telnet. |

## Llaves físicas

TermX usa llaves ya creadas; no las crea. Con OpenSSH:

```bash
ssh-keygen -t ed25519-sk                       # basta con tocarla
ssh-keygen -t ed25519-sk -O verify-required    # además pide el PIN
```

El archivo resultante se elige como cualquier llave privada (no contiene el secreto, que no sale
de la llave física). Al conectar, TermX avisa de que hay que tocarla. En Linux y macOS habla por
USB (`ctap-hid-fido2`); en Windows, por la API WebAuthn del sistema, que muestra su propia ventana.
En Linux hacen falta las reglas udev de FIDO, que las distribuciones actuales ya traen.

## Proxy y bastiones

El proxy se aplica al primer salto. Si el primer bastión no dice nada de proxies, usa el de la
sesión; si dice «Sin proxy», va directo.

## Al importar de otros clientes

El importador rellena el proxy, el certificado y el agente:

| Origen | Proxy | Certificado y agente |
| --- | --- | --- |
| OpenSSH | `ProxyCommand` con `nc`, `ncat`, `connect` o `corkscrew` | `CertificateFile`, `IdentityAgent` e `IdentityFile` que apunta a una `.pub` |
| PuTTY | Tipos HTTP y SOCKS 5 | Certificado aparte, y llave `.pub` (se busca en el agente) |
| MobaXterm | Tipos HTTP y SOCKS 5 | — |
| SecureCRT | Los de «Firewall», tipos HTTP y SOCKS 5 | — |

No se importan contraseñas: si el proxy pide usuario, hay que elegirle una credencial de la
bóveda. SOCKS 4, el reenvío del agente y las tarjetas PKCS#11 salen como aviso.

## Qué está comprobado

- Contra `sshd` y `ssh-agent` reales (`crates/termx-ssh/tests/openssh.rs`): certificados, agente
  y las firmas de llave física, hechas con una llave **simulada por software**.
- Contra el simulador: doble factor y los dos proxies.
- **Sin comprobar**: una llave física real, Pageant, 1Password y el agente y WebAuthn de Windows.

## Fuera de alcance por ahora

Reenvío del agente, crear llaves físicas desde TermX y proxy en la conexión rápida.
