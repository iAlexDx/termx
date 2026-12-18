import { useEffect, useState } from "react";
import { Modal, btn, btnDanger, btnPrimary } from "../../components/ui";
import { answerHostKey, onHostKeyPrompt, type HostKeyDecision, type HostKeyPrompt } from "../../ipc/hostKey";

/** Pregunta TOFU: host nuevo o llave cambiada. Varias preguntas se muestran en cola. */
export function HostKeyDialog() {
  const [queue, setQueue] = useState<HostKeyPrompt[]>([]);

  useEffect(() => {
    const un = onHostKeyPrompt((p) => setQueue((q) => [...q, p]));
    return () => { void un.then((f) => f()); };
  }, []);

  const current = queue[0];
  if (!current) return null;
  const changed = current.previousFingerprint !== null;
  const target = current.port === 22 ? current.host : `${current.host}:${current.port}`;

  // Varios paneles abriendo el mismo host a la vez (split, reconexión) = una sola pregunta.
  const same = (p: HostKeyPrompt) =>
    p.host === current.host && p.port === current.port && p.fingerprint === current.fingerprint;
  const answer = (d: HostKeyDecision) => {
    for (const p of queue.filter(same)) void answerHostKey(p.promptId, d);
    setQueue((q) => q.filter((p) => !same(p)));
  };

  return (
    <Modal title={changed ? "¡La llave del host cambió!" : "Host desconocido"} onClose={() => answer("reject")}>
      <div className="space-y-3 text-sm">
        {changed ? (
          <p className="rounded border border-red-700 bg-red-950/60 p-2 text-red-200">
            La llave que presenta <b>{target}</b> no es la que TermX guardó. Puede ser un equipo
            reinstalado o reemplazado, o alguien interceptando la conexión. No continúes si no
            esperabas este cambio.
          </p>
        ) : (
          <p className="text-neutral-300">
            Es la primera vez que TermX se conecta a <b>{target}</b>. Comprueba que la huella coincide
            con la del equipo (<code>show crypto key mypubkey</code>, <code>display public-key local</code>,
            <code> ssh-keygen -lf</code>…).
          </p>
        )}
        <dl className="space-y-1 font-mono text-xs">
          <div><dt className="inline text-neutral-500">Tipo: </dt><dd className="inline">{current.algorithm}</dd></div>
          <div><dt className="inline text-neutral-500">Huella: </dt><dd className="inline break-all text-neutral-100">{current.fingerprint}</dd></div>
          {changed && (
            <div><dt className="inline text-neutral-500">Guardada: </dt><dd className="inline break-all text-neutral-400">{current.previousFingerprint}</dd></div>
          )}
        </dl>
        <div className="flex justify-end gap-2 pt-1">
          <button className={btn} onClick={() => answer("reject")} autoFocus={changed}>Cancelar</button>
          <button className={btn} onClick={() => answer("acceptOnce")}>Conectar solo esta vez</button>
          <button className={changed ? btnDanger : btnPrimary} onClick={() => answer("acceptAndSave")} autoFocus={!changed}>
            {changed ? "Reemplazar y conectar" : "Confiar y guardar"}
          </button>
        </div>
      </div>
    </Modal>
  );
}
