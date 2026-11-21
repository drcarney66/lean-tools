{
  description = "Lean Tools: viewers and binary inspectors for .olean, .ir, and .ndjson";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs, ... }:
    let
      leanVersion = "4.35.0";

      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-darwin"
        "x86_64-linux"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f (
            import nixpkgs {
              inherit system;
              config.allowUnfreePredicate = pkg: nixpkgs.lib.getName pkg == "vscode";
            }
          )
        );
      leanSet = pkgs: pkgs.leanPackages.overrideScope (_: _: { inherit (pkgs) lean4; });
      checkTools =
        pkgs:
        let
          lean4export = (leanSet pkgs).callPackage ./nix/lean4export.nix { };
        in
        {
          inherit lean4export;
          nanoda = pkgs.callPackage ./nix/nanoda.nix { };
          exports = pkgs.callPackage ./nix/exports.nix {
            inherit (leanSet pkgs) lean4;
            inherit lean4export;
          };
          exports-big = pkgs.callPackage ./nix/exports.nix {
            inherit (leanSet pkgs) lean4;
            inherit lean4export;
            name = "lean-exports-big";
            exports = {
              Lean = { };
              Lake = { };
              "Std.unsafe" = {
                module = "Std";
                flags = [ "--export-unsafe" ];
              };
            };
          };
          exports-mathlib = pkgs.callPackage ./nix/exports.nix {
            inherit (pkgs.leanPackages) lean4;
            inherit lean4export;
            name = "lean-exports-mathlib";
            exports = {
              Mathlib = { };
              Batteries = { };
              Aesop = { };
              Qq = { };
              Plausible = { };
              ProofWidgets = { };
            };
            libraries = [ pkgs.leanPackages.mathlib ];
          };
        };
      mkSuite =
        pkgs:
        let
          tools = checkTools pkgs;
          lt = import ./nix/lean-tools.nix {
            inherit (pkgs) lib;
            inherit pkgs;
            leanScope = leanSet pkgs;
            inherit (tools) lean4export nanoda;
          };
        in
        {
          inherit tools lt;
        };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          inherit (mkSuite pkgs) tools lt;
        in
        {
          default = lt.lean-tools;
          inherit (lt)
            lean-tools
            lean-tools-cli
            lean-tools-helpers
            viewer-assets
            samples
            views
            ;
          inherit (tools)
            lean4export
            nanoda
            exports
            exports-big
            exports-mathlib
            ;
        }
      );

      lib = forAllSystems (
        pkgs:
        let
          inherit (mkSuite pkgs) lt;
        in
        {
          inherit (lt) mkViews;
          inherit (leanSet pkgs) buildLakePackage;
        }
      );

      apps = forAllSystems (
        pkgs:
        let
          inherit (mkSuite pkgs) lt;
          serveApp = pkgs.writeShellApplication {
            name = "lean-tools-serve";
            runtimeInputs = [ pkgs.python3 ];
            text = ''
              port="''${PORT:-8000}"
              exec python3 -m http.server -d ${lt.views} "$port"
            '';
          };
        in
        {
          default = {
            type = "app";
            program = "${lt.lean-tools}/bin/lean-tools";
            meta.description = "Lean Tools CLI for semantic, .olean, .ir, and .ndjson viewers";
          };
          lean-tools = {
            type = "app";
            program = "${lt.lean-tools}/bin/lean-tools";
            meta.description = "Lean Tools CLI for semantic, .olean, .ir, and .ndjson viewers";
          };
          serve = {
            type = "app";
            program = "${serveApp}/bin/lean-tools-serve";
            meta.description = "Serve the built Lean Tools sample viewer site over HTTP";
          };
        }
      );

      checks = forAllSystems (
        pkgs:
        let
          lib = pkgs.lib;
          lean = (leanSet pkgs).lean4;
          inherit (mkSuite pkgs) lt;
        in
        assert lib.assertMsg (lean.version == leanVersion)
          "lean pin drifted: flake.nix wants ${leanVersion}, locked nixpkgs provides ${lean.version}";
        assert lib.assertMsg (
          lib.trim (builtins.readFile ./lean-toolchain) == "leanprover/lean4:v${leanVersion}"
        ) "lean-toolchain does not name Lean ${leanVersion}";
        {
          inherit (lt) lean-tools views;
          clippy = lt.clippyCheck;
          samples-nanoda = lt.samplesNanodaCheck;
        }
      );

      overlays.default =
        final: _prev:
        let
          scope = leanSet final;
          lean4export = scope.callPackage ./nix/lean4export.nix { };
          nanoda = final.callPackage ./nix/nanoda.nix { };
          lt = import ./nix/lean-tools.nix {
            inherit (final) lib;
            pkgs = final;
            leanScope = scope;
            inherit lean4export nanoda;
          };
        in
        {
          inherit (lt) lean-tools lean-tools-cli lean-tools-helpers;
          lean-tools-viewer-assets = lt.viewer-assets;
          inherit lean4export nanoda;
        };

      devShells = forAllSystems (
        pkgs:
        let
          lib = pkgs.lib;
          lean = (leanSet pkgs).lean4;
          inherit (mkSuite pkgs) tools;
          vscode = pkgs.vscode-with-extensions.override {
            vscodeExtensions = with pkgs.vscode-extensions; [
              leanprover.lean4
              tamasfe.even-better-toml
              rust-lang.rust-analyzer
            ];
          };
        in
        {
          default =
            assert lib.assertMsg (lean.version == leanVersion)
              "lean pin drifted: flake.nix wants ${leanVersion}, locked nixpkgs provides ${lean.version}";
            assert lib.assertMsg (
              lib.trim (builtins.readFile ./lean-toolchain) == "leanprover/lean4:v${leanVersion}"
            ) "lean-toolchain does not name Lean ${leanVersion}";
            pkgs.mkShell {
              RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
              LEAN_EXPORTS = "${tools.exports}";
              packages = [
                lean
                pkgs.gnumake
                pkgs.pandoc
                pkgs.python3
                pkgs.git
                tools.lean4export
                tools.nanoda
                pkgs.cargo
                pkgs.rustc
                pkgs.rustfmt
                pkgs.clippy
                pkgs.rust-analyzer
              ]
              ++ lib.optional (lib.meta.availableOn pkgs.stdenv.hostPlatform pkgs.vscode) vscode;
            };
        }
      );
    };
}
