import { useState, type FormEvent } from "react";
import { field, input } from "../../components/ui";
import type { Auth, Target } from "../../ipc/session";

interface Props {
  onConnect: (target: Target, title: string) => void;
}

/** Conexión rápida sin guardar perfil. Para lo habitual, mejor el árbol de sesiones. */
export function ConnectForm({ onConnect }: Props) {
  const [host, setHost] = useState("");
  const [port, setPort] = useState(22);
  const [user, setUser] = useState("");
  const [useKey, setUseKey] = useState(false);
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");
  const [legacy, setLegacy] = useState(false);
  const [log, setLog] = useState(false);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const auth: Auth = useKey
      ? { kind: "key", path: keyPath, passphrase: passphrase || undefined }
      : { kind: "password", password };
    onConnect(
      { kind: "quick", host: host.trim(), port, user: user.trim(), auth, legacy, log },
      `${user.trim()}@${host.trim()}`,
    );
  };

  return (
    <form onSubmit={submit} className="mx-auto mt-16 w-full max-w-sm space-y-3">
      <h1 className="text-lg font-semibold">Conexión rápida SSH</h1>
      <p className="text-xs text-neutral-500">
        Doble clic en una sesión del árbol para abrirla, o <kbd>Ctrl+K</kbd> para buscarla.
      </p>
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
      <label className="flex items-center gap-2 text-sm text-neutral-400">
        <input type="checkbox" checked={log} onChange={(e) => setLog(e.target.checked)} />
        Guardar log con marcas de tiempo
      </label>
      <button type="submit"
        className="w-full rounded bg-sky-600 py-1.5 text-sm font-medium hover:bg-sky-500">
        Conectar
      </button>
    </form>
  );
}
