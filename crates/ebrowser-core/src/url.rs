//! The little of Foundation's `URL` that the models lean on. `URL(string:)?.host` keeps the
//! host's case and leaves out the user and the port; a string `URL(string:)` refuses has none.

/// The host of `s`, as `URL(string: s)?.host` gives it.
pub fn host(s: &str) -> Option<&str> {
    let authority = authority(s)?;
    let after_user = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(rest) = after_user.strip_prefix('[') {
        // An IPv6 literal: Foundation gives it without its brackets.
        rest.split_once(']').map(|(h, _)| h)?
    } else {
        after_user.split_once(':').map_or(after_user, |(h, _)| h)
    };
    (!host.is_empty()).then_some(host)
}

/// The port of `s`, when it names one.
pub fn port(s: &str) -> Option<u16> {
    let authority = authority(s)?;
    let after_user = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let port = match after_user.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?.1.strip_prefix(':')?,
        None => after_user.split_once(':')?.1,
    };
    port.parse().ok()
}

fn authority(s: &str) -> Option<&str> {
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = s.split_once("://")?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_keeps_case_and_drops_user_and_port() {
        assert_eq!(host("https://Shop.Example.co.uk/basket?x=1"), Some("Shop.Example.co.uk"));
        assert_eq!(host("http://me:pw@localhost:3000/a"), Some("localhost"));
        assert_eq!(port("http://me:pw@localhost:3000/a"), Some(3000));
        assert_eq!(host("http://[::1]:8080/"), Some("::1"));
        assert_eq!(port("http://[::1]:8080/"), Some(8080));
        assert_eq!(port("https://example.com/"), None);
        assert_eq!(host("about:blank"), None);
        assert_eq!(host("not a url"), None);
    }
}
