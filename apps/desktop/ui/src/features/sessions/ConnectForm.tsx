import { useState, type FormEvent } from "react";
import type { Auth } from "../../ipc/session";

export interface ConnectTarget {
  host: string;
  port: number;
  user: string;
  auth: Auth;
  legacy: boolean;
}

interface Props {
  onConnect: (target: ConnectTarget) => void;
  error?: string;
  busy?: boolean;
}

const field =
  "rounded bg-neutral-900 border border-neutral-700 px-2 py-1.5 text-sm outline-none focus:border-sky-500";
const input = `${field} w-full`;

/** Conexión rápida. En la Fase 1 la sustituye el árbol de sesiones con credenciales de la bóveda. */
export function ConnectForm({ onConnect, error, busy }: Props) {
  const [host, setHost] = useState("");
  const [port, setPort] = useState(22);
  const [user, setUser] = useState("");
  const [useKey, setUseKey] = useState(false);
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");
  const [legacy, setLegacy] = useState(false);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const auth: Auth = useKey
      ? { kind: "key", path: keyPath, passphrase: passphrase || undefined }
      : { kind: "password", password };
    onConnect({ host: host.trim(), port, user: user.trim(), auth, legacy });
  };

  return (
    <form onSubmit={submit} className="mx-auto mt-16 w-full max-w-sm space-y-3">
      <h1 className="text-lg font-semibold">Nueva sesión SSH</h1>
      <div className="flex gap-2">
        <input className={input} placeholder="host o IP" value={host} required
          onChange={(e) => setHost(e.target.value)} autoFocus />
        <input className={`${field} w-24`} type="number" min={1} max={65535} value={port}
          onChange={(e) => setPort(Number(e.target.value))} />
      </div>
      <input className={input} placeholder="usuario" value={user} required
        onChange={(e) => setUser(e.target.value)} />
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={useKey} onChange={(e) => setUseKey(e.target.checked)} />
        Usar llave privada
      </label>
      {useKey ? (
        <>
          <input className={input} placeholder="ruta de la llave" value={keyPath}
            onChange={(e) => setKeyPath(e.target.value)} />
          <input className={input} type="password" placeholder="passphrase (opcional)"
            value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
        </>
      ) : (
        <input className={input} type="password" placeholder="contraseña" value={password}
          onChange={(e) => setPassword(e.target.value)} />
      )}
      <label className="flex items-center gap-2 text-sm text-neutral-400">
        <input type="checkbox" checked={legacy} onChange={(e) => setLegacy(e.target.checked)} />
        Algoritmos legacy (equipos antiguos: DH-SHA1, AES-CBC)
      </label>
      {error && <p className="text-sm text-red-400">{error}</p>}
      <button type="submit" disabled={busy}
        className="w-full rounded bg-sky-600 py-1.5 text-sm font-medium hover:bg-sky-500 disabled:opacity-50">
        {busy ? "Conectando…" : "Conectar"}
      </button>
    </form>
  );
}
