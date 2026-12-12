<p align=center>
<img width="24%" src="institute/assets/logo/white_in_black.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/black_in_white.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/white_in_black.svg" alt="Lince Logo">
<img width="24%" src="institute/assets/logo/black_in_white.svg" alt="Lince Logo">
</p>

# Lince

Tool for registry, interconnection and automation of Needs and Contributions with open scope.

The documentation for the Lince tool is inside the app.

# Usage

> Hic sunt dracones.

You can download the latest release binary from the builds, or if you want to compile yourself:

```bash
nix develop .#interface -c cargo run
```

`lince` opens Lince's interface in a window; `lince --park` runs the same interface as the desktop session (see [Park](institute/packaging/linux/park.md)). The interface links Wayland and Vulkan system libraries, which the `interface` development shell provides. `cargo run -p lince --no-default-features -- --server` builds and runs the headless server without it.

For offline communication, see [local DNS and DHCP](institute/packaging/lan/README.md) and [short radio messages between Cells](crates/radio/README.md).

# Disclaimer

Lince is a non-profit project that builds the Lince tool, it tries to facilitate the connection between people and resources, by transforming needs and contributions into data. The gains and losses related to the interaction, such as transportation, production and services themselves, remain the responsibility and risk of the parties involved.

Lince embeds required licenses of dependencies, check in the interface on the Licenses tab in edit mode.

# License

[MIT](LICENSE)
