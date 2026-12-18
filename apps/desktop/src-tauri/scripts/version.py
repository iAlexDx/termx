# Ejemplo de TermX (Python): versión del equipo de la pestaña.
# El módulo `termx` lo pone TermX; print() va al panel de scripts, no al equipo.
import termx

s = termx.session()
command = "display version" if s["vendor"] in ("huawei", "hp_comware") else "show version"
out = termx.cmd(command, timeout=15)
if out is None:
    print("El prompt no volvió a tiempo.")
else:
    lines = out.splitlines()
    print(f"{s['hostname'] or s['name']}: {len(lines)} líneas")
    for line in lines[:3]:
        print("  " + line)
