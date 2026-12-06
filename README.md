# authrs-client

Official Rust client SDK for the Authrs multi-tenant authentication service:
[`authrs-client`](https://crates.io/crates/authrs-client) on crates.io, source in [`rust/`](rust/).

- [`rust/README.md`](rust/README.md): installation, quick start, configuration, errors, platform users.
- [`rust/docs/guide.md`](rust/docs/guide.md): per-endpoint behaviour and common flows.

The TypeScript client (`@kaushik91/authrs-client` on npm, last release 0.0.19) has been
removed from this repository and is no longer maintained.

## Releasing

Push a version tag — that's the whole release:

```sh
git tag v1.2.3 && git push origin v1.2.3
```

The **Release** workflow runs the CI checks, takes the version from the tag, stamps it into `rust/Cargo.toml`, publishes to crates.io, and creates the GitHub release. The version committed in the manifest is not used for releases, so there is nothing to bump beforehand.

Required repository secret: `CARGO_REGISTRY_TOKEN`.
