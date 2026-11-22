.PHONY: run build test check

run:
	cd desktop && cargo run --locked

build:
	./desktop/bundle.sh

test:
	cd desktop && cargo test --locked

check:
	cd desktop && cargo fmt --check
	cd desktop && cargo clippy --locked --all-targets -- -D warnings
