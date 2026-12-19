// Empaqueta la edición Lite portable recién compilada (`tauri build --features lite`).
// Uso: node package-portable.mjs <Linux|Windows|macOS> <carpeta de salida>
//
// * Linux: el AppImage, renombrado TermX-Lite_<versión>_linux_x86_64.AppImage.
// * Windows: TermX-Lite_<versión>_windows_x64.zip con la carpeta TermX-Lite/ (el .exe y PORTABLE.txt).
// * macOS: TermX-Lite_<versión>_macos_<arq>.zip con "TermX Lite.app" y PORTABLE.txt (ditto,
//   que conserva la firma y los atributos del bundle).
import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [os, outArg] = process.argv.slice(2);
const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../..");
const out = resolve(outArg ?? "dist-portable");
const version = JSON.parse(readFileSync(join(root, "apps/desktop/src-tauri/tauri.conf.json"), "utf8")).version;
const readme = join(here, "PORTABLE.txt");
const name = `TermX-Lite_${version}`;

// Rutas de target/ (cualquier destino: target/release, target/universal-apple-darwin/release…).
const releaseDirs = () => {
  const t = join(root, "target");
  const dirs = [join(t, "release")];
  for (const d of existsSync(t) ? readdirSync(t) : []) dirs.push(join(t, d, "release"));
  return dirs.filter((d) => existsSync(d) && statSync(d).isDirectory());
};
const findIn = (sub, test) => releaseDirs().flatMap((d) => {
  const dir = join(d, sub);
  return existsSync(dir) ? readdirSync(dir).filter(test).map((f) => join(dir, f)) : [];
});
const one = (list, what) => {
  if (list.length !== 1) throw new Error(`se esperaba un ${what} y hay ${list.length}: ${list.join(", ") || "ninguno"}`);
  return list[0];
};

rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
let made;

if (os === "Linux") {
  const image = one(findIn("bundle/appimage", (f) => /^TermX Lite.*\.AppImage$/.test(f)), "AppImage de TermX Lite");
  made = join(out, `${name}_linux_x86_64.AppImage`);
  copyFileSync(image, made);
  chmodSync(made, 0o755);
} else if (os === "Windows") {
  // mainBinaryName de tauri.lite.json.
  const exe = one(findIn("", (f) => f === "TermX Lite.exe"), ".exe de TermX Lite");
  const stage = join(out, "TermX-Lite");
  mkdirSync(stage);
  copyFileSync(exe, join(stage, "TermX Lite.exe"));
  copyFileSync(readme, join(stage, "PORTABLE.txt"));
  made = join(out, `${name}_windows_x64.zip`);
  execFileSync("powershell", ["-NoProfile", "-Command",
    `Compress-Archive -Path '${stage}' -DestinationPath '${made}' -CompressionLevel Optimal`], { stdio: "inherit" });
} else if (os === "macOS") {
  const app = one(findIn("bundle/macos", (f) => f === "TermX Lite.app"), "TermX Lite.app");
  const arch = /universal-apple-darwin/.test(app) ? "universal" : process.arch === "arm64" ? "arm64" : "x64";
  const stage = join(out, "TermX-Lite");
  mkdirSync(stage);
  // ditto copia el bundle tal cual (enlaces, permisos, firma).
  execFileSync("ditto", [app, join(stage, "TermX Lite.app")], { stdio: "inherit" });
  copyFileSync(readme, join(stage, "PORTABLE.txt"));
  made = join(out, `${name}_macos_${arch}.zip`);
  execFileSync("ditto", ["-c", "-k", "--sequesterRsrc", "--keepParent", stage, made], { stdio: "inherit" });
} else {
  throw new Error(`plataforma desconocida: ${os}`);
}

const mib = (statSync(made).size / 1048576).toFixed(1);
console.log(`✓ ${basename(made)} (${mib} MiB)`);
// La carpeta de preparación (Windows/macOS) se queda para verify-portable.mjs; no se sube.
