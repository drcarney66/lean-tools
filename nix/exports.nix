# Whole-library exports, built into the Nix store: every declaration of a
# module and of everything it imports, as lean4export writes them (NDJSON, the
# format kernel/ and nanoda read). `Std` includes `Init`.
#
# The result is a directory with one `<name>.ndjson` for each of `exports`:
# a name, the module it is of (the name itself unless said) and any flags for
# lean4export. Each is its own derivation, so adding one builds only that one.
# They are large (Init 0.32 GB, Std 0.53 GB, Lean 0.7 GB) and take a minute or
# two each to write.
#
# flake.nix builds two: the ones the dev shell names in LEAN_EXPORTS, and the
# giant ones, built when `make big` or tools/timings.sh asks for them.
#
# The modules must be ones `lean4` can find: its own library here. For a
# library outside it (Mathlib), add its package to `libraries`, and the
# setup hook of nixpkgs' buildLakePackage puts its .olean files on LEAN_PATH.
{
  lib,
  runCommand,
  linkFarm,
  lean4,
  lean4export,
  name ? "lean-exports",
  exports ? {
    "Init.Prelude" = { };
    Init = { };
    Std = { };
  },
  libraries ? [ ],
}:

let
  exportOf =
    file:
    {
      module ? file,
      flags ? [ ],
    }:
    runCommand "lean-export-${file}-${lean4.version}.ndjson"
      {
        nativeBuildInputs = [
          lean4
          lean4export
        ]
        ++ libraries;
      }
      ''
        lean4export ${lib.escapeShellArgs ([ module ] ++ flags)} > $out
        test -s $out
      '';
  files = lib.mapAttrs exportOf exports;
in
(linkFarm "${name}-${lean4.version}" (
  lib.mapAttrsToList (file: path: {
    name = "${file}.ndjson";
    inherit path;
  }) files
)).overrideAttrs
  (old: {
    passthru = (old.passthru or { }) // {
      inherit files lean4;
      # Where this Lean finds the libraries' .olean files: what `leanchecker`
      # needs to replay the same modules.
      leanPath = runCommand "lean-path-${name}" { nativeBuildInputs = [ lean4 ] ++ libraries; } ''
        echo -n "$LEAN_PATH" > $out
      '';
    };
  })
