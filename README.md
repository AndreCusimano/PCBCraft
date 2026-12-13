# PCBCraft

PCBCraft is a schematic capture and PCB layout desktop application written in Rust. It includes a schematic editor, a PCB editor with an interactive router, design rule checking (DRC), a 3D board view, Gerber, Excellon, PDF and BOM output, KiCad import, and an MCP server so AI assistants can work on designs.

Status: Early development (0.x): file formats may still change.

## Download

Prebuilt archives are attached to each release on the [GitHub Releases page](https://github.com/AndreCusimano/PCBCraft/releases):

| Platform | Archive |
| --- | --- |
| Linux x86_64 | `pcbcraft-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux ARM64 | `pcbcraft-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| Windows x86_64 | `pcbcraft-<version>-x86_64-pc-windows-msvc.zip` |
| Windows ARM64 | `pcbcraft-<version>-aarch64-pc-windows-msvc.zip` |
| macOS Intel | `pcbcraft-<version>-x86_64-apple-darwin.tar.gz` |
| macOS Apple Silicon | `pcbcraft-<version>-aarch64-apple-darwin.tar.gz` |

The macOS archives contain `PCBCraft.app`. The app is not signed or notarized, so the first time either right-click it and choose Open, or run:

```sh
xattr -dr com.apple.quarantine PCBCraft.app
```

On Windows, SmartScreen may warn about an unknown publisher. Choose "More info" and then "Run anyway".

Each release also includes `SHA256SUMS.txt` to verify the downloads.

## Build from source

1. Install Rust with [rustup](https://rustup.rs) (stable toolchain).
2. Install the system packages for GTK, X11 and OpenGL.
   - Debian/Ubuntu:
     ```sh
     sudo apt-get install -y libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev libgl1-mesa-dev
     ```
   - Fedora:
     ```sh
     sudo dnf install gtk3-devel libxkbcommon-devel mesa-libGL-devel
     ```
   - macOS and Windows need no extra packages.
3. Clone and run:
   ```sh
   git clone https://github.com/AndreCusimano/PCBCraft.git
   cd PCBCraft
   cargo run --release
   ```

Run the tests with `cargo test --workspace`.

## Command line

```sh
pcbcraft --open <document name>      # open a document tab at start (repeatable; append :3d for the PCB 3D view)
pcbcraft --mcp [--port N]            # stdio MCP bridge for AI assistants
```

The application also serves MCP over HTTP on `127.0.0.1:47810`.

## Repository layout

- `crates/pcbcraft-core`: data model, connectivity, DRC, routing, outputs, import and export. No GUI dependencies.
- `crates/pcbcraft-ui`: the egui application (binary `pcbcraft`).

## Branches

- `main`: released versions, tagged `vX.Y.Z`.
- `dev`: development. Contributions are pull requests to `dev`. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

PCBCraft is free software licensed under the GNU General Public License v3.0 or later (GPL-3.0-or-later). See [LICENSE](LICENSE).
