/* Notes how long a program ran and how much it needed. For bench/m4/bench.sh -p.
 *
 * Called as "stats PROGRAM ARGS...", it also watches the program itself, without the
 * programs that it starts. Called through a link with another name, such as clang++,
 * it runs the next program of that name in PATH. Each adds a line to $HEMOD_STATS:
 *   what, start and end (ms), processor time (ms) with everything it started, most
 *   memory of one process (KB), and with "stats": its own processor time and memory
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (double)t.tv_sec * 1e3 + (double)t.tv_nsec / 1e6;
}

/* The program's own processor time (ms) and most memory (KB) so far. */
static void look(pid_t pid, double *cpu, long *kb)
{
	char path[64], text[4096];
	unsigned long user, sys;
	FILE *f;

	snprintf(path, sizeof path, "/proc/%d/stat", pid);
	if ((f = fopen(path, "re"))) {
		size_t n = fread(text, 1, sizeof text - 1, f);
		text[n] = 0;
		char *p = strrchr(text, ')');
		if (p && sscanf(p + 2, "%*c %*d %*d %*d %*d %*d %*u %*u %*u %*u %*u %lu %lu", &user, &sys) == 2 && user + sys)
			*cpu = (double)(user + sys) * 1e3 / (double)sysconf(_SC_CLK_TCK);
		fclose(f);
	}
	snprintf(path, sizeof path, "/proc/%d/status", pid);
	if ((f = fopen(path, "re"))) {
		while (fgets(text, sizeof text, f))
			if (sscanf(text, "VmHWM: %ld", kb) == 1)
				break;
		fclose(f);
	}
}

/* What one of the planner's calls of Clang is for. */
static const char *kind(int argc, char **argv, const char *name)
{
	bool header = false, object = false;

	if (strncmp(name, "clang", 5) != 0)
		return name;
	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "-###"))
			return "arguments";
		if (!strcmp(argv[i], "-E") || !strcmp(argv[i], "-M"))
			return "headers";
		size_t n = strlen(argv[i]);
		header |= !strcmp(argv[i], "c++-header");
		object |= n > 10 && !strcmp(argv[i] + n - 10, ".empty.cpp");
	}
	return object ? "test" : header ? "pch" : "compile";
}

/* The next program of this name in PATH that isn't this one. */
static bool next(const char *name, char out[PATH_MAX])
{
	struct stat me, it;
	char *path = strdup(getenv("PATH") ? getenv("PATH") : ""), *save = NULL;

	if (!path || stat("/proc/self/exe", &me))
		return false;
	for (char *d = strtok_r(path, ":", &save); d; d = strtok_r(NULL, ":", &save))
		if (snprintf(out, PATH_MAX, "%s/%s", d, name) < PATH_MAX && !access(out, X_OK) && !stat(out, &it) && S_ISREG(it.st_mode) &&
		    !(it.st_dev == me.st_dev && it.st_ino == me.st_ino))
			return true;
	return false;
}

int main(int argc, char **argv)
{
	const char *slash = strrchr(argv[0], '/'), *name = slash ? slash + 1 : argv[0], *log = getenv("HEMOD_STATS");
	bool watch = !strcmp(name, "stats");
	char program[PATH_MAX], line[512];
	double start = now(), own = 0;
	long kb = 0;
	struct rusage r;
	int status, n, fd;

	if (watch) {
		if (argc < 2 || snprintf(program, sizeof program, "%s", argv[1]) >= (int)sizeof program)
			return 2;
		argv++, argc--;
	} else if (!next(name, program)) {
		fprintf(stderr, "stats: no other %s in PATH\n", name);
		return 127;
	}
	pid_t pid = fork();
	if (pid < 0)
		return 126;
	if (pid == 0) {
		execv(program, argv);
		perror(program);
		_exit(127);
	}
	if (watch)
		for (struct timespec t = { 0, 5000000 };;) {
			siginfo_t s = { 0 };
			if (waitid(P_PID, (id_t)pid, &s, WEXITED | WNOHANG | WNOWAIT) != 0)
				break;
			look(pid, &own, &kb); /* also once it has ended, for the processor time */
			if (s.si_pid)
				break;
			nanosleep(&t, NULL);
		}
	while (wait4(pid, &status, 0, &r) < 0)
		if (errno != EINTR)
			return 126;
	n = snprintf(line, sizeof line, "%s\t%.1f\t%.1f\t%.1f\t%ld\t%.0f\t%ld\n", watch ? "planner" : kind(argc, argv, name), start, now(),
		     (double)(r.ru_utime.tv_sec + r.ru_stime.tv_sec) * 1e3 + (double)(r.ru_utime.tv_usec + r.ru_stime.tv_usec) / 1e3, r.ru_maxrss, own, kb);
	if (log && (fd = open(log, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0644)) >= 0) {
		if (write(fd, line, (size_t)n) < 0)
			perror("stats");
		close(fd);
	}
	if (WIFSIGNALED(status)) {
		signal(WTERMSIG(status), SIG_DFL);
		raise(WTERMSIG(status));
	}
	return WEXITSTATUS(status);
}
