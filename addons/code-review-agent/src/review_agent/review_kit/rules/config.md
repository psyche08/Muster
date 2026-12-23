---
paths: *.properties, *.yml, *.yaml, *.toml, *.ini, *.conf, *.plist, *.entitlements
---
- A key added or changed for one environment and missing in the others, or
  that no code reads; compare the sibling files.
- A name, type or unit that differs from what the code reads (seconds against
  milliseconds, a string against a list), and a changed default that alters
  existing deployments.
- Passwords, tokens and private keys in plain text; test hosts in production
  files.
- Duplicate keys, where the last one wins without a warning.
- Permissions, entitlements, exposed ports and CI triggers wider than the
  change needs; CI steps that run untrusted input with secrets.
- Dependency changes: a version that conflicts with the lock file or with the
  other modules, or a new dependency for something the project already has.
