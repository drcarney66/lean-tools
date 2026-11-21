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
        "x86_64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      leanSet = pkgs: pkgs.leanPackages.overrideScope (_: _: { inherit (pkgs) lean4; });
      mkSuite =
        pkgs:
        import ./nix/lean-tools.nix {
          inherit (pkgs) lib;
          inherit pkgs;
          leanScope = leanSet pkgs;
        };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          lt = mkSuite pkgs;
        in
        {
          default = lt.lean-tools;
          inherit (lt)
            lean-tools
            samples
            views
            ;
        }
      );

      lib = forAllSystems (
        pkgs:
        let
          lt = mkSuite pkgs;
        in
        {
          inherit (lt) mkViews;
          inherit (leanSet pkgs) buildLakePackage;
        }
      );

      apps = forAllSystems (
        pkgs:
        let
          lt = mkSuite pkgs;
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
          lt = mkSuite pkgs;
        in
        assert lib.assertMsg (lean.version == leanVersion)
          "lean pin drifted: flake.nix wants ${leanVersion}, locked nixpkgs provides ${lean.version}";
        assert lib.assertMsg (
          lib.trim (builtins.readFile ./lean-toolchain) == "leanprover/lean4:v${leanVersion}"
        ) "lean-toolchain does not name Lean ${leanVersion}";
        {
          inherit (lt) lean-tools views;
          clippy = lt.clippyCheck;
        }
      );

      overlays.default =
        final: _prev:
        let
          lt = mkSuite final;
        in
        {
          inherit (lt) lean-tools;
        };

      devShells = forAllSystems (
        pkgs:
        let
          lib = pkgs.lib;
          lean = (leanSet pkgs).lean4;
        in
        assert lib.assertMsg (lean.version == leanVersion)
          "lean pin drifted: flake.nix wants ${leanVersion}, locked nixpkgs provides ${lean.version}";
        assert lib.assertMsg (
          lib.trim (builtins.readFile ./lean-toolchain) == "leanprover/lean4:v${leanVersion}"
        ) "lean-toolchain does not name Lean ${leanVersion}";
        {
          default = pkgs.mkShell {
            packages = [
              lean
              pkgs.cargo
              pkgs.rustc
              pkgs.rustfmt
              pkgs.clippy
              pkgs.gnumake
              pkgs.python3
              pkgs.git
            ];
          };
        }
      );
    };
}
