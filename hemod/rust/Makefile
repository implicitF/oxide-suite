# Needs Rust 1.90 or newer, and nothing else: there are no dependencies to download.
CARGO  ?= cargo
PREFIX ?= /usr/local
B      := build
ALL    := $(B)/hemocc $(B)/hemocc++ $(B)/hemod-key $(B)/hemod-plan

all: $(ALL)

# Cargo builds all of them at once. The copies are what everything else uses, so that a
# computer without Rust can still use what was built elsewhere.
$(B)/.built: Cargo.toml Cargo.lock $(shell find src -name '*.rs') Makefile
	$(CARGO) build --release --offline --locked --quiet --target-dir target
	mkdir -p $(B)
	cp --remove-destination target/release/hemocc target/release/hemod-key target/release/hemod-plan $(B)/
	ln -sf hemocc $(B)/hemocc++ # one program; it looks at the name it was called by
	touch $@

$(ALL): $(B)/.built

check:
	$(CARGO) test --offline --locked --quiet --target-dir target

install: all
	install -Dm755 $(B)/hemocc $(DESTDIR)$(PREFIX)/bin/hemocc
	ln -sf hemocc $(DESTDIR)$(PREFIX)/bin/hemocc++
	install -Dm755 $(B)/hemod-key $(DESTDIR)$(PREFIX)/bin/hemod-key
	install -Dm755 $(B)/hemod-plan $(DESTDIR)$(PREFIX)/bin/hemod-plan

clean:
	rm -rf $(B) target

.PHONY: all check install clean
