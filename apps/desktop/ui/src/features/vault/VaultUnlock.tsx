import { useEffect, useState, type FormEvent } from "react";
import { Modal, btn, btnPrimary, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { vaultCreate, vaultStatus, vaultUnlock, type VaultStatus } from "../../ipc/vault";

/** Desbloquea la bóveda o, la primera vez, la crea con una contraseña maestra. */
export function VaultUnlock({ reason, onDone }: { reason?: string; onDone: (ok: boolean) => void }) {
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [master, setMaster] = useState("");
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    vaultStatus().then((s) => (s.unlocked ? onDone(true) : setStatus(s)));
    // Solo al montar: onDone cambia en cada render del proveedor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!status) return null;
  const creating = !status.exists;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (creating && master !== confirm) {
      setError("Las contraseñas no coinciden");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await (creating ? vaultCreate(master) : vaultUnlock(master));
      onDone(true);
    } catch (err) {
      setError(asCmdError(err).message);
      setBusy(false);
    }
  };

  return (
    <Modal title={creating ? "Crear bóveda" : "Desbloquear bóveda"} onClose={() => onDone(false)}>
      <form onSubmit={submit} className="space-y-3">
        {reason && <p className="text-sm text-neutral-300">{reason}</p>}
        <p className="text-xs text-neutral-500">
          {creating
            ? "La bóveda guarda contraseñas y llaves cifradas con AES-256-GCM. La contraseña maestra no se guarda en ningún sitio: si la olvidas, no hay forma de recuperar los secretos."
            : `Bóveda local en ${status.path}`}
        </p>
        <input className={input} type="password" autoFocus placeholder="contraseña maestra"
          value={master} onChange={(e) => setMaster(e.target.value)} />
        {creating && (
          <input className={input} type="password" placeholder="repite la contraseña maestra"
            value={confirm} onChange={(e) => setConfirm(e.target.value)} />
        )}
        {error && <p className="text-sm text-red-400">{error}</p>}
        <div className="flex justify-end gap-2">
          <button type="button" className={btn} onClick={() => onDone(false)}>Cancelar</button>
          <button type="submit" className={btnPrimary} disabled={busy || !master}>
            {busy ? "Derivando clave…" : creating ? "Crear" : "Desbloquear"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
