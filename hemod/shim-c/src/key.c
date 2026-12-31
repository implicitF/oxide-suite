/* The key is the SHA-256 of these strings, each followed by a NUL byte:
 *   "hemod-key-1", the working directory, one entry per variable in ENV
 *   ("NAME=value", or "NAME" if unset), then every argument after the
 *   compiler's name, in order, except those in DROP and the source file.
 *
 * Only options listed here are accepted. A compile with any other option gets
 * no key. That costs only speed, while a wrong key can silently change the
 * program. Before adding an option, check that it can't make Clang read a file
 * or run in another mode. */
#include "key.h"
#include "sha256.h"

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Environment variables that change what Clang reads or produces. */
static const char *const ENV[] = {
	"CPATH", "CPLUS_INCLUDE_PATH", "CLANG_NO_DEFAULT_CONFIG", "HOME", "SOURCE_DATE_EPOCH", "HEMOD_REAL_CXX", NULL,
};

/* Options that only say where output goes. The value 1 means the next argument belongs to it.
 * Not -MMD: its list of what the compile read has no system headers. */
static const struct { const char *name; int values; } DROP[] = {
	{ "-c", 0 }, { "-MD", 0 }, { "-MP", 0 },
	{ "-o", 1 }, { "-MF", 1 }, { "-MT", 1 }, { "-MQ", 1 },
};

/* Accepted, with the value in the same argument or in the next one. */
static const char *const WITH_VALUE[] = { "-D", "-U", "-I", "-isystem", "-iquote", "-idirafter", NULL };

/* Accepted exactly as written. */
static const char *const EXACT[] = {
	"-pthread", "-pipe", "-pedantic", "-pedantic-errors", "-ansi", "-w", "-nostdinc", "-nostdinc++",
	"-Qunused-arguments", "-fno-rounding-math", "-fno-trapping-math", "-fno-cxx-modules", "-fno-check-new", "-fno-cxx-exceptions", "-O", "-O0", "-O1", "-O2", "-O3", "-O4", "-Os", "-Oz", "-Og", "-Ofast", "-g", "-g0", "-g1", "-g2", "-g3", "-gline-tables-only", "-gcolumn-info", NULL,
};

/* Accepted with anything after them. -W is handled separately because of -Wp. */
static const char *const PREFIX[] = {
	"-std=", "--std=", "-stdlib=", "--stdlib=", "--target=", "--sysroot=", "-ggdb", "-gdwarf", "-gz",
	"-march=", "-mtune=", "-mcpu=", "-mabi=", "-mfpu=", "-mfpmath=", "-mfloat-abi=", "-mcmodel=", "-mtls-dialect=",
	"-mbranch-protection=", "-mprefer-vector-width=", "-mstack-alignment=", NULL,
};

/* Machine options: -mNAME or -mno-NAME, starting with one of these. */
static const char *const MACHINE[] = {
	"16", "32", "64", "x32", "sse", "ssse3", "avx", "fma", "f16c", "bmi", "lzcnt", "popcnt", "movbe", "aes", "vaes",
	"pclmul", "vpclmulqdq", "sha", "gfni", "adx", "rdrnd", "rdseed", "rdpid", "fsgsbase", "xsave", "fxsr", "mmx",
	"clflushopt", "clwb", "clzero", "cx16", "sahf", "prfchw", "pku", "shstk", "wbnoinvd", "mwaitx", "tbm", "xop",
	"lwp", "crc32", "rtm", "hle", "sgx", "kl", "widekl", "waitpkg", "amx", "ptwrite", "serialize", "enqcmd", "movdir",
	"cldemote", "uintr", "tsxldtrk", "hreset", "cmpccxadd", "raoint", "prefetchi", "usermsr", "red-zone", "omit-leaf-frame-pointer", "stackrealign", "fentry", "retpoline",
	"indirect-branch", "outline-atomics", "neon", "altivec", "vsx", "thumb", "arm", "tls-direct-seg-refs", NULL,
};

/* -fNAME or -fno-NAME. A name ending in "=" takes any value. rounding-math and
 * trapping-math are left out: even with a PCH built from the same flags, Clang
 * loses them in some functions, and the program calculates differently. So is
 * sanitize=: other headers in the PCH change the order of its tables. */
static const char *const FEATURE[] = {
	"PIC", "pic", "PIE", "pie", "plt", "visibility=", "visibility-inlines-hidden", "direct-access-external-data",
	"semantic-interposition", "gnu-unique", "common", "ident", "tls-model=", "exceptions", "rtti", "operator-names",
	"char8_t", "permissive", "sized-deallocation", "aligned-allocation", "aligned-new", "threadsafe-statics", "unwind-tables",
	"asynchronous-unwind-tables", "strict-aliasing", "strict-overflow", "strict-enums", "strict-vtable-pointers",
	"wrapv", "delete-null-pointer-checks", "omit-frame-pointer", "optimize-sibling-calls", "function-sections",
	"data-sections", "merge-all-constants", "unroll-loops", "vectorize", "slp-vectorize", "tree-vectorize",
	"inline", "inline-functions", "builtin", "signed-char", "unsigned-char", "short-enums", "ms-extensions",
	"fast-math", "math-errno", "finite-math-only", "associative-math", "reciprocal-math", "signed-zeros",
	"unsafe-math-optimizations", "fp-contract=",
	"excess-precision=", "stack-protector", "stack-protector-strong", "stack-protector-all",
	"stack-clash-protection", "cf-protection", "cf-protection=", "trivial-auto-var-init=", "zero-call-used-regs=",
	"strict-flex-arrays=", "hardened", "lto", "lto=", "fat-lto-objects", "whole-program-vtables", "split-lto-unit",
	"openmp", "openmp=", "openmp-simd", "template-depth=",
	"template-backtrace-limit=", "constexpr-depth=", "constexpr-steps=", "bracket-depth=", "error-limit=",
	"color-diagnostics", "diagnostics-color", "diagnostics-color=", "ansi-escape-codes", "caret-diagnostics",
	"diagnostics-show-option", "message-length=", "macro-prefix-map=", "file-prefix-map=", "debug-prefix-map=",
	"debug-types-section", "standalone-debug", "limit-debug-info", "relaxed-template-template-args", NULL,
};

static bool is_in(const char *const list[], const char *s)
{
	for (; *list; list++)
		if (strcmp(*list, s) == 0)
			return true;
	return false;
}

static bool starts(const char *s, const char *prefix) { return strncmp(s, prefix, strlen(prefix)) == 0; }

static bool starts_with_any(const char *const list[], const char *s)
{
	for (; *list; list++)
		if (starts(s, *list))
			return true;
	return false;
}

static bool is_cxx_file(const char *s)
{
	static const char *const ext[] = { ".cpp", ".cc", ".cxx", ".cp", ".c++", ".C", ".CPP", ".CXX", ".C++", NULL };
	const char *slash = strrchr(s, '/'), *dot = strrchr(slash ? slash : s, '.');
	return dot && is_in(ext, dot);
}

/* -Wp,A,B passes A and B on. Only macros are accepted there. */
static bool only_macros(const char *list)
{
	for (; list; list = strchr(list + 1, ','))
		if ((!starts(list, ",-D") && !starts(list, ",-U")) || !list[3] || list[3] == ',')
			return false;
	return true;
}

/* Clang reads more options from FILE in @FILE, also where the @ starts an option's value. */
static bool names_option_file(const char *a)
{
	if (a[0] == '@' || strstr(a, "=@"))
		return true;
	for (const char *const *o = WITH_VALUE; *o; o++)
		if (starts(a, *o) && a[strlen(*o)] == '@')
			return true;
	return false;
}

static bool is_accepted(const char *a)
{
	const char *value = strchr(a, '=');
	if (value && strcmp(value, "=help") == 0 && a[1] == 'm')
		return false; /* prints a list and compiles nothing */
	if (is_in(EXACT, a) || starts_with_any(PREFIX, a) || starts_with_any(WITH_VALUE, a))
		return true;
	if (starts(a, "-Wp,"))
		return only_macros(a + 3);
	if (starts(a, "-W"))
		return true;
	if (starts(a, "-m"))
		return starts_with_any(MACHINE, a + (starts(a, "-mno-") ? 5 : 2));
	if (starts(a, "-f")) {
		a += starts(a, "-fno-") ? 5 : 2;
		for (const char *const *f = FEATURE; *f; f++) {
			size_t n = strlen(*f);
			if ((*f)[n - 1] == '=' ? starts(a, *f) : strcmp(a, *f) == 0)
				return true;
		}
	}
	return false;
}

static void add(struct sha256 *s, const char *str) { sha256_add(s, str, strlen(str) + 1); }

void hemod_key(int argc, char *const argv[], const char *cwd, struct hemod_key *out, const char **flags)
{
	const char *slash = argc > 0 ? strrchr(argv[0], '/') : NULL, *v;
	struct sha256 s;
	bool compiles = false, lists = false;
	int n = 0;

	*out = (struct hemod_key){ 0 };
	if (argc < 1 || strcmp(slash ? slash + 1 : argv[0], "hemocc++") != 0) {
		out->reason = "not called as hemocc++";
		return;
	}
	/* It can add any option, including ones refused below. */
	if ((v = getenv("CCC_OVERRIDE_OPTIONS")) && *v) {
		out->reason = "CCC_OVERRIDE_OPTIONS is set";
		return;
	}
	/* The planner doesn't look for headers there. */
	if (((v = getenv("CPATH")) && *v) || ((v = getenv("CPLUS_INCLUDE_PATH")) && *v)) {
		out->reason = "CPATH or CPLUS_INCLUDE_PATH is set";
		return;
	}
	for (int i = 1; i < argc; i++) {
		if (names_option_file(argv[i])) {
			out->reason = "reads options from a file";
			out->option = argv[i];
			return;
		}
	}
	sha256_init(&s);
	add(&s, "hemod-key-1");
	add(&s, cwd);
	for (const char *const *e = ENV; *e; e++) {
		v = getenv(*e);
		sha256_add(&s, *e, strlen(*e));
		if (v)
			sha256_add(&s, "=", 1);
		add(&s, v ? v : "");
	}

	for (int i = 1; i < argc; i++) {
		const char *a = argv[i];
		bool dropped = false;

		for (size_t d = 0; d < sizeof DROP / sizeof *DROP && !dropped; d++) {
			if (strcmp(a, DROP[d].name) == 0) {
				dropped = true;
				compiles |= d == 0;
				lists |= d == 1;
				i += DROP[d].values;
				if (strcmp(a, "-MF") == 0)
					out->deps = argv[i]; /* NULL if it is missing */
			}
		}
		if (i >= argc) {
			out->reason = "an option is missing its value";
			return;
		}
		if (dropped)
			continue;
		if (a[0] != '-') {
			if (out->source || !is_cxx_file(a)) {
				out->reason = out->source ? "more than one input file" : "not a C++ source file";
				return;
			}
			if (strpbrk(a, "\t\n")) { /* the index and hemod-key's output are lines with tabs */
				out->reason = "a tab or line break in the file name";
				return;
			}
			out->source = a;
			continue;
		}
		if (!is_accepted(a)) {
			out->reason = "has an option hemod doesn't know to be safe";
			out->option = a;
			return;
		}
		add(&s, a);
		if (flags)
			flags[n++] = a;
		if (is_in(WITH_VALUE, a)) {
			if (++i >= argc) {
				out->reason = "an option is missing its value";
				return;
			}
			add(&s, argv[i]);
			if (flags)
				flags[n++] = argv[i];
		}
	}
	if (!compiles || !out->source) {
		out->reason = "not a plain compile to an object file";
		return;
	}
	/* Without that list, no one could tell if it read what was compared. */
	if (!lists || !out->deps) {
		out->reason = "doesn't list what it reads, with -MD and -MF";
		return;
	}
	sha256_hex(&s, out->key);
	if (flags)
		flags[n] = NULL;
}
