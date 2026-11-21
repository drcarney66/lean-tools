# Nix build targets for lean-tools, its viewer assets, Lean helpers, samples, and mkViews.
{
  lib,
  pkgs,
  leanScope,
  lean4export,
  nanoda,
}:

let
  version = "0.1.0";
  lean4 = leanScope.lean4;

  viewer-assets =
    pkgs.runCommand "lean-tools-viewer-assets-${version}" { }
      ''
        mkdir -p "$out/share/lean-tools/viewer"
        cp -r ${../viewer}/. "$out/share/lean-tools/viewer/"
      '';

  lean-tools-cli = pkgs.rustPlatform.buildRustPackage {
    pname = "lean-tools-cli";
    inherit version;
    src = ../rust;
    cargoLock.lockFile = ../rust/Cargo.lock;
    doCheck = true;

    meta = {
      description = "Unified CLI for Lean 4 .olean, .ir, and .ndjson viewers";
      mainProgram = "lean-tools";
      license = lib.licenses.asl20;
    };
  };

  lean-tools-helpers = leanScope.buildLakePackage {
    pname = "lean-tools-helpers";
    inherit version;
    leanPackageName = "LeanTools";
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../lakefile.toml
        ../lean-toolchain
        ../tools
        ../examples
      ];
    };
    buildTargets = [
      "olean-extract"
      "export-names"
    ];
    isLibrary = false;
  };

  samples = leanScope.buildLakePackage {
    pname = "lean-tools-samples";
    inherit version;
    leanPackageName = "LeanTools";
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../lakefile.toml
        ../lean-toolchain
        ../examples
      ];
    };
    buildTargets = [ "Samples" ];
    isLibrary = true;
  };

  lean-tools =
    pkgs.runCommand "lean-tools-${version}"
      {
        nativeBuildInputs = [ pkgs.makeWrapper ];
        passthru = {
          inherit
            viewer-assets
            lean-tools-cli
            lean-tools-helpers
            lean4
            lean4export
            mkViews
            ;
        };
        meta = {
          description = "Lean 4 .olean, .ir, and .ndjson static viewers and binary inspectors";
          mainProgram = "lean-tools";
          platforms = lean4.meta.platforms;
          license = lib.licenses.asl20;
        };
      }
      ''
        mkdir -p "$out/bin" "$out/share/lean-tools"
        ln -s "${viewer-assets}/share/lean-tools/viewer" "$out/share/lean-tools/viewer"

        makeWrapper "${lean-tools-helpers}/bin/olean-extract" "$out/bin/olean-extract" \
          --set-default LEAN_SYSROOT "${lean4}" \
          --suffix PATH : "${lib.makeBinPath [ lean4 ]}"

        makeWrapper "${lean-tools-helpers}/bin/export-names" "$out/bin/export-names" \
          --set-default LEAN_SYSROOT "${lean4}" \
          --suffix PATH : "${lib.makeBinPath [ lean4 ]}"

        makeWrapper "${lean-tools-cli}/bin/lean-tools" "$out/bin/lean-tools" \
          --set-default LEAN_TOOLS_VIEWER_DIR "$out/share/lean-tools/viewer" \
          --set-default LEAN_TOOLS_BIN_DIR "$out/bin" \
          --set-default LEAN_SYSROOT "${lean4}" \
          --prefix PATH : "$out/bin" \
          --suffix PATH : "${
            lib.makeBinPath [
              lean4
              lean4export
            ]
          }"
      '';

  mkViews =
    {
      name ? "lean-views",
      project ? null,
      lakes ? [ ],
      libDirs ? [ ],
      libraries ? [ ],
      importLibs ? [ ],
      targets ? [ ],
      exportNdjson ? true,
      noCore ? false,
      coreRoots ? null,
      coreMods ? null,
      extraArgs ? [ ],
    }:
    let
      flagArgs =
        lib.optionals (project != null) [
          "--project-lake"
          "${project}"
        ]
        ++ lib.optionals (project == null) [ "--no-project" ]
        ++ lib.concatMap (l: [
          "--lake"
          "${l}"
        ]) lakes
        ++ lib.concatMap (d: [
          "--lib-dir"
          "${d}"
        ]) libDirs
        ++ lib.concatMap (m: [
          "--import-lib"
          m
        ]) importLibs
        ++ lib.optional exportNdjson "--export-ndjson"
        ++ lib.optional noCore "--no-core"
        ++ lib.optionals (coreRoots != null) [
          "--core-roots"
          (lib.concatStringsSep "," coreRoots)
        ]
        ++ lib.optionals (coreMods != null) [
          "--core-mods"
          (lib.concatStringsSep "," coreMods)
        ]
        ++ extraArgs
        ++ targets;
    in
    pkgs.runCommand name
      {
        nativeBuildInputs = [ lean-tools ] ++ libraries;
      }
      ''
        lean-tools view --out "$out" ${lib.escapeShellArgs flagArgs}
        test -f "$out/index.html"
        test -f "$out/data/manifest.js"
      '';

  views = mkViews {
    name = "lean-tools-views-${version}";
    project = samples;
  };

  clippyCheck = lean-tools-cli.overrideAttrs (old: {
    pname = "lean-tools-clippy";
    nativeBuildInputs = (old.nativeBuildInputs or [ ]) ++ [ pkgs.clippy ];
    buildPhase = ''
      runHook preBuild
      cargo clippy --offline --all-targets -- -D warnings
      runHook postBuild
    '';
    doCheck = false;
    installPhase = ''
      touch "$out"
    '';
  });

  samplesNanodaCheck =
    pkgs.runCommand "lean-tools-samples-nanoda"
      {
        nativeBuildInputs = [
          lean-tools
          lean4export
          nanoda
          samples
        ];
      }
      ''
        set -e
        for m in Samples.Basic Samples.ModIR; do
          export-names "$m" > "$m.names"
          lean4export "$m" -- $(cat "$m.names") > "$m.ndjson"
          nanoda_bin ${../tools/nanoda.json} < "$m.ndjson"
        done
        touch "$out"
      '';
in
{
  inherit
    viewer-assets
    lean-tools-cli
    lean-tools-helpers
    lean-tools
    samples
    mkViews
    views
    clippyCheck
    samplesNanodaCheck
    ;
}
