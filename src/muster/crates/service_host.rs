// Shared build-time validation. Only a DNS name may vary. Keep schemes,
// ports, paths, and redirect policy in their respective clients.
fn service_host(key: &str) {
    println!("cargo:rerun-if-env-changed={key}");
    let host = match std::env::var(key) {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => String::new(),
        Err(_) => panic!("{key} must be an ASCII host name"),
    };
    assert!(
        host.is_empty()
            || (host.len() <= 253
                && host.contains('.')
                && host.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                && host
                    .rsplit('.')
                    .next()
                    .unwrap()
                    .bytes()
                    .all(|b| b.is_ascii_alphabetic())),
        "{key} must be a DNS host name without scheme, port or path"
    );
    println!("cargo:rustc-env={key}={host}");
}
