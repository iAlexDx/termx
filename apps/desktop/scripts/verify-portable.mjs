// Comprueba la edición Lite portable empaquetada por package-portable.mjs: que existe el
// archivo final y que el ejecutable lleva la firma del SO (Authenticode / codesign).
// Uso: node verify-portable.mjs <Linux|Windows|macOS> <true|false> <carpeta>
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

const [os, release, dirArg] = process.argv.slice(2);
const isRelease = release === "true";
const dir = resolve(dirArg ?? "dist-portable");
let failed = false;
const ok = (m) => console.log(`✓ ${m}`);
const bad = (m) => { console.log(`✗ ${m}`); failed = true; };
const run = (cmd, args) => execFileSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

const files = existsSync(dir) ? readdirSync(dir) : [];
const expected = { Linux: /^TermX-Lite_.+_linux_x86_64\.AppImage$/, Windows: /^TermX-Lite_.+_windows_x64\.zip$/, macOS: /^TermX-Lite_.+_macos_.+\.zip$/ }[os];
const pkg = files.find((f) => expected?.test(f));
if (pkg && statSync(join(dir, pkg)).size > 1_000_000) ok(`paquete portable: ${pkg}`);
else bad(`${os}: falta el paquete portable en ${dir} (hay: ${files.join(", ") || "nada"})`);

if (os === "Windows") {
  const exe = join(dir, "TermX-Lite", "TermX Lite.exe");
  const out = run("powershell", ["-NoProfile", "-Command",
    `$s = Get-AuthenticodeSignature -LiteralPath '${exe}'; "$($s.Status)|$($s.SignerCertificate.Subject)|$($s.TimeStamperCertificate.Subject)"`]).trim();
  const [status, subject, ts] = out.split("|");
  if (!subject) bad(`sin firma Authenticode: ${exe}`);
  // Ensayo: certificado autofirmado (UnknownError por raíz no confiable) vale.
  else if (isRelease ? status === "Valid" && ts : true) ok(`Authenticode ${status} · ${subject}${ts ? " · sello de tiempo" : ""}`);
  else bad(`Authenticode ${status} (${subject}, sello: ${ts || "no"})`);
}

if (os === "macOS") {
  const app = join(dir, "TermX-Lite", "TermX Lite.app");
  try {
    run("codesign", ["--verify", "--deep", "--strict", app]);
    ok(`codesign verificado: ${app}`);
    if (isRelease) {
      run("spctl", ["--assess", "--type", "execute", "-vv", app]);
      run("xcrun", ["stapler", "validate", app]);
      ok("Gatekeeper acepta y la notarización está grapada");
    } else {
      const details = spawnSync("codesign", ["-dv", "--verbose=2", app], { encoding: "utf8" }).stderr ?? "";
      ok(`ensayo (${/Signature=adhoc/.test(details) ? "adhoc" : "firmado"})`);
    }
  } catch (e) {
    bad(`codesign/Gatekeeper: ${app}: ${e.stderr ?? e.message}`);
  }
}

if (failed) process.exit(1);
