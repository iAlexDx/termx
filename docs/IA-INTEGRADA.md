# Motor de IA integrado

TermX trae su propio motor de IA local para que el usuario no tenga que instalar Ollama ni
LM Studio. La IA sigue siendo **opcional, apagada por defecto y 100 % local**.

## Cómo llega al usuario

| Pieza | Dónde | Tamaño | Licencia |
|---|---|---|---|
| `llama-server` (llama.cpp) + bibliotecas | Dentro del instalador | ~15-40 MB según SO | MIT |
| Modelo GGUF | Se descarga desde Ajustes → IA al encenderla | 1,2-2,3 GiB | Apache-2.0 |

* **Instalador**: `release.yml` ejecuta `apps/desktop/scripts/fetch-engine.mjs`, que baja la
  versión fijada de llama.cpp (constante `TAG`) y genera el fragmento de `tauri.conf.json`:
  * Windows / Linux: recurso `engine/<os>-<arch>/` (compilación CPU, funciona en cualquier equipo).
  * macOS: `externalBin` (`Contents/MacOS/llama-server`) + `.dylib` como frameworks, para que
    Tauri los firme y notarice con la app. Metal (GPU de Apple) incluido.
  * La licencia de llama.cpp va en `engine/<os>-<arch>/LICENSE-llama.cpp.txt`.
* **Modelo**: catálogo en `crates/termx-ai/src/engine/catalog.rs` (Qwen3 4B recomendado y
  Qwen3 1.7B para equipos con poca RAM, GGUF de `ggml-org`). Descarga con progreso, reanudación
  y SHA-256 fijado; un archivo que no coincide se borra. Sin Internet: «Importar archivo .gguf».
* La descarga es lo único que sale a Internet, solo al pulsar «Descargar», y respeta el proxy
  del sistema. Las preguntas al copiloto van solo a `127.0.0.1`.

## En ejecución

* Encender con el motor integrado arranca `llama-server` en `127.0.0.1` y un puerto libre,
  con el modelo elegido (`--jinja --reasoning-budget 0`: respuesta directa, sin «pensar»).
* Apagar, cerrar TermX o borrar el modelo en uso mata el proceso y libera toda su memoria.
  Si TermX muere a la fuerza, el siguiente arranque cierra el motor huérfano (`engine.pid`).
* Modelos y registro del motor: `<datos de TermX>/ai-models/` (`engine.log`).
* `TERMX_LLAMA_SERVER` fuerza otro ejecutable (desarrollo y pruebas).

## Pruebas

* `cargo test -p termx-poc --test managed_engine`: arranque, chat, parada, errores y huérfanos
  con `termx-fake-llm` en el papel de `llama-server`.
* CI `engine` (3 SO): el `llama-server` real de la versión fijada con un modelo diminuto.
* CI `ai-catalog`: tamaño y SHA-256 del catálogo contra Hugging Face.
* `release.yml` → `verify-bundle.mjs`: el motor está dentro de cada instalador y arranca.
* E2E `apps/desktop/e2e/builtin-ai.mjs` (capturas de la interfaz).

## Pendiente

* Aceleración por GPU en Windows/Linux (paquetes Vulkan/CUDA de llama.cpp, con vuelta a CPU).
* Firma Authenticode de `llama-server.exe` en Windows (hoy solo se firman la app y el instalador).
* Edición Lite portable: decidir si incluye el motor (ver tarjeta de licencias por edición).
