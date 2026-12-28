//! Splits a URL into its parts, and checks one is valid.
//!
//! It reads URLs as PHP's `parse_url()` and `filter_var()` do, down to what they let through: which
//! host a URI names decides where an OAuth code is sent.

use std::net::Ipv6Addr;

/// The parts that say where a URI leads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UrlParts<'a> {
    pub scheme: Option<&'a str>,
    pub user: Option<&'a str>,
    pub pass: Option<&'a str>,
    pub host: Option<&'a str>,
    pub port: Option<u16>,
}

impl<'a> UrlParts<'a> {
    /// `php_url_parse_ex2()` of `ext/standard/url.c`, or none where it answers `false`.
    #[must_use]
    pub fn parse(url: &'a str) -> Option<Self> {
        let hostless = Some(Self::default());
        let Some((before, after)) = url.split_once(':') else {
            return match url.strip_prefix("//") {
                Some(rest) => Self::default().with_authority(rest),
                None => hostless,
            };
        };

        let is_scheme = before
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'));
        if !is_scheme && (after.is_empty() || before.contains(['?', '#'])) {
            return match url.strip_prefix("//") {
                Some(rest) => Self::default().with_authority(rest),
                None => hostless,
            };
        }
        if before.is_empty() || !is_scheme {
            return Self::with_port(url, after);
        }

        let found = Self {
            scheme: Some(before),
            ..Self::default()
        };
        if after.is_empty() {
            return Some(found);
        }
        if !after.starts_with('/') {
            // `claude.ai:80` is a host and its port, `mailto:80x` a scheme.
            let digits = digits_at(after, 6);
            let is_port = digits < 6 && matches!(after.as_bytes().get(digits), None | Some(b'/'));

            return if is_port {
                Self::with_port(url, after)
            } else {
                Some(found)
            };
        }

        match after.strip_prefix("//") {
            Some(rest) if before.eq_ignore_ascii_case("file") && rest.starts_with('/') => Some(found),
            Some(rest) => found.with_authority(rest),
            None => Some(found),
        }
    }

    /// A URL without a scheme, whose first colon may start a port.
    fn with_port(url: &'a str, after: &'a str) -> Option<Self> {
        let digits = digits_at(after, 6);
        let relative = url.strip_prefix("//");

        if (1..6).contains(&digits) && matches!(after.as_bytes().get(digits), None | Some(b'/')) {
            let found = Self {
                port: Some(after[..digits].parse().ok()?),
                ..Self::default()
            };

            return found.with_authority(relative.unwrap_or(url));
        }
        if after.is_empty() {
            return None;
        }

        match relative {
            Some(rest) => Self::default().with_authority(rest),
            None => Some(Self::default()),
        }
    }

    /// Reads `user:pass@host:port`, up to the path, the query or the fragment.
    fn with_authority(mut self, rest: &'a str) -> Option<Self> {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let address = match authority.rsplit_once('@') {
            Some((credentials, address)) => {
                (self.user, self.pass) = match credentials.split_once(':') {
                    Some((user, pass)) => (Some(user), Some(pass)),
                    None => (Some(credentials), None),
                };
                address
            }
            None => authority,
        };

        let is_ipv6 = address.starts_with('[') && address.ends_with(']');
        let host = match address.rsplit_once(':').filter(|_| !is_ipv6) {
            Some((host, port)) => {
                // PHP takes a port of 0 for none read yet.
                if self.port.is_none_or(|port| port == 0) && !port.is_empty() {
                    self.port = Some(port_of(port)?);
                }
                host
            }
            None => address,
        };
        if host.is_empty() {
            return None;
        }
        self.host = Some(host);

        Some(self)
    }
}

/// How many digits `text` starts with, up to `most`.
fn digits_at(text: &str, most: usize) -> usize {
    text.bytes().take(most).take_while(u8::is_ascii_digit).count()
}

/// `strtol()` of a port of 5 characters at most, which reads the number a text starts with.
fn port_of(text: &str) -> Option<u16> {
    if text.len() > 5 {
        return None;
    }
    let text = text.trim_start_matches([' ', '\t', '\n', '\u{b}', '\u{c}', '\r']);
    let (negative, number) = match text.strip_prefix('-') {
        Some(number) => (true, number),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let port = number[..digits_at(number, 5)].parse().ok()?;

    (!negative || port == 0).then_some(port)
}

/// `filter_var($url, FILTER_VALIDATE_URL)`: `php_filter_validate_url()` over what `parse_url()`
/// splits. Looser than Laravel's `url` rule ([`crate::rules::is_url`]), which knows the protocols by
/// name.
#[must_use]
pub fn is_valid(url: &str) -> bool {
    // The filter first drops what a URL can't hold, and rejects a URL that lost anything.
    if !url.bytes().all(|byte| byte.is_ascii_graphic()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'))
    {
        return false;
    }
    let Some(authority) = rest.strip_prefix("//") else {
        return !reads_as_port(rest) && needs_no_host(scheme);
    };
    if scheme.eq_ignore_ascii_case("file") && authority.starts_with('/') {
        return needs_no_host(scheme);
    }

    let authority = &authority[..authority.find(['/', '?', '#']).unwrap_or(authority.len())];
    let (user_info, host_and_port) = match authority.rsplit_once('@') {
        Some((user_info, rest)) => (Some(user_info), rest),
        None => (None, authority),
    };
    let host = match host_and_port.rsplit_once(':') {
        Some(_) if host_and_port.starts_with('[') && host_and_port.ends_with(']') => host_and_port,
        Some((host, port)) if is_port(port) => host,
        Some(_) => return false,
        None => host_and_port,
    };
    if host.is_empty() {
        return false;
    }
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    if web && !is_ipv6(host) && !is_hostname(host) {
        return false;
    }

    user_info.is_none_or(is_user_info)
}

fn needs_no_host(scheme: &str) -> bool {
    matches!(scheme, "mailto" | "news" | "file")
}

/// `a.com:80` and `a.com:80/x`: `parse_url()` reads a host and a port, so there is no scheme.
fn reads_as_port(rest: &str) -> bool {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();

    !rest.is_empty() && digits < 6 && matches!(rest.as_bytes().get(digits), None | Some(b'/')) && digits > 0
}

/// At most five characters that `strtol()` starts reading as 0 to 65535, or nothing.
fn is_port(port: &str) -> bool {
    if port.is_empty() {
        return true;
    }
    let unsigned = port.strip_prefix(['+', '-']).unwrap_or(port);
    let digits = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let Ok(number) = unsigned[..digits].parse::<u32>() else {
        return false;
    };

    port.len() <= 5 && number <= 65535 && (number == 0 || !port.starts_with('-'))
}

/// An address in brackets.
fn is_ipv6(host: &str) -> bool {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .is_some_and(|address| address.parse::<Ipv6Addr>().is_ok())
}

/// `FILTER_VALIDATE_DOMAIN` with `FILTER_FLAG_HOSTNAME`: labels of up to 63 letters, digits and
/// inner hyphens, up to 253 characters, with or without the root's dot.
fn is_hostname(host: &str) -> bool {
    let (labels, rooted) = match host.strip_suffix('.') {
        Some(labels) => (labels, true),
        None => (host, false),
    };
    let count = labels.split('.').count();

    labels.len() <= 253
        && labels.split('.').enumerate().all(|(index, label)| {
            // PHP looks for the last label's closing hyphen at the end of the string, so the
            // root's dot hides it.
            let hyphen_ends = !(rooted && index + 1 == count) && label.ends_with('-');
            label.len() <= 63
                && label.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric())
                && !hyphen_ends
                && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn is_user_info(text: &str) -> bool {
    let (user, password) = text.split_once(':').unwrap_or((text, ""));

    [user, password].into_iter().all(|part| {
        let bytes = part.as_bytes();
        let mut index = 0;
        while let Some(&byte) = bytes.get(index) {
            if byte == b'%' {
                if !(bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
                    && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit))
                {
                    return false;
                }
                index += 3;
            } else if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:".contains(&byte) {
                index += 1;
            } else {
                return false;
            }
        }
        true
    })
}
