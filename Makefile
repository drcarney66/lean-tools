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
	./rust/target/release/lean-tools view --out build/check/views --export-ndjson --no-core --clean

clean:
	rm -rf .lake rust/target build
