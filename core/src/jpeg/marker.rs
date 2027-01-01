use std::fmt;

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
            0xC4 => Marker::Dht,
            0xCC => Marker::Dac,
            // This one is for an extension that does not exist.
            0xC8 => Marker::Unknown(n),
            0xC0..=0xCF => Marker::Sof(n - 0xC0),
            0xD0..=0xD7 => Marker::Rst(n - 0xD0),
            0xD8 => Marker::Soi,
            0xD9 => Marker::Eoi,
            0xDA => Marker::Sos,
            0xDB => Marker::Dqt,
            0xDC => Marker::Dnl,
            0xDD => Marker::Dri,
            0xE0..=0xEF => Marker::App(n - 0xE0),
            _ => Marker::Unknown(n),
        }
    }

    /// Whether it starts a segment that can be between two scans.
    pub(super) fn is_between_scans(self) -> bool {
        matches!(
            self,
            Marker::Dac | Marker::Dht | Marker::Dqt | Marker::Dri | Marker::Com | Marker::App(_)
        )
    }
}

impl fmt::Display for Marker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Marker::Sof(n) => return write!(f, "SOF({})", n),
            Marker::Rst(n) => return write!(f, "RST({})", n),
            Marker::App(n) => return write!(f, "APP({})", n),
            Marker::Unknown(n) => return write!(f, "UNKNOWN({})", n),
            Marker::Dht => "DHT",
            Marker::Dac => "DAC",
            Marker::Soi => "SOI",
            Marker::Eoi => "EOI",
            Marker::Sos => "SOS",
            Marker::Dqt => "DQT",
            Marker::Dnl => "DNL",
            Marker::Dri => "DRI",
            Marker::Com => "COM",
        };
        f.write_str(name)
    }
}
