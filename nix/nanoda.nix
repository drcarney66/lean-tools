# nanoda: an independent Lean 4 kernel in Rust that rechecks lean4export output.
# Pinned to a commit; bump `rev` and both hashes together.
{
  lib,
  rustPlatform,
  fetchFromGitHub,
}:

rustPlatform.buildRustPackage {
  pname = "nanoda";
  version = "0.4.31-unstable-2026-10-29";

  src = fetchFromGitHub {
    owner = "ammkrn";
    repo = "nanoda_lib";
    rev = "8de7e0c4ed3052745a7f8725164efd9e76d84c56";
    hash = "sha256-Wr4oXQHuTA7euSkhfbej+1zV8ERI6xJmkkCrzJvpRNc=";
  };

  cargoHash = "sha256-/rz4fb/ns/PDl4y218fZubXcmf7bijlCFZIAnhqdoTY=";

  # the test suite type checks large exports; `make check` is the test here
  doCheck = false;

  meta = {
    description = "Independent type checker for Lean 4 exports";
    homepage = "https://github.com/ammkrn/nanoda_lib";
    license = lib.licenses.asl20;
    mainProgram = "nanoda_bin";
  };
}
