//! Eliminación de secuencias de escape ANSI/VT. Máquina de estados sin asignaciones
//! por byte: el motor solo necesita texto plano para aplicar las reglas.

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum State {
    #[default]
    Ground,
    Esc,
    Csi,
    /// OSC / DCS / APC / PM / SOS: termina en BEL o ESC '\'.
    StringSeq,
    StringSeqEsc,
}

/// Filtro incremental: conserva el estado entre fragmentos, porque una secuencia de
/// escape puede llegar partida entre dos paquetes SSH.
#[derive(Default, Debug)]
pub struct AnsiStripper {
    state: State,
}

impl AnsiStripper {
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) {
        for &b in input {
            self.state = match (self.state, b) {
                (State::Ground, 0x1b) => State::Esc,
                (State::Ground, _) => {
                    out.push(b);
                    State::Ground
                }
                (State::Esc, b'[') => State::Csi,
                (State::Esc, b']' | b'P' | b'_' | b'^' | b'X') => State::StringSeq,
                (State::Esc, _) => State::Ground,
                (State::Csi, 0x40..=0x7e) => State::Ground,
                (State::Csi, _) => State::Csi,
                (State::StringSeq, 0x07) => State::Ground,
                (State::StringSeq, 0x1b) => State::StringSeqEsc,
                (State::StringSeq, _) => State::StringSeq,
                (State::StringSeqEsc, b'\\') => State::Ground,
                (State::StringSeqEsc, _) => State::StringSeq,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_colors_and_titles_across_chunks() {
        let mut s = AnsiStripper::default();
        let mut out = Vec::new();
        s.feed(b"\x1b[01;32muser@host\x1b[0", &mut out);
        s.feed(b"m:~$ \x1b]0;title\x07ok", &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "user@host:~$ ok");
    }
}
