// Puertos serie del sistema (src-tauri/src/commands/serial.rs).
import { invoke } from "@tauri-apps/api/core";

export interface PortInfo {
  name: string;
  description: string;
}

export const serialPorts = () => invoke<PortInfo[]>("serial_ports");

export const BAUD_RATES = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600];
