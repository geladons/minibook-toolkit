# AGENTS.md

This repository is part of the **geladons/agents** ecosystem.

Ecosystem navigator and agent instructions: <http://gitea.lan:3000/geladons/agents>

## Rules for coding agents

- Keep the project clean-room and MIT-licensed. Do not copy third-party product code or assets.
- Do not commit `target/` or other generated build artifacts.
- Keep `README.md` factual and synchronized with the current implementation.
- Record externally observable measurements and important engineering decisions in `AGENT_LOG.md`.
- There are no secrets in this repository; do not add credentials, tokens or private machine data.
- Make local commits only. Remote creation and pushing are handled by the team lead.

## Build orientation

Primary host target: `stable-x86_64-pc-windows-gnu` (Rust edition 2021).

Useful commands:

```powershell
cargo check
cargo test
cargo build --release
cargo run --example generate_icons
```

The Linux backend is design-targeted at `x86_64-unknown-linux-gnu`; use `cargo check --target x86_64-unknown-linux-gnu` for compile coverage when the target standard library is installed.
