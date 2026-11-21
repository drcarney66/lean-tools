# lean4export: dumps a module's declarations, and everything they use, in the
# NDJSON format external kernels read. Bundled in Lean 4.35+ as `bin/leanexport`.
{
  lib,
  runCommand,
  makeWrapper,
  lean4,
}:

runCommand "lean4export-${lean4.version}"
  {
    nativeBuildInputs = [ makeWrapper ];
    meta = {
      description = "Export Lean 4 declarations for external type checkers";
      homepage = "https://github.com/leanprover/lean4export";
      license = lib.licenses.asl20;
      mainProgram = "lean4export";
    };
  }
  ''
    mkdir -p "$out/bin"
    makeWrapper "${lean4}/bin/leanexport" "$out/bin/lean4export" \
      --set-default LEAN_SYSROOT "${lean4}" \
      --suffix PATH : "${lib.makeBinPath [ lean4 ]}"
  ''
