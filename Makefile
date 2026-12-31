# Needs Rust 1.90 or newer, and nothing else: there are no dependencies to download.
CARGO ?= cargo
B     := build
PREFIX ?= /usr/local
SHARE  = $(DESTDIR)$(PREFIX)/share/oxide

all:
	$(CARGO) build --release --offline --quiet
	mkdir -p $(B)
	cp --remove-destination target/release/lockjaw target/release/alloy target/release/alloycc target/release/liballoy_steady.so $(B)/
	ln -sf alloycc $(B)/alloycc++

check:
	$(CARGO) test --offline --quiet

# Not alloy_steady: only `alloy learn` needs it, and that runs from here.
install: all
	install -Dm755 $(B)/lockjaw $(DESTDIR)$(PREFIX)/bin/lockjaw
	install -Dm755 $(B)/alloy $(DESTDIR)$(PREFIX)/bin/alloy
	install -Dm755 $(B)/alloycc $(DESTDIR)$(PREFIX)/bin/alloycc
	ln -sf alloycc $(DESTDIR)$(PREFIX)/bin/alloycc++
	for f in bashrc lockjaw.bashrc alloy.bashrc; do install -Dm644 portage/$$f $(SHARE)/$$f || exit 1; done

uninstall:
	rm -f $(addprefix $(DESTDIR)$(PREFIX)/bin/,lockjaw alloy alloycc alloycc++)
	rm -rf $(SHARE)

.PHONY: all check install uninstall
