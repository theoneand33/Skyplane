# Skyplane

A Rust desktop assistant for Linux, macOS and Windows. `linux/` holds the code for all three systems; the name is historical. "Cloudglide" and the `cg-` prefix are the old name.

Before working in a crate, find it in the table in [`linux/README.md`](linux/README.md) and read its map in `linux/docs/`. When you move or add a module, update the map. [`GLOSSARY.md`](GLOSSARY.md) says what the names of the concepts mean.

## Check

Run in `linux/`. Without `TRANSCRIBE_DIR`, Cargo compiles the speech library from source.

```sh
export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

These compile only the code for the system you are on. After changing a module of another system, or an interface it implements, say that it is unchecked until that system's CI has run.

To see a UI change, render its scene to a picture. New states get made-up data in `crates/cg-ui/tests/ui/fixtures.rs`:

```sh
cargo run -p cg-ui --example scenes -- --scene composer --snap /tmp/composer.png --scale 2
```

## Conventions

- `cg-core` reaches the desktop, network and microphone only through the traits in `ports.rs`.
- Phrases that Skyplane understands without the model work in English and Spanish. Add and test both.
- A change that users notice gets an entry under **Unreleased** in `CHANGELOG.md`, in plain words about what they see. Version bumps belong to the release PR.
- Commit titles are conventional commits that state the effect for the user: `fix: keep Skyplane running when Hyprland moves the pointer`.
