# Changelog

## [0.57.0](https://github.com/introspection-org/introspection-rust-sdk/compare/aauth-protocol-v0.56.0...aauth-protocol-v0.57.0) (2026-12-10)


### Features

* **aauth-protocol:** read a Person Server's accept_signature_algs ([#283](https://github.com/introspection-org/introspection-rust-sdk/issues/283)) ([38f8ecc](https://github.com/introspection-org/introspection-rust-sdk/commit/38f8eccf765b81599185a75885ae247dc88b5b1b))

## [0.56.0](https://github.com/introspection-org/introspection-rust-sdk/compare/aauth-protocol-v0.55.1...aauth-protocol-v0.56.0) (2026-12-10)


### ⚠ BREAKING CHANGES

* **aauth-protocol:** `Jwk` gains a public `pub_` field, so a struct literal without `..Default::default()` no longer compiles. `Algorithm` gains `MlDsa65`.

### Features

* **aauth-protocol:** sign and verify ML-DSA-65 ([#280](https://github.com/introspection-org/introspection-rust-sdk/issues/280)) ([21dd30b](https://github.com/introspection-org/introspection-rust-sdk/commit/21dd30bb2f5fe5c2b0fbaa9d8650581b3c167f0b))

## [0.55.1](https://github.com/introspection-org/introspection-rust-sdk/compare/aauth-protocol-v0.2.0...aauth-protocol-v0.55.1) (2026-11-20)


### Miscellaneous Chores

* release 0.55.1 with the cloud 0.87 walk snapshots ([#264](https://github.com/introspection-org/introspection-rust-sdk/issues/264)) ([041055f](https://github.com/introspection-org/introspection-rust-sdk/commit/041055fc2107e67b11d21a04ad5ec4b5e1113b64))

## [0.2.0](https://github.com/introspection-org/introspection-rust-sdk/compare/aauth-protocol-v0.1.0...aauth-protocol-v0.2.0) (2026-10-23)


### ⚠ BREAKING CHANGES

* **aauth:** the aauth-person-server crate is no longer maintained.

### Features

* **aauth:** federated access through a resource's Access Server ([#135](https://github.com/introspection-org/introspection-rust-sdk/issues/135)) ([5ab69b3](https://github.com/introspection-org/introspection-rust-sdk/commit/5ab69b3c5324a343e065d77a72de90c2a21c6c84))


### Code Refactoring

* **aauth:** retire the Rust Person Server and Access Server ([#145](https://github.com/introspection-org/introspection-rust-sdk/issues/145)) ([f8f8bf4](https://github.com/introspection-org/introspection-rust-sdk/commit/f8f8bf43c5c012c18356d8bfa8d7a3c2d4a4e3ea))

## 0.1.0 (2026-10-20)


### Features

* add the aauth-protocol and aauth-person-server crates in a Cargo workspace ([#124](https://github.com/introspection-org/introspection-rust-sdk/issues/124)) ([fe9ce52](https://github.com/introspection-org/introspection-rust-sdk/commit/fe9ce5256e2ac6e39aa4b278a1a03fc2324757f6))
