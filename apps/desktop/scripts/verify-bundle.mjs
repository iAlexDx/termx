// Comprueba los instaladores recién compilados: firma del sistema operativo y firma del
// actualizador (.sig) de cada paquete. Uso: node verify-bundle.mjs <Linux|Windows|macOS> <true|false>
// `true` = publicación (firmas reales obligatorias); `false` = ensayo (firmas de prueba).
import { execFileSync, spawnSync } from "node:child_process";
import { readdirSync, statSync, existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

const [os, release] = process.argv.slice(2);
const isRelease = release === "true";
const files = [];
const walk = (dir) => {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p);
    else files.push(p);
  }
};
for (const root of ["target"]) if (existsSync(root)) walk(root);
const bundles = files.filter((f) => /[\\/]release[\\/]bundle[\\/]/.test(f));
const find = (re) => bundles.filter((f) => re.test(f));

let failed = false;
const ok = (msg) => console.log(`✓ ${msg}`);
const bad = (msg) => { console.log(`✗ ${msg}`); failed = true; };
const run = (cmd, args) => execFileSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

// Paquetes que el actualizador descarga: cada uno debe tener su .sig (minisign).
const updaterPkgs = {
  Linux: find(/[\\/]appimage[\\/][^\\/]+\.AppImage$/), // sin las herramientas de appimage/tools
  Windows: find(/-setup\.exe$/),
  macOS: find(/\.app\.tar\.gz$/),
}[os] ?? [];
if (!updaterPkgs.length) bad(`${os}: no hay paquete del actualizador`);
for (const p of updaterPkgs) {
  const sig = `${p}.sig`;
  if (existsSync(sig) && readFileSync(sig, "utf8").trim().length > 40) ok(`firma del actualizador: ${sig}`);
  else bad(`falta la firma del actualizador: ${sig}`);
}

if (os === "Windows") {
  for (const exe of [...find(/\.exe$/), ...find(/\.msi$/)]) {
    const out = run("powershell", ["-NoProfile", "-Command",
      `$s = Get-AuthenticodeSignature -LiteralPath '${exe}'; "$($s.Status)|$($s.SignerCertificate.Subject)|$($s.TimeStamperCertificate.Subject)"`]).trim();
    const [status, subject, ts] = out.split("|");
    if (!subject) { bad(`sin firma Authenticode: ${exe}`); continue; }
    // Un certificado autofirmado da UnknownError (raíz no confiable): vale en el ensayo.
    if (isRelease ? status === "Valid" && ts : true) ok(`Authenticode ${status} · ${subject}${ts ? " · sello de tiempo" : ""}: ${exe}`);
    else bad(`Authenticode ${status} (${subject}, sello: ${ts || "no"}): ${exe}`);
  }
}

if (os === "macOS") {
  for (const app of bundles.filter((f) => /\.app[\\/]Contents[\\/]Info\.plist$/.test(f)).map((f) => f.replace(/[\\/]Contents[\\/]Info\.plist$/, ""))) {
    try {
      run("codesign", ["--verify", "--deep", "--strict", app]);
      ok(`codesign verificado: ${app}`);
    } catch (e) {
      bad(`codesign: ${app}: ${e.stderr ?? e.message}`);
      continue;
    }
    // `codesign -dv` escribe los detalles en stderr.
    const details = spawnSync("codesign", ["-dv", "--verbose=2", app], { encoding: "utf8" }).stderr ?? "";
    if (isRelease) {
      try {
        run("spctl", ["--assess", "--type", "execute", "-vv", app]);
        run("xcrun", ["stapler", "validate", app]);
        ok(`Gatekeeper acepta y la notarización está grapada: ${app}`);
      } catch (e) { bad(`Gatekeeper/notarización: ${app}: ${e.stderr ?? e.message}`); }
    } else {
      ok(`ensayo ad-hoc (${/Signature=adhoc/.test(details) ? "adhoc" : "firmado"}): ${app}`);
    }
  }
  if (!find(/\.dmg$/).length) bad("no se generó el .dmg");
}

if (os === "Linux") {
  if (!find(/\.deb$/).length) bad("no se generó el .deb");
}

// ── Motor de IA integrado (llama-server) dentro del paquete y ejecutable ────────────────
const engineRuns = (exe, where) => {
  // Como TermX al arrancarlo: con sus bibliotecas en LD_LIBRARY_PATH (Linux).
  const env = { ...process.env, LD_LIBRARY_PATH: dirname(exe) };
  const r = spawnSync(exe, ["--version"], { encoding: "utf8", env });
  const text = `${r.stdout ?? ""}${r.stderr ?? ""}`;
  if (r.status === 0 && /version/i.test(text)) ok(`motor de IA integrado (${where}): ${text.trim().split("\n").pop()}`);
  else bad(`el motor de IA no arranca (${where}): ${r.error?.message ?? text}`);
};
if (os === "macOS") {
  for (const app of bundles.filter((f) => /\.app[\\/]Contents[\\/]Info\.plist$/.test(f)).map((f) => f.replace(/[\\/]Contents[\\/]Info\.plist$/, ""))) {
    const exe = join(app, "Contents", "MacOS", "llama-server");
    if (existsSync(exe)) engineRuns(exe, app);
    else bad(`falta el motor de IA en ${app}`);
  }
}
if (os === "Linux") {
  for (const deb of find(/\.deb$/)) {
    const dir = join("target", "verify-deb");
    run("rm", ["-rf", dir]);
    run("dpkg-deb", ["-x", deb, dir]);
    const exe = run("find", [dir, "-name", "llama-server", "-type", "f"]).trim().split("\n")[0];
    if (exe) engineRuns(exe, deb);
    else bad(`falta el motor de IA en ${deb}`);
  }
}
if (os === "Windows") {
  // Tauri deja los recursos junto al .exe compilado, lo mismo que instala el MSI/NSIS.
  const exe = files.find((f) => /[\\/]release[\\/]engine[\\/]windows-[^\\/]+[\\/]llama-server\.exe$/.test(f));
  if (exe) engineRuns(exe, exe);
  else bad("falta el motor de IA (target/release/engine/windows-*/llama-server.exe)");
}

if (failed) process.exit(1);
