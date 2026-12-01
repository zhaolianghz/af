.PHONY: run dev build release-macos test check fmt

run:
	npm run tauri dev

dev:
	npm run tauri dev

build:
	bash scripts/package-macos.sh local

release-macos:
	bash scripts/package-macos.sh release

test:
	cargo test --manifest-path src-tauri/Cargo.toml --locked
	npm test

check:
	cargo fmt --manifest-path src-tauri/Cargo.toml --check
	cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets -- -D warnings
	npm run build

fmt:
	cargo fmt --manifest-path src-tauri/Cargo.toml
