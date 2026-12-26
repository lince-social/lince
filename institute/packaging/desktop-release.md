## Desktop downloads

Extract the entire archive and keep the `bin` and `share` directories together. The desktop requires a Vulkan 1.3 device with descriptor indexing.

| Platform | Archive | Launch |
| --- | --- | --- |
| Linux x64 | `lince-x86_64-unknown-linux-gnu.tar.gz` | Run `lince/bin/lince` in Wayland. The archive also includes Park and the CAD worker. |
| Windows x64 | `lince-x86_64-pc-windows-msvc.zip` | Install the GPU vendor’s Vulkan driver and open `lince\bin\lince.exe`. |
| Apple Silicon | `lince-aarch64-apple-darwin.tar.gz` | Run `lince/bin/lince` from a terminal with the Vulkan SDK active. |
| Intel Mac | `lince-x86_64-apple-darwin.tar.gz` | Run `lince/bin/lince` from a terminal with the Vulkan SDK active. |

On macOS install the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home) including MoltenVK. Check that `vulkaninfo --summary` lists your GPU. Stage requires Tier 2 argument buffers.
