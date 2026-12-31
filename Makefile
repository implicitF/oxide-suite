# Needs Rust 1.90 or newer, and nothing else: there are no dependencies to download.
CARGO ?= cargo
B     := build

all:
	$(CARGO) build --release --offline --quiet
	mkdir -p $(B)
	cp --remove-destination target/release/lockjaw target/release/alloy target/release/alloycc target/release/liballoy_steady.so $(B)/
	ln -sf alloycc $(B)/alloycc++

check:
	$(CARGO) test --offline --quiet

.PHONY: all check
