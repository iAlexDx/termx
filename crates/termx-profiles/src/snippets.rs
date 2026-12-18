//! Snippets: comandos guardados que la barra inferior escribe en el terminal con un
//! clic (o desde Ctrl+K). Pueden limitarse a ciertos fabricantes para que la barra
//! muestre solo los que tienen sentido en la pestaña activa (`display interface` en
//! Huawei, `show interfaces` en Cisco…).

use std::path::Path;

use serde::{Deserialize, Serialize};
use termx_fingerprint::Vendor;

use crate::{ProfileError, Result, write_atomic};

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub name: String,
    /// Puede tener varias líneas: cada una se envía como un comando.
    pub text: String,
    /// Pulsar Enter al final (si no, el texto queda en la línea para revisarlo).
    #[serde(default = "yes")]
    pub send_enter: bool,
    /// Vacío = todos los fabricantes.
    #[serde(default)]
    pub vendors: Vec<Vendor>,
}

fn yes() -> bool {
    true
}

impl Snippet {
    /// ¿Se muestra para una pestaña cuyo fabricante detectado es `vendor`?
    /// Sin detección (`Unknown`) se muestran todos.
    pub fn applies_to(&self, vendor: Vendor) -> bool {
        self.vendors.is_empty() || vendor == Vendor::Unknown || self.vendors.contains(&vendor)
    }

    /// Bytes a escribir en el terminal: saltos de línea como `\r`.
    pub fn payload(&self) -> String {
        let body = self
            .text
            .replace("\r\n", "\n")
            .trim_end_matches('\n')
            .replace('\n', "\r");
        if self.send_enter {
            format!("{body}\r")
        } else {
            body
        }
    }
}

/// Datos editables de un snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetInput {
    pub name: String,
    pub text: String,
    #[serde(default = "yes")]
    pub send_enter: bool,
    #[serde(default)]
    pub vendors: Vec<Vendor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnippetStore {
    version: u32,
    snippets: Vec<Snippet>,
}

impl Default for SnippetStore {
    fn default() -> Self {
        Self {
            version: VERSION,
            snippets: Vec::new(),
        }
    }
}

impl SnippetStore {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = match std::fs::read(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let store: Self =
            serde_json::from_slice(&raw).map_err(|e| ProfileError::Corrupt(e.to_string()))?;
        if store.version != VERSION {
            return Err(ProfileError::Unsupported(store.version));
        }
        Ok(store)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| ProfileError::Corrupt(e.to_string()))?;
        write_atomic(path, &json)
    }

    pub fn list(&self) -> &[Snippet] {
        &self.snippets
    }

    fn check(input: &SnippetInput) -> Result<(String, String)> {
        let name = input.name.trim();
        if name.is_empty() || input.text.trim().is_empty() {
            return Err(ProfileError::EmptyName);
        }
        Ok((name.to_string(), input.text.clone()))
    }

    pub fn add(&mut self, input: SnippetInput) -> Result<String> {
        let (name, text) = Self::check(&input)?;
        let id = loop {
            let mut b = [0u8; 6];
            getrandom::fill(&mut b).expect("el sistema no ofrece aleatoriedad");
            let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
            if !self.snippets.iter().any(|s| s.id == id) {
                break id;
            }
        };
        self.snippets.push(Snippet {
            id: id.clone(),
            name,
            text,
            send_enter: input.send_enter,
            vendors: input.vendors,
        });
        Ok(id)
    }

    pub fn update(&mut self, id: &str, input: SnippetInput) -> Result<()> {
        let (name, text) = Self::check(&input)?;
        let s = self
            .snippets
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| ProfileError::NotFound(id.into()))?;
        s.name = name;
        s.text = text;
        s.send_enter = input.send_enter;
        s.vendors = input.vendors;
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let before = self.snippets.len();
        self.snippets.retain(|s| s.id != id);
        if self.snippets.len() == before {
            return Err(ProfileError::NotFound(id.into()));
        }
        Ok(())
    }

    /// Mueve un snippet a la posición `index` (orden de la barra).
    pub fn move_to(&mut self, id: &str, index: usize) -> Result<()> {
        let i = self
            .snippets
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| ProfileError::NotFound(id.into()))?;
        let s = self.snippets.remove(i);
        let at = index.min(self.snippets.len());
        self.snippets.insert(at, s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, text: &str, vendors: Vec<Vendor>) -> SnippetInput {
        SnippetInput {
            name: name.into(),
            text: text.into(),
            send_enter: true,
            vendors,
        }
    }

    #[test]
    fn crud_order_filter_and_payload() {
        let mut s = SnippetStore::default();
        let a = s
            .add(input(
                "Interfaces",
                "show ip int brief",
                vec![Vendor::Cisco, Vendor::HpAruba],
            ))
            .unwrap();
        let b = s
            .add(input(
                "Interfaces VRP",
                "display ip interface brief",
                vec![Vendor::Huawei],
            ))
            .unwrap();
        let c = s
            .add(input("Varias", "terminal length 0\nshow run\n", vec![]))
            .unwrap();
        assert!(s.add(input(" ", "x", vec![])).is_err());

        let for_cisco: Vec<_> = s
            .list()
            .iter()
            .filter(|x| x.applies_to(Vendor::Cisco))
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(for_cisco, [a.as_str(), c.as_str()]);
        assert_eq!(
            s.list()
                .iter()
                .filter(|x| x.applies_to(Vendor::Unknown))
                .count(),
            3
        );

        assert_eq!(s.list()[2].payload(), "terminal length 0\rshow run\r");
        s.update(
            &b,
            SnippetInput {
                send_enter: false,
                ..input("VRP", "display version", vec![Vendor::Huawei])
            },
        )
        .unwrap();
        assert_eq!(
            s.list()[1].payload(),
            "display version",
            "sin Enter queda para revisar"
        );

        s.move_to(&c, 0).unwrap();
        assert_eq!(s.list()[0].id, c);
        s.remove(&a).unwrap();
        assert!(s.remove(&a).is_err());

        let path = std::env::temp_dir().join(format!("termx-snippets-{}.json", std::process::id()));
        s.save(&path).unwrap();
        assert_eq!(SnippetStore::load(&path).unwrap(), s);
        let _ = std::fs::remove_file(path);
    }
}
