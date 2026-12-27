# Libraries with a change of our own

A copy stands here only while a release without the fault is missing. Cargo uses it through `[patch.crates-io]` in
`Cargo.toml`. A copy gets no notice about a security fix: look at its releases when the other packages are updated.

| Library | Changed | Why | Goes when |
| --- | --- | --- | --- |
| `webauthn-rs-core` 0.6.3 (MPL-2.0) | `src/crypto.rs`: RSA keys from 2048 to 4096 bits, instead of 2048 only | LastPass makes passkeys with 3072 bits ([#1078](https://github.com/sokmo-io/sokmo/issues/1078)) | A release has the repair of [kanidm/webauthn-rs#626](https://github.com/kanidm/webauthn-rs/issues/626) |
