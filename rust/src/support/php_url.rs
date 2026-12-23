//! PHP's `filter_var($url, FILTER_VALIDATE_URL)`: `php_filter_validate_url()` over what
//! `parse_url()` splits. Looser than Laravel's `url` rule ([`crate::rules::is_url`]), which knows
//! the protocols by name.

use std::net::Ipv6Addr;

/// Whether PHP's filter accepts `url`.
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
