/* hemod-key [--flags] [-C DIR] -- hemocc++ ARGS...
 * hemod-key --batch < COMPILES
 * hemod-key --reads GIVEN REAL NOW < LISTS
 *
 * Prints "KEY<TAB>SOURCE" for a compile that may use a PCH, and "-<TAB>REASON"
 * for any other. This is how the planner gets keys, so it can't disagree with
 * the wrapper. Exits with 0, or with 2 if it couldn't answer at all.
 *
 * --flags prints the arguments that are part of the key instead, each followed
 * by a NUL byte. These are the ones to build the PCH with.
 * --batch reads many compiles, each as DIR, the number of arguments, and the
 * arguments starting with hemocc++, all followed by a NUL byte. It prints one
 * line for each, in the same order.
 * --reads is for writing a record. It gets what each compile read: its DIR, Clang's
 * list for its PCH, the number of files, and the files, all followed by a NUL byte. It
 * prints the checksum that hemocc++ compares, and then the lines it is made of. See
 * reads.h for these and the three directories. */
#define _GNU_SOURCE
#include "key.h"
#include "reads.h"

#include <limits.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int usage(void)
{
	fprintf(stderr, "usage: hemod-key [--flags] [-C DIR] -- hemocc++ ARGS...\n       hemod-key --batch < COMPILES\n       hemod-key --reads GIVEN REAL NOW < LISTS\n");
	return 2;
}

static bool enter(const char *dir, char cwd[PATH_MAX])
{
	if ((dir && chdir(dir)) || !getcwd(cwd, PATH_MAX)) {
		perror(dir ? dir : "getcwd");
		return false;
	}
	return true;
}

static void print(const struct hemod_key *k)
{
	if (!k->reason) {
		printf("%s\t%s\n", k->key, k->source);
		return;
	}
	printf("-\t%s", k->reason);
	if (k->option) {
		printf(": ");
		for (const char *c = k->option; *c; c++)
			putchar((unsigned char)*c < ' ' ? '?' : *c); /* always one line */
	}
	putchar('\n');
}

/* All of stdin, which has to end with a NUL byte if there is anything. */
static char *input(char **end)
{
	size_t size = 0, room = 1 << 20;
	char *data = malloc(room);

	for (size_t n; data && (n = fread(data + size, 1, room - size, stdin)) > 0;) {
		size += n;
		if (size == room)
			data = realloc(data, room *= 2);
	}
	if (!data || ferror(stdin) || (size && data[size - 1])) {
		fprintf(stderr, "hemod-key: can't read the list of compiles\n");
		return NULL;
	}
	*end = data + size;
	return data;
}

static int reads(const struct hemod_work *w)
{
	char *end, *data = input(&end);

	if (!data)
		return 2;
	for (char *p = data; p < end;) {
		struct hemod_files read = { 0 }, in_pch = { 0 };
		char *dir = p, *list = dir + strlen(dir) + 1, *count = list < end ? list + strlen(list) + 1 : end, *rest = NULL, sum[65];
		long n = count < end ? strtol(count, &rest, 10) : -1;
		const char *failed = NULL;
		bool ok = n >= 0 && rest != count && !*rest && *dir == '/';

		if (ok)
			p = count + strlen(count) + 1;
		for (; ok && n > 0; n--, p += strlen(p) + 1)
			ok = p < end && hemod_add(&read, dir, p);
		if (!ok) {
			fprintf(stderr, "hemod-key: the list of compiles is damaged\n");
			return 2;
		}
		char *lines = hemod_add_list(&in_pch, dir, list) ? hemod_reads(&read, &in_pch, w, sum, &failed) : NULL;
		if (!lines) {
			fprintf(stderr, "hemod-key: can't read %s\n", failed ? failed : list);
			return 2;
		}
		printf("%s\n%s", sum, lines);
		free(lines);
		hemod_free(&read);
		hemod_free(&in_pch);
	}
	free(data);
	return 0;
}

static int batch(void)
{
	char *end, *data = input(&end), cwd[PATH_MAX];

	if (!data)
		return 2;
	for (char *p = data; p < end;) {
		char *dir = p, *count = dir + strlen(dir) + 1, *rest;
		long argc = count < end ? strtol(count, &rest, 10) : 0;
		if (argc < 1 || argc > INT_MAX - 1 || *rest) {
			fprintf(stderr, "hemod-key: the list of compiles is damaged\n");
			return 2;
		}
		char **argv = calloc((size_t)argc + 1, sizeof *argv);
		p = count + strlen(count) + 1;
		for (long i = 0; argv && i < argc; i++, p += strlen(p) + 1) {
			if (p >= end) {
				fprintf(stderr, "hemod-key: the list of compiles is cut short\n");
				return 2;
			}
			argv[i] = p;
		}
		struct hemod_key k;
		if (!argv || !enter(dir, cwd))
			return 2;
		hemod_key((int)argc, argv, cwd, &k, NULL);
		print(&k);
		free(argv);
	}
	free(data);
	return 0;
}

int main(int argc, char **argv)
{
	struct hemod_key k;
	char cwd[PATH_MAX];
	const char *dir = NULL;
	const char **flags = NULL;
	int i = 1, result = 0;

	if (argc == 2 && strcmp(argv[1], "--batch") == 0) {
		result = batch();
	} else if (argc == 5 && strcmp(argv[1], "--reads") == 0) {
		result = reads(&(struct hemod_work){ argv[2], argv[3], argv[4], NULL });
	} else {
		bool want_flags = i < argc && strcmp(argv[i], "--flags") == 0;
		i += want_flags;
		if (i + 1 < argc && strcmp(argv[i], "-C") == 0) {
			dir = argv[i + 1];
			i += 2;
		}
		if (i + 1 >= argc || strcmp(argv[i], "--") != 0)
			return usage();
		i++;
		if (!enter(dir, cwd) || (want_flags && !(flags = calloc((size_t)(argc - i) + 1, sizeof *flags))))
			return 2;
		hemod_key(argc - i, argv + i, cwd, &k, flags);
		if (!want_flags) {
			print(&k);
		} else if (k.reason) {
			fprintf(stderr, "hemod-key: %s\n", k.reason);
			result = 2;
		} else {
			for (const char **f = flags; *f; f++)
				fwrite(*f, 1, strlen(*f) + 1, stdout);
		}
		free(flags);
	}
	return fflush(stdout) || ferror(stdout) ? 2 : result;
}
