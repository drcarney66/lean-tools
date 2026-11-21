{
  description = "Lean Tools: viewers and binary inspectors for .olean, .ir, and .ndjson";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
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
    in
    {
      packages = forAllSystems checkTools;

      devShells = forAllSystems (
        pkgs:
        let
          lib = pkgs.lib;
          lean = (leanSet pkgs).lean4;
          tools = checkTools pkgs;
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
