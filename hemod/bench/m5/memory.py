#!/usr/bin/env python3
"""Watches the memory of its own control group until SIGTERM. For bench/m4/bench.sh.

Prints the most that all programs and the files in /dev/shm needed at once (MB), and
how long everything had to wait for memory (ms). The disk cache isn't in it, because
the kernel can drop that at any time. What went to swap is.
"""
import signal, sys, time

group = "/sys/fs/cgroup" + open("/proc/self/cgroup").read().strip().split(":", 2)[2]


def needed():
    stat = dict(line.split() for line in open(f"{group}/memory.stat"))
    return int(stat["anon"]) + int(stat["shmem"]) + int(open(f"{group}/memory.swap.current").read())


def waited():
    full = next(line for line in open(f"{group}/memory.pressure") if line.startswith("full"))
    return int(full.rsplit("total=", 1)[1])


most, before = needed(), waited()


def end(*_):
    print(max(most, needed()) // 1_000_000, (waited() - before) // 1000)
    sys.exit(0)


signal.signal(signal.SIGTERM, end)
while True:
    most = max(most, needed())
    time.sleep(0.1)
