# Lean Tools

Static viewers and byte-by-byte binary inspectors for Lean `4.35.0` compiled artifacts (`.olean`, `.olean.server`, `.olean.private`, `.ir`, `.ir.sig`) and `lean4export` `.ndjson` exports, built in Lean 4 + dependency-free Rust with Nix-pinned tooling.

## Overview & Viewers

All viewers are generic static HTML/JS/CSS files copied once into the output directory (`build/views/` by default). Data is emitted separately under `data/` as compact interned / base64 `Uint32Array` JS payloads assigned to `window.LTV_DATA[...]` and loaded via `<script>` tags, so the entire site works directly over `file://` as well as HTTP without generating per-module HTML pages.

Cross-viewer navigation links constants, IR declarations, `.olean` heap objects, and `.ndjson` records across:

- **`index.html` / `index.js`**: Hub index across the operating Lean project, external `--lake` / `-L` / `--import-lib` libraries, core `Init` closure modules, and `.ndjson` exports.
- **`module.html` / `module.js`**: Semantic constant viewer (`?m=<Module>#<Const>`) with pretty-printed and raw signatures/values, dot-notation field spans, dependencies, axioms, and source locations.
- **`olean-bytes.html` / `olean-bytes.js`**: Byte-by-byte inspector (`?m=<Module>`) for classic `.olean` and Lean 4.35 multi-part `.olean` / `.olean.server` / `.olean.private` compacted regions.
- **`ir-bytes.html` / `ir-bytes.js`**: Byte-by-byte inspector (`?m=<Module>`) for `.ir` / `.ir.sig` files and embedded `.olean` IR regions, synchronized with formatted IR declarations.
- **`ndjson.html` / `ndjson.js`**: Virtualized inspector (`?f=<Export>`) for exported `.ndjson` declarations, records, byte offsets, and expression DAGs.
- **`common.css` / `common.js`**: Shared styling, virtualized hex/stream scrollers, cross-viewer routing, and base64 typed-array decoders.

---

## Quick Start & Pinned Nix Dev Shell

All required tools (`Lean 4.35.0`, `lake`, `lean4export`, `nanoda_bin`, `rustc`, `cargo`, `clippy`, `rustfmt`, `python3`, `git`, `make`) come from the flake's dev shell. Create and refresh the pinned profile once (and whenever `flake.nix` or `flake.lock` changes):

```sh
mkdir -p ~/.local/state/lean-tools
nix develop --profile ~/.local/state/lean-tools/devshell -c true
```

Run local commands inside that pinned profile (avoiding plain `nix develop` or unpinned host tools):

```sh
nix develop ~/.local/state/lean-tools/devshell -c <command>
```

---

## Local Build, Test & Viewer Commands

The `Makefile` wraps the Lean, Rust, Nanoda, and viewer generation steps:

```sh
# Build Lean helpers/samples (lake build) and Rust CLI (cargo build --release)
nix develop ~/.local/state/lean-tools/devshell -c make build

# Run full local test suite: build, cargo test, clippy (-D warnings),
# export-names + lean4export + nanoda_bin verification on Samples.Basic & Samples.ModIR
nix develop ~/.local/state/lean-tools/devshell -c timeout 300 make check

# Generate the static viewer site into build/views/ (with .ndjson exports)
nix develop ~/.local/state/lean-tools/devshell -c timeout 300 make views

# Customize output directory or pass extra CLI flags
nix develop ~/.local/state/lean-tools/devshell -c \
  make views OUT=build/custom EXTRA_ARGS="--no-core"

# Serve the viewer site locally over HTTP (PORT defaults to 8000)
nix develop ~/.local/state/lean-tools/devshell -c make serve
nix develop ~/.local/state/lean-tools/devshell -c make serve PORT=8080

# Remove .lake/, rust/target/, and build/
nix develop ~/.local/state/lean-tools/devshell -c make clean
```

You can also open `build/views/index.html` directly in your browser over `file://` without running an HTTP server.

To run the full Nix flake validation suite (builds `lean-tools`, `clippy`, `samples-nanoda`, `views`, and checks all flake outputs):

```sh
nix flake check --no-write-lock-file
```

Or serve the Nix-built sample views directly via `nix run`:

```sh
PORT=8000 nix run .#serve
```

---

## CLI Reference & External Library / File Inspection

Usage:

```text
lean-tools view   --out DIR [OPTIONS] [TARGETS...]
lean-tools olean  --out DIR [OPTIONS] <FILE.olean | MODULE>...
lean-tools ir     --out DIR [OPTIONS] <FILE.ir | MODULE>...
lean-tools ndjson --out DIR [OPTIONS] <FILE.ndjson>...
```

Options:

| Flag | Description |
| --- | --- |
| `--out DIR` | Output site directory (default: `build/views`) |
| `--viewer-dir DIR` | Override static viewer assets directory (also honors `LEAN_TOOLS_VIEWER_DIR`) |
| `--project-lake DIR` | Operating Lake project root (default: cwd if `lakefile.toml` / `lakefile.lean` exists) |
| `--no-project` | Do not auto-discover operating project modules |
| `--lake DIR` | Add external Lake project (`.lake/build/lib/lean`, `.lake/build/ir`, and `lakefile.toml` `srcDir` source maps) |
| `-L, --lib-dir DIR` | Add external compiled `.olean` / `.ir` library root directory |
| `--import-lib SPEC` | Import an external library or module prefix (e.g. `Runtime`, `Kernel.Fuel`) |
| `--core-roots R1,R2,...` | Core `Init` namespace roots for semantic closure (defaults to `Nat,List,Option,Bool,Eq`) |
| `--core-mods M1,M2,...` | Whole core modules for semantic closure (defaults to `Init.Prelude`) |
| `--no-core` | Skip core `Init` closure extraction |
| `--export-ndjson` | Also export queued modules via `lean4export` and generate `.ndjson` dumps |
| `--clean` | Remove existing `DIR/data` before building |

Environment variables recognized by the binary: `LEAN_TOOLS_VIEWER_DIR`, `LEAN_TOOLS_BIN_DIR`, `LEAN_SYSROOT`, and `LEAN_PATH` (compiled Nix `buildLakePackage` entries on `LEAN_PATH` automatically register `.ir` and `.lean` source maps).

Examples:

```sh
# Inspect external Lake libraries + a pre-exported .ndjson file alongside the operating project
./rust/target/release/lean-tools view --out build/views \
  --lake ../learn-lean/lean \
  --import-lib Runtime \
  --import-lib Kernel.Fuel \
  ../learn-lean/tests/fixtures/pass/08_bool.ndjson

# Run directly via Nix against an external Lake project without using the local repo's Samples
nix run .#default -- view --out /tmp/ext-views \
  --no-project --no-core \
  --lake ../learn-lean/lean \
  --import-lib Runtime \
  --export-ndjson

# Inspect individual .olean, .ir, or .ndjson files directly
./rust/target/release/lean-tools olean --out build/views path/to/Module.olean
./rust/target/release/lean-tools ir --out build/views path/to/Module.ir
./rust/target/release/lean-tools ndjson --out build/views path/to/export.ndjson
```

---

## Using `lean-tools` as a Nix Flake Dependency

Add `lean-tools` as a flake input:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    lean-tools.url = "github:drcarney66/lean-tools";
    # Optional if your flake already pins the same nixpkgs:
    # lean-tools.inputs.nixpkgs.follows = "nixpkgs";
  };
}
```

### Exposed Flake Outputs (`aarch64-darwin`, `aarch64-linux`, `x86_64-darwin`, `x86_64-linux`)

- **`packages.<system>`**:
  - `default` / `lean-tools`: Self-contained `lean-tools` CLI wrapped with `olean-extract`, `export-names`, `viewer-assets`, `lean4`, and `lean4export`.
  - `lean-tools-cli`: Unwrapped Rust CLI binary.
  - `lean-tools-helpers`: Lean helper executables (`olean-extract`, `export-names`).
  - `viewer-assets`: Static HTML/JS/CSS viewer directory under `share/lean-tools/viewer`.
  - `samples`: Built Lean `Samples` library derivation (`examples/`).
  - `views`: Pre-built sample viewer site generated with `mkViews`.
  - `lean4export`: Standalone wrapped `lean4export` (`lean4` `4.35.0`).
  - `nanoda`: Independent Rust kernel checker (`nanoda_bin`).
  - `exports`, `exports-big`, `exports-mathlib`: Pre-exported standard/Lean/Mathlib `.ndjson` store derivations.
- **`lib.<system>`**:
  - `buildLakePackage`: Nixpkgs Lake builder scoped to Lean `4.35.0`.
  - `mkViews`: Derivation builder generating a complete static viewer site inside the Nix store. Parameters:
    - `name ? "lean-views"`
    - `project ? null` (Lake derivation passed via `--project-lake`; uses `--no-project` when `null`)
    - `lakes ? [ ]` (additional Lake derivations passed via `--lake`)
    - `libDirs ? [ ]` (extra compiled library directories passed via `--lib-dir`)
    - `libraries ? [ ]` (Nix `buildLakePackage` derivations added to `nativeBuildInputs` / `LEAN_PATH`)
    - `importLibs ? [ ]` (passed via `--import-lib`)
    - `targets ? [ ]` (positional module names or `.olean` / `.ir` / `.ndjson` paths)
    - `exportNdjson ? true`
    - `noCore ? false`
    - `coreRoots ? null`
    - `coreMods ? null`
    - `extraArgs ? [ ]`
- **`overlays.default`**: Adds `lean-tools`, `lean-tools-cli`, `lean-tools-helpers`, `lean-tools-viewer-assets`, `lean4export`, and `nanoda` to `pkgs`.
- **`apps.<system>`**: `default` / `lean-tools` (runs the CLI) and `serve` (serves `packages.<system>.views` on `$PORT`, default `8000`).
- **`checks.<system>`**: `lean-tools`, `clippy`, `samples-nanoda`, `views`.

### Example: Downstream Flake Building Static Views for a Lean Package

```nix
{
  outputs = { self, nixpkgs, lean-tools, ... }:
    let
      system = "aarch64-darwin";
      pkgs = nixpkgs.legacyPackages.${system};
      ltLib = lean-tools.lib.${system};
      myLeanPkg = ltLib.buildLakePackage {
        pname = "my-lean-pkg";
        version = "0.1.0";
        src = ./.;
      };
    in
    {
      packages.${system} = {
        default = myLeanPkg;
        views = ltLib.mkViews {
          name = "my-lean-pkg-views";
          project = myLeanPkg;
          exportNdjson = true;
        };
      };
    };
}
```

---

## Repository Layout

- `examples/`: Sample Lean modules (`Samples.lean`, `Samples/Basic.lean`, `Samples/ModIR.lean`) built via `srcDir = "examples"`.
- `tools/`: Lean extraction utilities (`OleanExtract.lean`, `ExportNames.lean`) and Nanoda config (`nanoda.json`).
- `rust/`: Zero-dependency Rust CLI (`Cargo.toml`, `src/`) handling `.olean` / `.ir` byte parsing, `.ndjson` indexing, manifest generation, and orchestration.
- `viewer/`: Generic static HTML/JS/CSS viewer assets (`index`, `module`, `olean-bytes`, `ir-bytes`, `ndjson`, `common`).
- `nix/`: Nix derivations (`lean-tools.nix`, `lean4export.nix`, `nanoda.nix`, `exports.nix`).
- `flake.nix`, `flake.lock`, `lean-toolchain`: Nix flake targets and pinned Lean `4.35.0` environment.
- `lakefile.toml`, `lake-manifest.json`, `Makefile`, `AGENTS.md`: Lake project definition, build orchestration, and repository conventions.
