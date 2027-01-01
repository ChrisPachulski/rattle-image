/// The byte after 0xff that says what follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Marker {
    Sof(u8),
    Dht,
    Dac,
    Rst(u8),
    Soi,
    Eoi,
    Sos,
    Dqt,
    Dnl,
    Dri,
    App(u8),
    Com,
    Unknown(u8),
}

impl Marker {
    pub(super) fn from_u8(n: u8) -> Marker {
        match n {
            0xFE => Marker::Com,
            0xC0 => Marker::Sof(0),
            0xC1 => Marker::Sof(1),
            0xC2 => Marker::Sof(2),
            0xC4 => Marker::Dht,
            0xCC => Marker::Dac,
            0xD0 => Marker::Rst(0),
            0xD1 => Marker::Rst(1),
            0xD2 => Marker::Rst(2),
            0xD3 => Marker::Rst(3),
            0xD4 => Marker::Rst(4),
            0xD5 => Marker::Rst(5),
            0xD6 => Marker::Rst(6),
            0xD7 => Marker::Rst(7),
            0xD8 => Marker::Soi,
            0xD9 => Marker::Eoi,
            0xDA => Marker::Sos,
            0xDB => Marker::Dqt,
            0xDC => Marker::Dnl,
            0xDD => Marker::Dri,
            0xE0 => Marker::App(0),
            0xE1 => Marker::App(1),
            0xE2 => Marker::App(2),
            0xED => Marker::App(13),
            0xEE => Marker::App(14),
            _ => Marker::Unknown(n),
        }
    }
}
