# CLAUDE.md

The guide for AI coding agents in this repository is **[`AGENTS.md`](AGENTS.md)**. Read it first; everything below is only a
reminder of what matters most.

* The product is the Rust workspace in `rust/` (Windows engine `redcastd` + Slint window `redcast-ui`). Gates: `cargo fmt --all`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
* Picture quality is judged on real frames, the same frames for every variant ([`docs/rust/VALIDATION.md`](docs/rust/VALIDATION.md)).
  Never trade quality for speed silently; always say what you did **not** verify.
* Camera frames never go into the repository, logs or any online service. Do not kill or restart a running `redcastd` /
  `redcast-ui` the user may be using.
* The contract (`docs/rust/API.md` Appendix B ↔ `redcast-proto/src/paths.rs` ↔ schema ↔ `src/nvbroadcast/api/paths.json`) changes only
  additively and is regenerated with `UPDATE_SCHEMA=1 cargo test -p redcast-proto`.
* Keep the upstream credits (LICENSE, NOTICE, file headers, About text) while any upstream code runs.
