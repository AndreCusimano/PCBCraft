# Contributing to PCBCraft

Thank you for your interest in PCBCraft.

## Workflow

- Open pull requests against the `dev` branch. `main` only receives released versions.
- Keep each pull request focused on one change and describe what it does and why.

## Before opening a pull request

Run these from the repository root:

```sh
cargo fmt
cargo clippy --workspace --all-targets
cargo test --workspace
```

## Guidelines

- Keep the core crate (`crates/pcbcraft-core`) free of GUI dependencies. GUI code belongs in `crates/pcbcraft-ui`.
- Clean-room rule: do not copy code, assets, file format documentation or screenshots from commercial or proprietary EDA tools. Implement behaviour from public knowledge and your own specifications.
- By contributing, you agree that your contributions are licensed under GPL-3.0-or-later.
