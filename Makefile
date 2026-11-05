.PHONY: test test-all

# Uses cargo-nextest for process isolation (required — plain `cargo test` misreports
# isolation failures due to OnceCell global state pollution across tests).
test:
	cargo nextest run --manifest-path rust/Cargo.toml -p ghost_sovereign_core --lib

# Run all workspace tests with nextest
test-all:
	cargo nextest run --manifest-path rust/Cargo.toml --workspace