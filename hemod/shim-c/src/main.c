/* hemocc / hemocc++: run the real compiler with exactly the arguments given.
 *
 * If HEMOD_DIR has an index that lists this compile, hemocc++ adds the PCH that
 * was built for its key. If the compile then fails, it runs again without the
 * PCH, so a problem with a PCH can never break a build. The same if it read
 * anything else than when the package was compared.
 *
 * The real compiler comes from HEMOD_REAL_CC or HEMOD_REAL_CXX, by default
 * "clang" or "clang++". A plain name is looked up in PATH, which is how
 * Portage puts ccache in front of the compiler, so ccache keeps working. Only
 * compiles with a PCH go past it. */
#define _GNU_SOURCE
#include "key.h"
#include "reads.h"

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static bool is_program(const char *path)
{
	struct stat st;
	return stat(path, &st) == 0 && S_ISREG(st.st_mode) && access(path, X_OK) == 0;
}

/* True if path is this program, under any name. Running it would loop forever. */
static bool is_self(const char *path)
{
	struct stat self, st;
	return stat("/proc/self/exe", &self) == 0 && stat(path, &st) == 0 &&
	       self.st_dev == st.st_dev && self.st_ino == st.st_ino;
}

/* Like the shell's lookup, but skips this program and empty PATH entries. */
static bool find_in_path(const char *name, char out[PATH_MAX])
{
	const char *p = getenv("PATH");
	while (p && *p) {
		size_t len = strcspn(p, ":");
		int n = len ? snprintf(out, PATH_MAX, "%.*s/%s", (int)len, p, name) : -1;
		if (n > 0 && n < PATH_MAX && is_program(out) && !is_self(out))
			return true;
		p += len;
		p += *p == ':';
	}
	return false;
}

/* What the index says about this compile. */
struct entry {
	char given[PATH_MAX], real[PATH_MAX]; /* the work directory */
	char reads[65];                       /* see reads.h, or "-" if the planner had no record */
	char pch[PATH_MAX];
};

/* Copies the text from *p up to the character end, and moves *p after it. */
static bool take(const char **p, const char *last, char end, char *out, size_t room)
{
	const char *stop = memchr(*p, end, (size_t)(last - *p));
	size_t n = stop ? (size_t)(stop - *p) : 0;
	if (n == 0 || n >= room)
		return false;
	memcpy(out, *p, n);
	out[n] = 0;
	*p = stop + 1;
	return true;
}

/* The index has two header lines, "hemod-index-2" and "work<TAB>GIVEN<TAB>REAL", and
 * then "KEY<TAB>SOURCE<TAB>READS" lines. It is complete from the moment it exists, and
 * never changes. It only goes away, see note_change. */
static bool in_index(const char *path, const struct hemod_key *k, struct entry *e)
{
	static const char header[] = "hemod-index-2\nwork\t";
	char line[PATH_MAX + 80];
	struct stat st;
	bool found = false;
	int n = snprintf(line, sizeof line, "\n%s\t%s\t", k->key, k->source);
	int fd = open(path, O_RDONLY | O_CLOEXEC);

	if (fd < 0)
		return false;
	if (n > 0 && n < (int)sizeof line && fstat(fd, &st) == 0 && st.st_size > 0) {
		size_t size = (size_t)st.st_size;
		const char *text = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0), *p, *at;
		if (text != MAP_FAILED && size >= sizeof header - 1 && memcmp(text, header, sizeof header - 1) == 0) {
			p = text + sizeof header - 1;
			if (take(&p, text + size, '\t', e->given, sizeof e->given) && take(&p, text + size, '\n', e->real, sizeof e->real) &&
			    (at = memmem(p - 1, size - (size_t)(p - 1 - text), line, (size_t)n))) {
				at += n;
				found = take(&at, text + size, '\n', e->reads, sizeof e->reads);
			}
		}
	}
	close(fd);
	return found;
}

/* The planner runs next to the first build steps and holds a lock on
 * "planning". Wait for it, so which compiles use a PCH doesn't depend on timing.
 * The kernel frees the lock however the planner ends. The alarm is only there so
 * that nothing can hold up a build for good. */
#define LONGEST_WAIT 120 /* seconds */

static void stop_waiting(int sig)
{
	(void)sig;
}

static void wait_for_plan(const char *dir)
{
	char path[PATH_MAX];
	const char *longest = getenv("HEMOD_LONGEST_WAIT"); /* for the tests */
	int fd;

	if (snprintf(path, sizeof path, "%s/planning", dir) >= (int)sizeof path ||
	    (fd = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)) < 0)
		return;
	if (flock(fd, LOCK_SH | LOCK_NB) != 0) {
		struct sigaction wake = { .sa_handler = stop_waiting }, before; /* no SA_RESTART */
		sigaction(SIGALRM, &wake, &before);
		alarm(longest ? (unsigned)atoi(longest) : LONGEST_WAIT);
		if (flock(fd, LOCK_SH) != 0)
			fprintf(stderr, "hemocc++: hemod-plan takes too long, going on without a PCH\n");
		alarm(0);
		sigaction(SIGALRM, &before, NULL);
	}
	close(fd);
}

/* Can the list of what this compile reads be read again afterwards? */
static bool keeps_list(const char *path)
{
	struct stat st;
	return strcmp(path, "-") != 0 && (stat(path, &st) != 0 || S_ISREG(st.st_mode));
}

/* Finds the PCH for this compile, if there is one. */
static bool find_pch(int argc, char **argv, const char *dir, const char *cwd, struct hemod_key *k, struct entry *e)
{
	char index[PATH_MAX];

	if (snprintf(index, sizeof index, "%s/index", dir) >= (int)sizeof index)
		return false;
	hemod_key(argc, argv, cwd, k, NULL);
	if (k->reason || !keeps_list(k->deps))
		return false;
	wait_for_plan(dir);
	return in_index(index, k, e) && snprintf(e->pch, sizeof e->pch, "%s/%s.pch", dir, k->key) < (int)sizeof e->pch;
}

/* One line per failed PCH compile, for the build's summary. */
static void note_failure(const char *dir, const char *source, int errors)
{
	char path[PATH_MAX], text[4096] = "", line[PATH_MAX + 600];
	ssize_t got = pread(errors, text, sizeof text - 1, 0);
	const char *error = got > 0 ? strstr(text, "error: ") : NULL;
	int fd, n = snprintf(line, sizeof line, "%s\t%.*s\n", source, error ? (int)strcspn(error, "\n") % 500 : 0, error ? error : "");

	if (n <= 0 || n >= (int)sizeof line || snprintf(path, sizeof path, "%s/failed", dir) >= (int)sizeof path)
		return;
	if ((fd = open(path, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0600)) >= 0) {
		if (write(fd, line, (size_t)n) < 0)
			perror("hemocc++: note_failure");
		close(fd);
	}
}

/* The compile read something else than when the package was compared. Its result may
 * still be right, but nobody has checked that. The rest of the build probably has the
 * same difference, so remove the index, and no other compile starts with a PCH. The
 * first one leaves what it read in "changed", for the build's summary. */
static void note_change(const char *dir, const char *source, const char *lines)
{
	char path[PATH_MAX];
	int fd;

	if (snprintf(path, sizeof path, "%s/changed", dir) < (int)sizeof path &&
	    (fd = open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600)) >= 0) {
		if (dprintf(fd, "%s\n%s", source, lines ? lines : "") < 0)
			perror("hemocc++: note_change");
		close(fd);
	}
	if (snprintf(path, sizeof path, "%s/index", dir) < (int)sizeof path)
		unlink(path);
}

/* Did this compile read the same files, with the same contents, as the one that was
 * compared? Clang's own list has every file, also one that only __has_include found,
 * or that a build step made without telling Ninja. Another file in the PCH is the
 * planner's business: it has compared Clang's list for that before.
 * If a file changed during the compile, nobody can say what the compile read. That has
 * nothing to do with the record, so other compiles can still use their PCH. */
static bool read_the_same(const struct entry *e, const struct hemod_key *k, const char *cwd, const char *dir, const struct timespec *start)
{
	const struct hemod_work work = { e->given, e->real, NULL, start };
	struct hemod_files read = { 0 }, in_pch = { 0 };
	char list[PATH_MAX], sum[65] = "", *lines = NULL;
	const char *failed = "";
	bool same;

	if (strcmp(e->reads, "-") == 0)
		return true; /* hemod's own tests can plan without a record */
	if (snprintf(list, sizeof list, "%s.d", e->pch) < (int)sizeof list && hemod_add_list(&in_pch, cwd, list) && hemod_add_list(&read, cwd, k->deps))
		lines = hemod_reads(&read, &in_pch, &work, sum, &failed);
	same = lines && strcmp(sum, e->reads) == 0;
	if (!same && (lines || failed))
		note_change(dir, k->source, lines);
	free(lines);
	hemod_free(&read);
	hemod_free(&in_pch);
	return same;
}

static bool later(struct timespec a, struct timespec b)
{
	return a.tv_sec != b.tv_sec ? a.tv_sec > b.tv_sec : a.tv_nsec > b.tv_nsec;
}

/* The earliest time that the kernel gives to a file that changes from now on, later than
 * that of any file that was finished before. Otherwise a header made just before the
 * compile would look as if it had changed during it. Most files get the time of a clock
 * that only moves on every few milliseconds, and is always a little behind. But since
 * Linux 6.13, one that somebody looked at since its last change gets the exact time. So
 * this waits until the slow clock has passed what the exact one shows at first. */
static struct timespec next_tick(void)
{
	struct timespec first, now, exact;

	clock_gettime(CLOCK_REALTIME, &first);
	for (;; nanosleep(&(struct timespec){ .tv_nsec = 100000 }, NULL)) {
		clock_gettime(CLOCK_REALTIME_COARSE, &now);
		clock_gettime(CLOCK_REALTIME, &exact);
		/* If somebody sets the clock back, don't wait until it gets there again. */
		if (later(now, first) || later(first, exact))
			return now;
	}
}

/* Runs the compile with the PCH. Returns only if it has to be done again without it. */
static void compile_with_pch(const char *real, int argc, char **argv, const char *dir, const char *cwd, const struct hemod_key *k, struct entry *e)
{
	char **with = calloc((size_t)argc + 3, sizeof *with), buf[65536];
	int errors = memfd_create("hemocc-errors", MFD_CLOEXEC), status;
	struct timespec start;
	pid_t pid;

	if (!with || errors < 0)
		return;
	memcpy(with, argv, (size_t)argc * sizeof *with);
	with[argc] = (char *)"-include-pch";
	with[argc + 1] = e->pch;
	start = next_tick();
	if ((pid = fork()) < 0)
		return;
	if (pid == 0) {
		/* A PCH differs in a few bytes each time it is built, so ccache could
		 * never reuse the result and would only fill up. All other compiles,
		 * also the repeat without the PCH, keep using it. */
		setenv("CCACHE_DISABLE", "1", 1);
		unsetenv("CCACHE_NODISABLE"); /* would win over CCACHE_DISABLE */
		setenv("CCACHE_PREFIX", "", 1); /* it would still run that, and distcc can't use a PCH */
		if (dup2(errors, STDERR_FILENO) >= 0)
			execv(real, with);
		_exit(127);
	}
	while (waitpid(pid, &status, 0) < 0)
		if (errno != EINTR)
			return;
	if (WIFEXITED(status) && WEXITSTATUS(status) != 0) {
		/* The second run prints the same errors if they aren't about the PCH. */
		note_failure(dir, k->source, errors);
		return;
	}
	if (WIFEXITED(status) && !read_the_same(e, k, cwd, dir, &start))
		return;
	lseek(errors, 0, SEEK_SET);
	for (ssize_t n; (n = read(errors, buf, sizeof buf)) > 0;)
		for (ssize_t done = 0, w; done < n; done += w)
			if ((w = write(STDERR_FILENO, buf + done, (size_t)(n - done))) <= 0)
				break;
	if (WIFSIGNALED(status)) { /* end the same way, for example when out of memory */
		signal(WTERMSIG(status), SIG_DFL);
		raise(WTERMSIG(status));
	}
	exit(WIFEXITED(status) ? 0 : 1);
}

int main(int argc, char **argv)
{
	const char *slash = argc > 0 ? strrchr(argv[0], '/') : NULL;
	const char *me = slash ? slash + 1 : argc > 0 ? argv[0] : "hemocc";
	bool cxx = strcmp(me, "hemocc++") == 0;
	const char *var = cxx ? "HEMOD_REAL_CXX" : "HEMOD_REAL_CC";
	const char *real = getenv(var);
	const char *dir = getenv("HEMOD_DIR");
	char found[PATH_MAX], cwd[PATH_MAX];
	struct hemod_key k;
	struct entry e;

	if (!cxx && strcmp(me, "hemocc") != 0) {
		fprintf(stderr, "hemocc: called as \"%s\", but it only works as hemocc or hemocc++\n", me);
		return 1;
	}
	if (!real || !*real)
		real = cxx ? "clang++" : "clang";

	if (strchr(real, '/')) {
		if (!is_program(real)) {
			fprintf(stderr, "%s: %s is set to %s, which isn't a program\n", me, var, real);
			return 1;
		}
		if (is_self(real)) {
			fprintf(stderr, "%s: %s points back to %s itself\n", me, var, me);
			return 1;
		}
		if (snprintf(found, sizeof found, "%s", real) >= (int)sizeof found) {
			fprintf(stderr, "%s: %s is too long\n", me, var);
			return 1;
		}
	} else if (!find_in_path(real, found)) {
		fprintf(stderr, "%s: can't find the real compiler \"%s\" in PATH; set %s\n", me, real, var);
		return 1;
	}

	bool hit = cxx && dir && *dir && getcwd(cwd, sizeof cwd) && find_pch(argc, argv, dir, cwd, &k, &e);
	/* Same argv[0] as a shell would pass: clang and ccache both read it. */
	argv[0] = (char *)real;
	if (hit)
		compile_with_pch(found, argc, argv, dir, cwd, &k, &e);
	execv(found, argv);
	fprintf(stderr, "%s: can't run %s: %s\n", me, found, strerror(errno));
	return 1;
}
