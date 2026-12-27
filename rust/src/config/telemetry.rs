use crate::config::php_env::PhpEnv;

/// Whether the browser sends usage events to Whisper Money's PostHog. The key is in the frontend's
/// bundle, so this is what turns it off without building the image again. PHP has no such switch.
#[derive(Clone, Debug)]
pub struct Telemetry {
    pub enabled: bool,
}

impl Telemetry {
    /// `TELEMETRY_ENABLED`, on unless set. Anything but a clear yes (`off`, `no`, a typo) turns it off.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            enabled: env.value("TELEMETRY_ENABLED", true).to_filter_bool(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Telemetry;
    use crate::config::php_env::PhpEnv;

    #[test]
    fn telemetry_is_on_unless_turned_off() {
        let enabled = |pairs: &[(&str, &str)]| Telemetry::from_php_env(&PhpEnv::from_pairs(pairs)).enabled;

        assert!(enabled(&[]));
        assert!(enabled(&[("TELEMETRY_ENABLED", "true")]));
        for off in ["false", "0", "off", "no", "disabled"] {
            assert!(!enabled(&[("TELEMETRY_ENABLED", off)]), "{off}");
        }
    }
}
