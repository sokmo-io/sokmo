# Libraries with a change of our own

A copy stands here only while a release without the fault is missing. Cargo uses it through `[patch.crates-io]` in
`Cargo.toml`. A copy gets no notice about a security fix: look at its releases when the other packages are updated.

| Library | Changed | Why | Goes when |
| --- | --- | --- | --- |
| `laravel-rust-database` 0.7.0 (MIT) | `src/model/write.rs` and `src/model/query.rs`: `__refresh` and `into_first` keep their future on the heap, one line each | Since 0.6, reading and updating a large model needs so much more stack in a debug build that our tests overflow a 2 MiB thread | A release has the repair of [laravel/rust-framework#1639](https://github.com/laravel/rust-framework/issues/1639) **and** the tests pass without the copy: `into_first` is our own addition |
| `webauthn-rs-core` 0.6.3 (MPL-2.0) | `src/crypto.rs`: RSA keys from 2048 to 4096 bits, instead of 2048 only | LastPass makes passkeys with 3072 bits ([#1078](https://github.com/sokmo-io/sokmo/issues/1078)) | A release has the repair of [kanidm/webauthn-rs#626](https://github.com/kanidm/webauthn-rs/issues/626) |
