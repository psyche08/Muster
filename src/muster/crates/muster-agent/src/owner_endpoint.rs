//! Rules for an API endpoint the owner configures with their own key: voice
//! input's speech-to-text service (ADR 0010) and the AX agent's LLM
//! (ADR 0024). Which roots a request may go to, and how a provider's reply
//! is flattened and kept free of the key before anyone sees it.

const MAX_URL: usize = 2048;

/// An owner-configured API root a request may go to: HTTPS anywhere, or
/// HTTP to this machine for a local model server; never credentials, a
/// query or a fragment, which could leak or redirect what is sent.
pub fn checked_base_url(base: &str) -> Result<url::Url, String> {
    let base = base.trim();
    if base.is_empty() {
        return Err("the API base URL is empty".into());
    }
    if base.len() > MAX_URL {
        return Err("the API base URL is too long".into());
    }
    let url = url::Url::parse(base).map_err(|_| "the API base URL is not a URL".to_owned())?;
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err("the API base URL has no host".into()),
    };
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        _ => return Err("the API base URL must use HTTPS (HTTP only to this device)".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the API base URL must not carry credentials".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("the API base URL must not have a query or fragment".into());
    }
    Ok(url)
}

/// `text` with every occurrence of `key` replaced. A key shorter than 8
/// characters is left alone: it would match ordinary words.
pub(crate) fn redact(text: &str, key: &str) -> String {
    if key.len() < 8 {
        return text.to_owned();
    }
    text.replace(key, "[key]")
}

/// `text` as one line of at most `limit` characters: control characters
/// become spaces, runs of white space one space, and a longer line ends
/// in `…`.
pub(crate) fn bounded(text: &str, limit: usize) -> String {
    let flat = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= limit {
        return flat;
    }
    let mut cut: String = flat.chars().take(limit.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_anywhere_and_http_only_to_this_device() {
        for base in [
            "https://api.example.com",
            "https://api.example.com/v1",
            "http://127.0.0.1:3425",
            "http://localhost:8080/v1",
            "http://[::1]:9000",
        ] {
            assert!(checked_base_url(base).is_ok(), "{base}");
        }
    }

    #[test]
    fn roots_that_could_leak_or_redirect_are_refused() {
        for base in [
            "",
            "api.example.com/v1",
            "http://api.example.com/v1",
            "http://192.168.1.2/v1",
            "ftp://api.example.com",
            "https://user:pass@api.example.com/v1",
            "https://api.example.com/v1?key=abc",
            "https://api.example.com/v1#x",
        ] {
            assert!(checked_base_url(base).is_err(), "{base}");
        }
        assert!(checked_base_url(&format!("https://{}.example.com", "a".repeat(MAX_URL))).is_err());
    }

    #[test]
    fn replies_are_one_bounded_line_without_the_key() {
        let key = "sk-test-secret-0000";
        assert_eq!(
            redact(&format!("invalid key {key}"), key),
            "invalid key [key]"
        );
        assert_eq!(redact("short key abc", "abc"), "short key abc");
        assert_eq!(bounded("one\ntwo\t three", 100), "one two three");
        assert_eq!(bounded("abcdef", 4), "abc…");
    }
}
