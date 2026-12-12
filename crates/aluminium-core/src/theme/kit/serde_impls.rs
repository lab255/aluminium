//! Serde for the kit: colours are `"#RRGGBB"` (or `"#RRGGBBAA"`) strings,
//! and the accent is a colour or `"system"`, in TOML and on the wire alike
//! (strings only, so the non-self-describing wire encoding reads them
//! back).

use super::{Accent, KitError};
use crate::protocol::Rgba;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub(crate) fn to_hex(c: Rgba) -> String {
    if c.a == 255 {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
    }
}

pub(crate) fn from_hex(s: &str) -> Result<Rgba, KitError> {
    let err = || KitError::Color(s.to_owned());
    let hex = s.trim().strip_prefix('#').ok_or_else(err)?;
    if !hex.is_ascii() || !(hex.len() == 6 || hex.len() == 8) {
        return Err(err());
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| err());
    let a = if hex.len() == 8 { byte(6)? } else { 255 };
    Ok(Rgba::new(byte(0)?, byte(2)?, byte(4)?, a))
}

impl Serialize for Accent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Accent::System => s.serialize_str("system"),
            Accent::Seed(c) => s.serialize_str(&to_hex(*c)),
        }
    }
}

impl<'de> Deserialize<'de> for Accent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s.trim().eq_ignore_ascii_case("system") {
            Ok(Accent::System)
        } else {
            from_hex(&s).map(Accent::Seed).map_err(D::Error::custom)
        }
    }
}

/// `Option<Rgba>` as an optional hex string.
pub(crate) mod hex_opt {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(c: &Option<Rgba>, s: S) -> Result<S::Ok, S::Error> {
        c.map(to_hex).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Rgba>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| from_hex(&s).map_err(D::Error::custom))
            .transpose()
    }
}
