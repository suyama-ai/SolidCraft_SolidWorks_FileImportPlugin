# Third-party notices

- The importer and the vendored SolidCraft geometry/kernel sources come from
  [SolidCraft PR 5821](https://github.com/tangency-labs/solidcraft/pull/5821),
  commit 0c9fce9cb162e631e5809c11398349b00a127c08, under MIT or Apache-2.0.
  The plugin WIT is from SolidCraft v0.45.0 under the same terms.
- The vendored `parasolid-core` 0.3.5 reader is from monozukuri-ai/parasolid-kit,
  with the SolidCraft patches documented in `vendor/parasolid-core/SOLIDCRAFT-PATCH.md`.
  Its MIT and Apache-2.0 license notices are included.
- The vendored truck crates and matext4cgmath are the Apache-2.0 copies
  used by the SolidCraft source above. Their license files are included.
- cadmpeg 0.6.3 is by the cadmpeg authors (Apache-2.0). The versions of
  Rust dependencies used to build this component are pinned in Cargo.lock.
- SolidWorks and Parasolid are names of their respective owners.

For the standalone WASM host, the vendored truck-geotrait build keeps randomized
trial helpers native-only, the truck STEP writer uses a fixed timestamp on WASM,
and the vendored zip crate uses getrandom's unsupported backend on WASM. That
backend reports an error if entropy is requested. These changes remove browser
bindings. The plugin uses in-memory ZIP and STEP operations.
