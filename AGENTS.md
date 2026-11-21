# Working in this repository

- Every tool comes from the flake's dev shell (`Lean 4.35.0`, `lake`, `lean4export`, `nanoda_bin`,
  `rustc`, `cargo`, `clippy`, `rustfmt`, `python3`, `git`, `make`); run commands in its pinned
  profile, never a plain `nix develop` and never a tool from outside it:
  `nix develop ~/.local/state/lean-tools/devshell -c <command>`.
- Create or refresh the pinned profile once, and whenever `flake.nix` or `flake.lock` changes:
  `mkdir -p ~/.local/state/lean-tools && nix develop --profile ~/.local/state/lean-tools/devshell -c true`.
- `flake.nix` pins `nixpkgs` via `flake.lock` and asserts `lean.version == "4.35.0"` and
  `lean-toolchain == "leanprover/lean4:v4.35.0"`. A missing tool is added to `flake.nix`, then the
  profile is rebuilt.
- Lean builds from the root with Lake (`lake build`: `Samples` from `examples/` via
  `srcDir = "examples"`, `olean-extract`, `export-names`), Rust builds from `rust/`
  (`cargo build --release --manifest-path rust/Cargo.toml`), and `Makefile` wraps both (`make build`,
  `make views`, `make serve` on `PORT ?= 8000`, `make check`, `make clean`). Open
  `build/views/index.html` directly over `file://` or via `make serve`.
- `rust/` uses Rust `std` only (zero external Cargo dependencies) so builds are fast, offline, and
  reproducible inside Nix.
- Run Lean builds and exports under a `timeout`; sample/test Lean proofs depend only on `propext`
  and `Quot.sound` (`make check` verifies with `nanoda_bin` and runs `cargo test` + `clippy`).
- Generic static viewer files live in `viewer/`:
  - `index.html` / `index.js`: hub index across operating project, external libraries, core closure, and `.ndjson` exports
  - `module.html` / `module.js`: semantic constant viewer (`?m=<Module>#<Const>`)
  - `olean-bytes.html` / `olean-bytes.js`: byte-by-byte `.olean` / `.olean.server` / `.olean.private` inspector (`?m=<Module>`)
  - `ir-bytes.html` / `ir-bytes.js`: byte-by-byte `.ir` / `.ir.sig` + synchronized IR code inspector (`?m=<Module>`)
  - `ndjson.html` / `ndjson.js`: exported `.ndjson` declaration + record/byte-offset DAG inspector (`?f=<Export>`)
  - `common.css` / `common.js`: shared styles, virtualized hex/stream scroller, cross-viewer link router, base64 typed-array decoders
- Never generate per-module `.html` files. Viewer assets are copied once to `<outdir>/`, and data
  dumps under `<outdir>/data/` use compact interned / base64 `Uint32Array` payloads registered on
  `window.LTV_DATA[...]` and loaded via `<script>` so `file://` works directly without a server.
- Import external compiled libraries or artifacts from the CLI with `--lake <DIR>`, `-L` /
  `--lib-dir <DIR>`, and `--import-lib <SPEC>` (plus positional `.olean`, `.ir`, `.ndjson`, or
  module names) passed to `lean-tools view | olean | ir | ndjson` (use `--viewer-dir <DIR>` or
  `LEAN_TOOLS_VIEWER_DIR` to override viewer asset lookup).
- Nix flake build targets for downstream flake imports live in `flake.nix` and `nix/lean-tools.nix`:
  - `packages.<system>`: `default` (`lean-tools`), `lean-tools`, `lean-tools-cli`,
    `lean-tools-helpers`, `viewer-assets`, `samples`, `views`, `lean4export`, `nanoda`, `exports`,
    `exports-big`, `exports-mathlib`
  - `lib.<system>`: `mkViews` (builds a Nix derivation of static viewer HTML/data for external Lake
    packages/libraries) and `buildLakePackage` (pinned to Lean `4.35.0`)
  - `overlays.default`: adds `lean-tools`, `lean-tools-cli`, `lean-tools-helpers`,
    `lean-tools-viewer-assets`, `lean4export`, and `nanoda`
  - `apps.<system>`: `default` / `lean-tools` and `serve` (serves `packages.<system>.views` on
    `$PORT`, default `8000`)
  - `checks.<system>`: `lean-tools`, `clippy`, `samples-nanoda`, `views` (`nix flake check`).
