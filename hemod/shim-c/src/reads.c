#define _GNU_SOURCE
#include "reads.h"
#include "sha256.h"

#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* In a file's contents. No source has this by itself. */
static const char MARK[] = "\0WORK";

/* The whole file with a NUL after it, or NULL. */
static char *load(const char *path, size_t *size, struct timespec *changed)
{
	struct stat st;
	int fd = open(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK); /* a pipe must not stop it */
	char *data = NULL;
	size_t have = 0;

	if (fd >= 0 && fstat(fd, &st) == 0 && S_ISREG(st.st_mode) && (data = malloc((size_t)st.st_size + 1))) {
		for (ssize_t n; have < (size_t)st.st_size && (n = read(fd, data + have, (size_t)st.st_size - have)) > 0;)
			have += (size_t)n;
		if (have != (size_t)st.st_size) {
			free(data);
			data = NULL;
		} else {
			data[have] = 0;
			*size = have;
			if (changed)
				*changed = st.st_ctim;
		}
	}
	if (fd >= 0)
		close(fd);
	return data;
}

/* Removes "." and "..", and slashes that say nothing. The path is absolute. */
static void normalize(char *path)
{
	char *to = path;
	for (const char *p = path; *p;) {
		size_t len;
		p += strspn(p, "/");
		len = strcspn(p, "/");
		if (len == 2 && p[0] == '.' && p[1] == '.') {
			while (to > path && *--to != '/')
				;
		} else if (len && !(len == 1 && p[0] == '.')) {
			*to++ = '/';
			memmove(to, p, len);
			to += len;
		}
		p += len;
	}
	if (to == path)
		*to++ = '/';
	*to = 0;
}

/* If LINK is a link to a directory, LINK/../FILE isn't the FILE next to LINK, which
 * normalize() makes of it. Ninja shortens names in the same way, so the record has the
 * wrong file too, and nobody has compared the right one. ".." at the start is fine,
 * because cwd has no links in it. */
static bool same_file(const char *cwd, const char *word, const char *normal)
{
	const char *rest = word;
	struct stat a, b;
	char *full;
	bool same;

	if (*word != '/')
		while (rest[0] == '.' && (rest[1] == '/' || (rest[1] == '.' && rest[2] == '/')))
			for (rest = strchr(rest, '/'); *rest == '/';)
				rest++;
	if (!strstr(rest, "/../"))
		return true;
	if (asprintf(&full, "%s%s%s", *word == '/' ? "" : cwd, *word == '/' ? "" : "/", word) < 0)
		return false;
	same = stat(full, &a) == 0 && stat(normal, &b) == 0 && a.st_dev == b.st_dev && a.st_ino == b.st_ino;
	free(full);
	return same;
}

bool hemod_add(struct hemod_files *f, const char *cwd, const char *path)
{
	char *full;
	if (f->n == f->room) {
		char **more = realloc(f->path, (f->room = f->room * 2 + 256) * sizeof *more);
		if (!more)
			return false;
		f->path = more;
	}
	if (asprintf(&full, "%s%s%s", *path == '/' ? "" : cwd, *path == '/' ? "" : "/", path) < 0)
		return false;
	normalize(full);
	f->path[f->n++] = full;
	return true;
}

/* A list is "TARGET: FILE FILE", with a backslash before each line break in it. More
 * rules can follow, from -MP, but only the first one has files. */
bool hemod_add_list(struct hemod_files *f, const char *cwd, const char *list)
{
	size_t size;
	char *text = load(list, &size, NULL), *p = text, *to, *word;
	bool files = false, ok = text != NULL && strlen(text) == size, end = false;

	while (ok && !end) {
		for (to = word = p; *p && *p != ' ' && *p != '\n';) {
			if (p[0] == '\\' && p[1] == '\n')
				break;
			if ((p[0] == '\\' && (p[1] == ' ' || p[1] == '#')) || (p[0] == '$' && p[1] == '$'))
				p++;
			*to++ = *p++;
		}
		end = *p == 0 || *p == '\n';
		p += *p == '\\' ? 2 : 1;
		*to = 0;
		if (to == word)
			continue;
		if (files)
			ok = hemod_add(f, cwd, word) && same_file(cwd, word, f->path[f->n - 1]);
		else
			files = to[-1] == ':';
	}
	free(text);
	return ok && files;
}

void hemod_free(struct hemod_files *f)
{
	for (size_t i = 0; i < f->n; i++)
		free(f->path[i]);
	free(f->path);
	*f = (struct hemod_files){ 0 };
}

static int by_text(const void *a, const void *b) { return strcmp(*(char *const *)a, *(char *const *)b); }

/* What is left of path inside dir, starting with a slash, or NULL. */
static const char *inside(const char *path, const char *dir)
{
	size_t n = strlen(dir);
	return strncmp(path, dir, n) == 0 && path[n] == '/' ? path + n : NULL;
}

/* A file's checksum, with the work directory in it replaced. One name of that can be
 * the end of the other, so the longer one is tried first. */
static bool sum_file(const char *path, const struct hemod_work *w, char sum[65], struct timespec *changed)
{
	size_t size, given = strlen(w->given), real = strlen(w->real);
	char *data = load(path, &size, changed), *from = data, *at = data;
	const char *name[2] = { given > real ? w->given : w->real, given > real ? w->real : w->given };
	const size_t len[2] = { given > real ? given : real, given > real ? real : given };
	struct sha256 s;

	if (!data)
		return false;
	sha256_init(&s);
	while ((at = memchr(at, '/', size - (size_t)(at - data)))) {
		size_t left = size - (size_t)(at - data);
		int which = left >= len[0] && memcmp(at, name[0], len[0]) == 0 ? 0 : left >= len[1] && memcmp(at, name[1], len[1]) == 0 ? 1 : 2;
		if (which == 2) {
			at++;
			continue;
		}
		sha256_add(&s, from, (size_t)(at - from));
		sha256_add(&s, MARK, sizeof MARK);
		from = at += len[which];
	}
	sha256_add(&s, from, size - (size_t)(from - data));
	sha256_hex(&s, sum);
	free(data);
	return true;
}

char *hemod_reads(const struct hemod_files *read, struct hemod_files *pch, const struct hemod_work *w, char sum[65], const char **failed)
{
	char **line = calloc(read->n + 1, sizeof *line), *all = NULL, file[65], now[PATH_MAX];
	size_t n = 0, size = 0;
	bool ok = line != NULL;
	struct sha256 s;
	struct timespec changed;

	if (failed)
		*failed = NULL;
	if (pch->n)
		qsort(pch->path, pch->n, sizeof *pch->path, by_text);
	for (size_t i = 0; ok && i < read->n; i++) {
		const char *path = read->path[i], *rest = inside(path, w->given);
		if (pch->n && bsearch(&path, pch->path, pch->n, sizeof *pch->path, by_text))
			continue;
		if (!rest)
			rest = inside(path, w->real);
		if (!rest) {
			ok = asprintf(&line[n], "- %s\n", path) >= 0;
		} else {
			ok = snprintf(now, sizeof now, "%s%s", w->now ? w->now : path, w->now ? rest : "") < (int)sizeof now && sum_file(now, w, file, &changed);
			if (!ok && failed)
				*failed = path;
			if (ok && w->start)
				ok = changed.tv_sec < w->start->tv_sec || (changed.tv_sec == w->start->tv_sec && changed.tv_nsec < w->start->tv_nsec);
			ok = ok && asprintf(&line[n], "%s WORK%s\n", file, rest) >= 0;
		}
		if (ok)
			size += strlen(line[n++]);
	}
	if (ok && (all = malloc(size + 1))) {
		char *to = all;
		if (n)
			qsort(line, n, sizeof *line, by_text);
		for (size_t i = 0; i < n; i++)
			if (i == 0 || strcmp(line[i], line[i - 1]) != 0)
				to = stpcpy(to, line[i]);
		*to = 0;
		sha256_init(&s);
		sha256_add(&s, all, (size_t)(to - all));
		sha256_hex(&s, sum);
	}
	for (size_t i = 0; i < n; i++)
		free(line[i]);
	free(line);
	return all;
}
