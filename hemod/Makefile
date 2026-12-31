# Builds and installs everything. See "Try it on your system" in README.md.
PREFIX ?= /usr/local
SHARE  := $(DESTDIR)$(PREFIX)/share/hemod
export PREFIX DESTDIR

all:
	$(MAKE) -C rust

install: all
	$(MAKE) -C rust install
	install -Dm644 portage/bashrc $(SHARE)/bashrc
	install -Dm644 portage/env/hemod.conf $(SHARE)/hemod.conf
	install -Dm644 portage/hemod.allow $(SHARE)/hemod.allow
	cd verified && for f in */*.txt; do install -Dm644 "$$f" "$(SHARE)/verified/$$f" || exit 1; done

uninstall:
	rm -f $(addprefix $(DESTDIR)$(PREFIX)/bin/,hemocc hemocc++ hemod-key hemod-plan)
	rm -rf $(SHARE)

.PHONY: all install uninstall
