# Needs Blood 0.0.26. Blood compiles through Clang, and warns that Clang before
# 23.1.8 has a vectorizer bug, so use Clang 22 if it is there.
BLOOD  ?= $(HOME)/.blood/bin/blood
PREFIX ?= /usr/local
OLD    := $(wildcard /usr/lib/llvm/22/bin/clang)
B      := build

$(B)/hemod-plan: package.blood $(wildcard src/*.blood) Makefile
	mkdir -p $(B)
	$(if $(OLD),BLOOD_CC=$(OLD)) $(BLOOD) build --release -o $@

check:
	$(BLOOD) check && $(BLOOD) test

install: $(B)/hemod-plan
	install -Dm755 $< $(DESTDIR)$(PREFIX)/bin/hemod-plan

clean:
	rm -rf $(B)

.PHONY: check install clean
