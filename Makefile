# Makefile for lean-tools. Run inside `nix develop`.

.PHONY: all build views serve check clean

OUT ?= build/views
PORT ?= 8000
EXTRA_ARGS ?=

all: views

build:
	lake build
	cargo build --release --manifest-path rust/Cargo.toml

views: build
	./rust/target/release/lean-tools view --out $(OUT) --export-ndjson $(EXTRA_ARGS)

serve: views
	python3 -m http.server -d $(OUT) $(PORT)

check: build
	cargo test --manifest-path rust/Cargo.toml
	cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
	@mkdir -p build/check
	@for m in Samples.Basic Samples.ModIR; do \
	  lake env lean --run tools/ExportNames.lean $$m > build/check/$$m.names || exit 1; \
	  set -f; lake env lean4export $$m -- $$(cat build/check/$$m.names) > build/check/$$m.ndjson || exit 1; \
	  nanoda_bin tools/nanoda.json < build/check/$$m.ndjson || exit 1; \
	done

clean:
	rm -rf .lake rust/target build
