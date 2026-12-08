# SSH login with a Muster device key

Use OpenSSH's `AuthorizedKeysCommand` on the target Mac or Linux host. The installed `muster ssh-authorized-key %k` helper asks the local daemon whether the offered key belongs to an active peer authorized for TCP 22 on this target. A stopped daemon, an unsupported RPC, or denied access produces no key. OpenSSH verifies the client's signature. Only new authentications consult this hook.

## Configure one account

Install matching versions of the CLI and daemon. The command executable and its parent directories must meet OpenSSH's ownership and write-permission requirements. On macOS install a root-owned copy of the packaged `Muster.app/Contents/Helpers/muster` under a protected absolute path, such as `/usr/local/libexec/muster`. Enable Remote Login for the intended account. The following sshd_config example uses a synthetic account, `operator`, which owns the target daemon and socket. OpenSSH expands the login account's home directory and offered key when invoking the helper. See the [OpenSSH configuration reference](https://man.openbsd.org/sshd_config#TOKENS).

```text
Match User operator
    AuthorizedKeysCommand /usr/local/libexec/muster --socket "%h/Library/Application Support/Muster/musterd.sock" ssh-authorized-key %k
    AuthorizedKeysCommandUser operator
Match all
```

On a Linux host using the packaged system service, use the installed `/opt/muster/bin/muster`, socket `/var/lib/muster/musterd.sock` and the service owner as command user. Keep the Match restricted to the intended login account. Protect the command and socket paths against other users. Grant network access for TCP 22 to the intended devices and allow them in the receiving device's network service policy.

## Migrate existing keys

OpenSSH checks its configured key files before invoking the command. Remove Muster device keys copied into the account's ordinary authorized_keys or other independent trust sources, and remove the legacy Muster export from AuthorizedKeysFile. Keep unrelated recovery keys. If this account should accept public keys exclusively through Muster, use `AuthorizedKeysFile none` inside its Match block. The legacy daemon option `--authorized-keys PATH` retires its old generated file at startup. Installed daemons and sshd configuration must both be upgraded.

Keep a recovery session open during cutover. Validate the configuration with `sshd -t` and inspect the effective settings for the actual user with `sshd -T -C user=operator,host=localhost,addr=127.0.0.1` before reloading sshd. With the Mac awake and locked, establish a fresh, non-multiplexed connection using an allowed device. Withdraw that device's TCP 22 access on the target and retry a fresh connection with the same key. Check other enabled SSH credentials separately. Restoring the grant should permit a fresh login while the console remains locked.
