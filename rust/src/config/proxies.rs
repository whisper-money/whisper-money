use std::net::IpAddr;

use crate::config::env_values::{EnvValues, Value};

/// Symfony's `IpUtils::PRIVATE_RANGES`, which `PRIVATE_SUBNETS` (or `private_ranges`) stands for.
const PRIVATE_RANGES: [&str; 9] = [
    "127.0.0.0/8",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "100.64.0.0/10",
    "::1/128",
    "fc00::/7",
    "fe80::/10",
];

/// Which proxies' `X-Forwarded-*` headers describe the client (`bootstrap/app.php`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustedProxies {
    /// Whichever proxy calls the app: `TRUSTED_PROXIES` isn't a string (unset, `null`, `true`…).
    Calling,
    /// The comma-separated entries of `TRUSTED_PROXIES`, trimmed, as Symfony gets them.
    Listed(Vec<String>),
}

/// The proxies to trust.
#[derive(Clone, Debug)]
pub struct Proxies {
    pub trusted: TrustedProxies,
}

impl Proxies {
    /// `is_string($trustedProxies) ? array_map('trim', explode(',', $trustedProxies)) : '*'`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        let trusted = match env.get("TRUSTED_PROXIES") {
            Some(Value::Text(proxies)) => TrustedProxies::Listed(
                proxies
                    .split(',')
                    .map(|proxy| crate::support::strings::trim(proxy).to_owned())
                    .collect(),
            ),
            _ => TrustedProxies::Calling,
        };

        Self { trusted }
    }

    /// What the framework's `trust_proxies` is given for the same trust as Symfony's
    /// `setTrustedProxies()`: `REMOTE_ADDR` is the calling proxy (`*`), `PRIVATE_SUBNETS` the
    /// private ranges, and an entry that is no address or network (blank, a literal `*`, a typo)
    /// matches no proxy, so it is left out instead of stopping the app.
    #[must_use]
    pub fn for_framework(&self) -> Vec<String> {
        let TrustedProxies::Listed(proxies) = &self.trusted else {
            return vec!["*".to_owned()];
        };

        proxies
            .iter()
            .flat_map(|proxy| match proxy.as_str() {
                "REMOTE_ADDR" => vec!["*".to_owned()],
                "PRIVATE_SUBNETS" | "private_ranges" => PRIVATE_RANGES.map(str::to_owned).to_vec(),
                proxy if is_network(proxy) => vec![proxy.to_owned()],
                _ => Vec::new(),
            })
            .collect()
    }
}

/// An IP address, or one with a prefix length its family allows (`10.0.0.0/8`).
fn is_network(proxy: &str) -> bool {
    let (address, prefix) = match proxy.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix)),
        None => (proxy, None),
    };
    let Ok(address) = address.parse::<IpAddr>() else {
        return false;
    };
    let longest = if address.is_ipv4() { 32 } else { 128 };

    prefix.is_none_or(|prefix| prefix.parse::<u8>().is_ok_and(|prefix| prefix <= longest))
}

#[cfg(test)]
mod tests {
    use super::{Proxies, TrustedProxies};
    use crate::config::env_values::EnvValues;

    fn trusted(value: Option<&str>) -> Vec<String> {
        let pairs: Vec<_> = value.map(|value| ("TRUSTED_PROXIES", value)).into_iter().collect();

        Proxies::from_env_values(&EnvValues::from_pairs(&pairs)).for_framework()
    }

    #[test]
    fn the_framework_gets_the_trust_symfony_gives() {
        assert_eq!(trusted(None), ["*"]);
        assert_eq!(trusted(Some("null")), ["*"]);
        assert_eq!(trusted(Some("true")), ["*"]);
        // Blank, a literal `*` and a typo match no proxy in Symfony: none is trusted.
        assert!(trusted(Some("")).is_empty());
        assert!(trusted(Some("*")).is_empty());
        assert_eq!(
            trusted(Some(" 10.0.0.0/8 ,, 10.0.0.1/33, not-an-ip, ::1")),
            ["10.0.0.0/8", "::1"]
        );
        assert_eq!(trusted(Some("REMOTE_ADDR")), ["*"]);
        assert_eq!(trusted(Some("PRIVATE_SUBNETS")).len(), 9);
        assert_eq!(
            Proxies::from_env_values(&EnvValues::from_pairs(&[("TRUSTED_PROXIES", "")])).trusted,
            TrustedProxies::Listed(vec![String::new()])
        );
    }
}
