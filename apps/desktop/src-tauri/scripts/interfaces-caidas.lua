-- Ejemplo de TermX (Lua): lista las interfaces caídas del equipo de la pestaña.
-- termx.cmd envía el comando, pasa la paginación y devuelve la salida hasta el prompt.
local s = termx.session()
termx.log("Equipo: " .. (s.hostname or s.name) .. " (" .. (s.vendor or "?") .. ")")

local commands = {
  cisco = "show ip interface brief",
  hp_aruba = "show ip interface brief",
  huawei = "display interface brief",
  hp_comware = "display interface brief",
  juniper = "show interfaces terse",
}
local command = commands[s.vendor]
if not command then
  termx.log("No sé qué comando usar con este fabricante.")
  return
end

local out = termx.cmd(command, { timeout = 15 })
if not out then
  termx.log("El prompt no volvió a tiempo.")
  return
end

local down = 0
for line in out:gmatch("[^\n]+") do
  if line:find("down") and not line:find("^Interface") then
    termx.log("  " .. line)
    down = down + 1
  end
end
termx.log(down .. " interfaces caídas")
