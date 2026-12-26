# Build the Lince release

Extract the full source archive. The `revision` file identifies the commit.
The root Cargo.lock pins the application. Cargo reads the bundled registry
and Git dependencies from `vendor/` through `.cargo/config.toml`.
The independent test projects under Laboratory have their own lockfiles.

On Linux, install Nix with flakes enabled and run the following from this directory.

```sh
nix develop .#interface -c env CARGO_NET_OFFLINE=true cargo xtask release
```

Nix obtains the toolchain and system libraries specified in flake.lock.
The Cargo step can run offline. For an installed Nix package, use `nix build .#lince`
and run `result/bin/lince`. This also uses the bundled Cargo dependencies.
To check the dependency bundle before building,
run `nix develop .#interface -c cargo metadata --frozen --format-version 1 >/dev/null`.

On Windows and macOS follow the compiler wrapper instructions in README.md.
With the toolchain from rust-toolchain.toml and the platform SDK installed,
run `cargo xtask release` from the project root. Extract near the drive root
on Windows to keep vendor paths short.

The output is `target/<host-triple>/release/lince` or `lince.exe`.
Run it directly for a desktop or pass `--server` for a server. Add `--facade`
to serve the HTTP API. Linux also supports `--park` and confined CAD operations.

For the release compiler settings, asset layout and notices see
`.github/workflows/build.yml` and `.github/scripts/desktop_release.py`.
For a modified distribution, set LINCE_REVISION and LINCE_SOURCE_URL at
compile time to identify and offer the matching source. See COPYING.
