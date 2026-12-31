CFLAGS   ?= -O2 -pipe
CFLAGS   += -std=c11 -Wall -Wextra -Wshadow -Wconversion
PREFIX   ?= /usr/local
B        := build

all: $(B)/hemocc $(B)/hemocc++ $(B)/hemod-key

$(B)/hemocc: $(B)/main.o $(B)/key.o $(B)/reads.o $(B)/sha256.o
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $^

# One program; it looks at the name it was called by.
$(B)/hemocc++: $(B)/hemocc
	ln -sf hemocc $@

$(B)/hemod-key: $(B)/hemod-key.o $(B)/key.o $(B)/reads.o $(B)/sha256.o
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $^

$(B)/%.o: src/%.c $(wildcard src/*.h) Makefile | $(B)
	$(CC) $(CPPFLAGS) $(CFLAGS) -c -o $@ $<

$(B):
	mkdir -p $@

install: all
	install -Dm755 $(B)/hemocc $(DESTDIR)$(PREFIX)/bin/hemocc
	ln -sf hemocc $(DESTDIR)$(PREFIX)/bin/hemocc++
	install -Dm755 $(B)/hemod-key $(DESTDIR)$(PREFIX)/bin/hemod-key

clean:
	rm -rf $(B)

.PHONY: all install clean
