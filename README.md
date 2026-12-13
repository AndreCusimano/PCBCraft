# PCBCraft

PCBCraft is a schematic capture and PCB layout desktop application written in Rust. It includes a schematic editor, a PCB editor with an interactive router, design rule checking (DRC), a 3D board view, Gerber, Excellon, PDF and BOM output, KiCad import, and an MCP server so AI assistants can work on designs.

Status: Early development (0.x): file formats may still change.

## Screenshots

The screenshots show a split keyboard project. Click one to see it at full size.

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/01-new-project.png"><img src="docs/screenshots/01-new-project.png" alt="New project"></a><br><b>New project</b>: Start from title block, stack-up, rules and output job templates. Import from KiCad (Altium: to be defined).</td>
    <td width="50%" valign="top"><a href="docs/screenshots/02-general-library.png"><img src="docs/screenshots/02-general-library.png" alt="General library"></a><br><b>General library</b>: Components with symbol, footprint and 3D model, parameters and purchase links.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/03-hierarchical-schematic.png"><img src="docs/screenshots/03-hierarchical-schematic.png" alt="Hierarchical schematic"></a><br><b>Hierarchical schematic</b>: Sheets and project parameters; rooms can be generated from the sheets.</td>
    <td width="50%" valign="top"><a href="docs/screenshots/04-schematic.png"><img src="docs/screenshots/04-schematic.png" alt="Schematic"></a><br><b>Schematic</b>: Selected component with its properties, pins and footprint in the side panel.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/05-pcb-2d.png"><img src="docs/screenshots/05-pcb-2d.png" alt="PCB 2D"></a><br><b>PCB 2D</b>: Nets and component library on the left, layers and colours on the right.</td>
    <td width="50%" valign="top"><a href="docs/screenshots/06-pcb-3d.png"><img src="docs/screenshots/06-pcb-3d.png" alt="PCB 3D"></a><br><b>PCB 3D</b>: STEP models, view cube, transparency and visibility per object type.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/07-split-view.png"><img src="docs/screenshots/07-split-view.png" alt="Split view"></a><br><b>Split view</b>: Schematic and board in sync; views can be split across windows and screens.</td>
    <td width="50%" valign="top"><a href="docs/screenshots/08-assembly.png"><img src="docs/screenshots/08-assembly.png" alt="Assembly"></a><br><b>Assembly</b>: The board and its mechanical case (STEP) in one 3D model.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/09-stack-up.png"><img src="docs/screenshots/09-stack-up.png" alt="Stack-up"></a><br><b>Stack-up</b>: Layers and materials, impedance profiles with calculator, via types.</td>
    <td width="50%" valign="top"><a href="docs/screenshots/10-template.png"><img src="docs/screenshots/10-template.png" alt="Template"></a><br><b>Template</b>: Sheet, grid, zones and a title block with parameters.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><a href="docs/screenshots/11-design-rules.png"><img src="docs/screenshots/11-design-rules.png" alt="Design rules"></a><br><b>Design rules</b>: Rules with priority, scope and categories.</td>
    <td width="50%" valign="top"><a href="docs/screenshots/12-output-job.png"><img src="docs/screenshots/12-output-job.png" alt="Output job"></a><br><b>Output job</b>: Gerber X2, drill, BOM, pick and place, PDF and STEP in one run.</td>
  </tr>
</table>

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

## Release builds

The six release archives are built on a Mac with `scripts/release.sh`, one target at a time: macOS natively,
Linux with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) and Windows with
[cargo-xwin](https://github.com/rust-cross/cargo-xwin).

```sh
brew install zig
cargo install --locked cargo-zigbuild cargo-xwin
scripts/release.sh            # writes dist/*.tar.gz, dist/*.zip and dist/SHA256SUMS.txt
gh release create v<version> dist/*
```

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
