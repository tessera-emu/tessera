//! Declarative per-system settings. A system describes its options; GUIs
//! render them and config files store them, without either knowing the
//! system.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingKind {
    /// Value is `"true"` or `"false"`.
    Toggle,
    /// Value is one of the listed choice ids.
    Choice(&'static [(&'static str, &'static str)]),
    /// Value is an integer in `min..=max`, formatted in decimal.
    Range { min: i64, max: i64 },
    /// Value is this many colours, `#RRGGBB`, separated by spaces. Set in
    /// the config; GUIs show it but don't step through it.
    Colours(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingDef {
    /// Config key, e.g. `"palette"`.
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: SettingKind,
    pub default: &'static str,
}

impl SettingDef {
    /// Check that `value` is valid for this setting.
    pub fn validate(&self, value: &str) -> Result<(), String> {
        let ok = match self.kind {
            SettingKind::Toggle => matches!(value, "true" | "false"),
            SettingKind::Choice(choices) => choices.iter().any(|(id, _)| *id == value),
            SettingKind::Range { min, max } => value.parse::<i64>().is_ok_and(|v| (min..=max).contains(&v)),
            SettingKind::Colours(n) => parse_colours(value).is_some_and(|c| c.len() == n),
        };
        if ok { Ok(()) } else { Err(format!("{value:?} is not a valid value for {}", self.key)) }
    }
}

/// Colours written `#RRGGBB` (the `#` optional), separated by spaces or
/// commas; `None` if any isn't one.
pub fn parse_colours(value: &str) -> Option<Vec<[u8; 3]>> {
    value
        .split([' ', ',', '\t'])
        .filter(|s| !s.is_empty())
        .map(|s| {
            let hex = s.strip_prefix('#').unwrap_or(s);
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_each_kind() {
        let choice = SettingDef {
            key: "palette",
            label: "",
            description: "",
            kind: SettingKind::Choice(&[("green", "Green"), ("grey", "Grey")]),
            default: "green",
        };
        assert!(choice.validate("grey").is_ok());
        assert!(choice.validate("pink").is_err());

        let toggle = SettingDef { kind: SettingKind::Toggle, ..choice };
        assert!(toggle.validate("true").is_ok());
        assert!(toggle.validate("yes").is_err());

        let range = SettingDef { kind: SettingKind::Range { min: 1, max: 4 }, ..choice };
        assert!(range.validate("3").is_ok());
        assert!(range.validate("9").is_err());

        let colours = SettingDef { kind: SettingKind::Colours(2), ..choice };
        assert!(colours.validate("#E0F8D0 081820").is_ok());
        assert!(colours.validate("#E0F8D0, #081820").is_ok());
        assert!(colours.validate("#E0F8D0").is_err(), "too few");
        assert!(colours.validate("#E0F8D0 #08182G").is_err(), "not hex");
        assert_eq!(parse_colours("#ff0080"), Some(vec![[0xFF, 0x00, 0x80]]));
    }
}
