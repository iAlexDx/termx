//! # termx-serial
//!
//! Consola serie (cable de consola RJ45/USB, adaptadores USB-serie, puertos COM).
//!
//! `serialport` es bloqueante; `tokio-serial` lo integra en el reactor de Tokio
//! (descriptor no bloqueante en Unix, E/S solapada en Windows), así que cada puerto
//! es una tarea lectora y otra escritora, como en SSH y Telnet, sin hilos dedicados
//! ni llamadas bloqueantes dentro de comandos async.
//!
//! Se compila sin `libudev`: en Linux la lista de puertos sale de `/sys/class/tty`,
//! lo que evita una dependencia de sistema más en los instaladores.

use std::time::Duration;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use termx_core::TermEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio_serial::SerialPortBuilderExt;

#[derive(Debug, thiserror::Error)]
pub enum SerialError {
    #[error("no se pudo abrir {port}: {source}")]
    Open {
        port: String,
        source: tokio_serial::Error,
    },
    #[error("configuración serie inválida: {0}")]
    Invalid(String),
    #[error("el puerto serie está cerrado")]
    Closed,
}

pub type Result<T> = std::result::Result<T, SerialError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum FlowControl {
    #[default]
    None,
    /// XON/XOFF
    Software,
    /// RTS/CTS
    Hardware,
}

/// Parámetros del puerto. Lo habitual en consolas de red: 9600 8N1 sin control de flujo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialConfig {
    /// `/dev/ttyUSB0`, `/dev/tty.usbserial-1410`, `COM3`…
    pub port: String,
    pub baud_rate: u32,
    /// 5, 6, 7 u 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 o 2.
    pub stop_bits: u8,
    pub flow_control: FlowControl,
}

impl SerialConfig {
    pub fn new(port: impl Into<String>, baud_rate: u32) -> Self {
        Self {
            port: port.into(),
            baud_rate,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            flow_control: FlowControl::None,
        }
    }

    /// `/dev/ttyUSB0 · 9600 8N1`.
    pub fn describe(&self) -> String {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        let flow = match self.flow_control {
            FlowControl::None => "",
            FlowControl::Software => " XON/XOFF",
            FlowControl::Hardware => " RTS/CTS",
        };
        format!(
            "{} · {} {}{}{}{}",
            self.port, self.baud_rate, self.data_bits, parity, self.stop_bits, flow
        )
    }

    fn builder(&self) -> Result<tokio_serial::SerialPortBuilder> {
        if self.port.trim().is_empty() {
            return Err(SerialError::Invalid("falta el puerto".into()));
        }
        if self.baud_rate == 0 {
            return Err(SerialError::Invalid("velocidad 0".into()));
        }
        let data_bits = match self.data_bits {
            5 => tokio_serial::DataBits::Five,
            6 => tokio_serial::DataBits::Six,
            7 => tokio_serial::DataBits::Seven,
            8 => tokio_serial::DataBits::Eight,
            n => return Err(SerialError::Invalid(format!("{n} bits de datos"))),
        };
        let stop_bits = match self.stop_bits {
            1 => tokio_serial::StopBits::One,
            2 => tokio_serial::StopBits::Two,
            n => return Err(SerialError::Invalid(format!("{n} bits de parada"))),
        };
        let parity = match self.parity {
            Parity::None => tokio_serial::Parity::None,
            Parity::Odd => tokio_serial::Parity::Odd,
            Parity::Even => tokio_serial::Parity::Even,
        };
        let flow = match self.flow_control {
            FlowControl::None => tokio_serial::FlowControl::None,
            FlowControl::Software => tokio_serial::FlowControl::Software,
            FlowControl::Hardware => tokio_serial::FlowControl::Hardware,
        };
        Ok(tokio_serial::new(self.port.trim(), self.baud_rate)
            .data_bits(data_bits)
            .stop_bits(stop_bits)
            .parity(parity)
            .flow_control(flow)
            .timeout(Duration::from_millis(100)))
    }
}

/// Puerto encontrado en el sistema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortInfo {
    pub name: String,
    /// `USB · FTDI FT232R`, `Bluetooth`, `PCI`…
    pub description: String,
}

/// Puertos serie disponibles. Nunca falla: sin permisos o sin puertos, lista vacía.
pub fn list_ports() -> Vec<PortInfo> {
    let mut ports: Vec<PortInfo> = tokio_serial::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            let description = match p.port_type {
                tokio_serial::SerialPortType::UsbPort(usb) => {
                    let what = [usb.manufacturer, usb.product]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if what.is_empty() {
                        format!("USB {:04x}:{:04x}", usb.vid, usb.pid)
                    } else {
                        format!("USB · {what}")
                    }
                }
                tokio_serial::SerialPortType::BluetoothPort => "Bluetooth".into(),
                tokio_serial::SerialPortType::PciPort => "PCI".into(),
                tokio_serial::SerialPortType::Unknown => String::new(),
            };
            PortInfo {
                name: p.port_name,
                description,
            }
        })
        .collect();
    ports.sort_by(|a, b| a.name.cmp(&b.name));
    ports.dedup_by(|a, b| a.name == b.name);
    ports
}

/// Escritor clonable del puerto.
#[derive(Clone)]
pub struct SerialWriter {
    tx: mpsc::Sender<Vec<u8>>,
}

impl SerialWriter {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.tx
            .send(data.to_vec())
            .await
            .map_err(|_| SerialError::Closed)
    }
}

/// Puerto serie abierto.
pub struct SerialSession {
    pub events: mpsc::Receiver<TermEvent>,
    pub writer: SerialWriter,
    tasks: [AbortHandle; 2],
}

impl SerialSession {
    pub fn closer(&self) -> SerialCloser {
        SerialCloser {
            tasks: self.tasks.clone(),
        }
    }
}

/// Cierra el puerto desde otra tarea (suelta el descriptor).
#[derive(Clone)]
pub struct SerialCloser {
    tasks: [AbortHandle; 2],
}

impl SerialCloser {
    pub fn close(&self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// Abre el puerto. Con `wake`, envía un retorno de carro para que el equipo muestre
/// su prompt (una consola no saluda al conectar).
pub fn open(cfg: &SerialConfig, wake: bool) -> Result<SerialSession> {
    let port = cfg
        .builder()?
        .open_native_async()
        .map_err(|source| SerialError::Open {
            port: cfg.port.clone(),
            source,
        })?;
    #[cfg(unix)]
    let mut port = port;
    #[cfg(unix)]
    {
        // Que nadie más abra el mismo puerto a la vez (minicom, screen, otra pestaña).
        let _ = port.set_exclusive(true);
    }
    let (mut rd, mut wr) = tokio::io::split(port);
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    let (ev_tx, ev_rx) = mpsc::channel::<TermEvent>(256);

    let writer = tokio::spawn(async move {
        while let Some(b) = out_rx.recv().await {
            if wr.write_all(&b).await.is_err() {
                break;
            }
            let _ = wr.flush().await;
        }
    });

    let reader = tokio::spawn(async move {
        let mut buf = vec![0u8; 8 * 1024];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) => {
                    // Un adaptador USB desenchufado devuelve EOF en algunos SO.
                    let _ = ev_tx
                        .send(TermEvent::Closed {
                            exit_status: None,
                            clean: false,
                        })
                        .await;
                    return;
                }
                Ok(n) => {
                    if ev_tx
                        .send(TermEvent::Data(Bytes::copy_from_slice(&buf[..n])))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    tracing::warn!(error = %e, "puerto serie: error de lectura");
                    let _ = ev_tx
                        .send(TermEvent::Closed {
                            exit_status: None,
                            clean: false,
                        })
                        .await;
                    return;
                }
            }
        }
    });

    let session = SerialSession {
        events: ev_rx,
        writer: SerialWriter { tx: out_tx },
        tasks: [reader.abort_handle(), writer.abort_handle()],
    };
    if wake {
        let _ = session.writer.tx.try_send(b"\r".to_vec());
    }
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_and_validates() {
        let mut cfg = SerialConfig::new("/dev/ttyUSB0", 9600);
        assert_eq!(cfg.describe(), "/dev/ttyUSB0 · 9600 8N1");
        cfg.parity = Parity::Even;
        cfg.data_bits = 7;
        cfg.flow_control = FlowControl::Hardware;
        assert_eq!(cfg.describe(), "/dev/ttyUSB0 · 9600 7E1 RTS/CTS");
        cfg.data_bits = 9;
        assert!(matches!(cfg.builder(), Err(SerialError::Invalid(_))));
        assert!(matches!(
            SerialConfig::new(" ", 9600).builder(),
            Err(SerialError::Invalid(_))
        ));
    }

    #[test]
    fn listing_ports_never_fails() {
        let _ = list_ports();
    }

    #[test]
    fn missing_port_is_an_open_error() {
        let err = open(&SerialConfig::new("/dev/termx-no-existe", 9600), false)
            .err()
            .unwrap();
        assert!(matches!(err, SerialError::Open { .. }), "{err}");
    }
}
