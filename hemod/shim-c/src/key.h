/* The one definition of which compiles may use a PCH and which may share one.
 * The wrapper and the planner must both use this code, never a copy of it. */
#ifndef HEMOD_KEY_H
#define HEMOD_KEY_H

struct hemod_key {
	const char *source; /* the one source file, as written in the command */
	const char *reason; /* why this compile can't use a PCH, or NULL if it can */
	const char *option; /* the option that caused it, or NULL */
	const char *deps;   /* where the compile lists the files that it read */
	char key[65];       /* SHA-256 in hex; only set if reason is NULL */
};

/* argv[0] must be hemocc++, with or without a path; cwd is the compile's real
 * working directory. If flags isn't NULL, it has room for argc entries and gets
 * the arguments that are part of the key, in order, ending with a NULL. A PCH
 * for this key must be built with exactly these. */
void hemod_key(int argc, char *const argv[], const char *cwd, struct hemod_key *out, const char **flags);
#endif
