# authrs-client

Official client SDKs for the Authrs multi-tenant authentication service.

| SDK        | Package                                                                                   | Source                       | Status                          |
| ---------- | ----------------------------------------------------------------------------------------- | ---------------------------- | ------------------------------- |
| Rust       | [`authrs-client`](https://crates.io/crates/authrs-client) (crates.io)                     | [`rust/`](rust/)             | Built and released by CI        |
| TypeScript | [`@kaushik91/authrs-client`](https://www.npmjs.com/package/@kaushik91/authrs-client) (npm) | [`typescript/`](typescript/) | No longer built or published by CI (last npm release: 0.0.19) |

## Releasing

Push a version tag — that's the whole release:

```sh
git tag v1.2.3 && git push origin v1.2.3
```

The **Release** workflow runs the CI checks, takes the version from the tag, stamps it into `rust/Cargo.toml`, publishes to crates.io, and creates the GitHub release. The version committed in the manifest is not used for releases, so there is nothing to bump beforehand.

Required repository secret: `CARGO_REGISTRY_TOKEN`.
