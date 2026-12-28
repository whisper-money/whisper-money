//! PHP's `filter_var($email, FILTER_VALIDATE_EMAIL)`, which decides where the PHP app sends mail.

/// Whether PHP's `FILTER_VALIDATE_EMAIL` accepts the address: at most 254 characters, an ASCII
/// dot-atom local part, then a domain of at least two labels, the last starting with a letter, or
/// an IP literal. Quoted local parts and non-ASCII addresses are
/// refused, as PHP refuses them without `FILTER_FLAG_EMAIL_UNICODE`.
#[must_use]
pub fn is_valid(email: &str) -> bool {
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };

    email.len() <= 254 && local.len() <= 64 && is_dot_atom(local) && (is_host(domain) || is_ip_literal(domain))
}

fn is_dot_atom(local: &str) -> bool {
    local.split('.').all(|atom| {
        !atom.is_empty()
            && atom
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~-".contains(c))
    })
}

fn is_host(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();

    labels.len() >= 2
        && labels
            .last()
            .is_some_and(|top| top.starts_with(|c: char| c.is_ascii_alphabetic()))
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

fn is_ip_literal(domain: &str) -> bool {
    let Some(address) = domain.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) else {
        return false;
    };

    match address.strip_prefix("IPv6:") {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => address.parse::<std::net::Ipv4Addr>().is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::is_valid;

    /// What PHP 8.5's `filter_var($email, FILTER_VALIDATE_EMAIL)` answers for each address.
    #[test]
    fn it_accepts_and_refuses_the_known_addresses() {
        for (email, valid) in [
            ("valid@example.com", true),
            ("user+tag@example.co.uk", true),
            ("a@b.c", true),
            ("user@[127.0.0.1]", true),
            ("user@localhost", false),
            ("\"quoted local\"@example.com", false),
            ("ñandú@example.com", false),
            ("user@ñandú.es", false),
            ("a..b@example.com", false),
            (".a@example.com", false),
            ("a@example", false),
            ("a@-example.com", false),
            ("a@example..com", false),
            ("not-an-email", false),
            ("", false),
            (" ", false),
            ("user@[IPv6:::1]", true),
            ("a@x.c0m", true),
            ("a@x.co-m", true),
            ("a@x.xn--p1ai", true),
            ("a@x.1com", false),
            ("a@x.123", false),
            ("a@b@c.com", false),
            ("a@example.com\n", false),
            (&format!("{}@example.com", "a".repeat(65)), false),
            (&format!("a@{}.com", "b".repeat(64)), false),
            (
                &format!(
                    "{}@{}.com",
                    "a".repeat(64),
                    ["b".repeat(63), "c".repeat(63), "d".repeat(63)].join(".")
                ),
                false,
            ),
        ] {
            assert_eq!(is_valid(email), valid, "{email:?}");
        }
    }
}
