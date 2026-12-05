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
        };
        if ok { Ok(()) } else { Err(format!("{value:?} is not a valid value for {}", self.key)) }
    }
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
    }
}
