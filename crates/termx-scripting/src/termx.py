"""Módulo `termx` para scripts de Python lanzados desde TermX.

Habla con la app por JSON-RPC (una línea JSON por mensaje) en stdin/stdout. `print` y
`sys.stdout` se redirigen al panel de scripts; nunca llegan al equipo.
"""
import atexit
import json
import sys

__all__ = ["send", "cmd", "expect", "wait", "log", "session", "TermxError"]

_rpc_out = sys.stdout
_rpc_in = sys.stdin
_next_id = 0


class TermxError(Exception):
    """Error devuelto por TermX (regex inválida, sesión cerrada, cancelado…)."""


def _call(method, **params):
    global _next_id
    _next_id += 1
    _rpc_out.write(json.dumps({"id": _next_id, "method": method, "params": params}) + "\n")
    _rpc_out.flush()
    line = _rpc_in.readline()
    if not line:
        raise SystemExit(1)
    msg = json.loads(line)
    if msg.get("error") is not None:
        raise TermxError(msg["error"])
    return msg.get("result")


def send(text):
    """Escribe `text` en la sesión tal cual (añade "\\r" para Enter)."""
    _call("send", text=str(text))


def cmd(command, prompt=None, timeout=None):
    """Envía `command` + Enter, pasa la paginación y devuelve la salida hasta el prompt.

    Devuelve None si el prompt no vuelve antes de `timeout` segundos."""
    return _call("cmd", command=str(command), prompt=prompt, timeout=timeout)


def expect(pattern, timeout=None):
    """Espera la regex `pattern` en la salida. Devuelve {"match", "before", "groups"} o None."""
    return _call("expect", pattern=pattern, timeout=timeout)


def wait(seconds):
    _call("wait", seconds=float(seconds))


def log(*args):
    _call("log", text=" ".join(str(a) for a in args))


def session():
    """{"name", "protocol", "vendor", "mode", "hostname"} de la sesión."""
    return _call("session")


class _LogWriter:
    def __init__(self):
        self._pending = ""

    def write(self, s):
        self._pending += s
        while "\n" in self._pending:
            line, self._pending = self._pending.split("\n", 1)
            _call("log", text=line)
        return len(s)

    def flush(self):
        if self._pending:
            text, self._pending = self._pending, ""
            _call("log", text=text)


sys.stdout = _LogWriter()
atexit.register(sys.stdout.flush)
