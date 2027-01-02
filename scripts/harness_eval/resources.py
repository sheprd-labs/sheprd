"""Bounded Linux /proc sampling for one newly launched ACP process tree.

Mark ready after startup, stream on first visible text and idle at each turn
end. Ready and idle are the latest marked resident PSS, stream is the largest
marked PSS. Peak, anonymous PSS and proportional swap are independent maxima
over all samples, in MiB. Swap is excluded from resident PSS. Rerun under
less memory pressure if swapped is true. Shared mappings depend on host load.

CPU and storage I/O are lifetime totals, including startup. Sample parents
before children and take the largest tree total because Linux folds waited
children into their parent's counters. Storage I/O excludes protocol traffic
and cache hits. Context switches sum voluntary and involuntary
counts across observed threads, retaining their work when they exit.

Background walks run 200 ms apart. Stream requests wake the worker.
Other marks and result() sample synchronously.
A walk exceeding 128 processes or 1024 threads is discarded. Brief spikes,
short-lived tasks and detached descendants can escape observation. Unavailable
metrics are null. Walks are non-atomic. Only the latest thread counters and
aggregate values are retained.
"""

import os
import sys
import threading
from pathlib import Path

_PROC = Path("/proc")
_INTERVAL = 0.2
_MAX_PROCESSES = 128
_MAX_THREADS = 1024
_SWITCH_KEYS = (b"voluntary_ctxt_switches", b"nonvoluntary_ctxt_switches")


def _stat(pid):
    # comm (field 2) may contain spaces, parentheses and non-UTF-8 bytes.
    fields = (_PROC / str(pid) / "stat").read_bytes().rsplit(b")", 1)[1].split()
    # Parent, birth, CPU (utime, stime, cutime, cstime), state. Fields 4, 22, 14..17, 3.
    return int(fields[1]), int(fields[19]), sum(map(int, fields[11:15])), fields[0]


def _fields(path, keys):
    try:
        values = {}
        for line in path.read_bytes().splitlines():
            key, _, value = line.partition(b":")
            if key in keys:
                values[key] = int(value.split()[0])
        return values
    except (OSError, ValueError, IndexError):
        return {}


def _add(a, b):
    return None if a is None or b is None else a + b


def _maximum(a, b):
    if a is None:
        return b
    return a if b is None else max(a, b)


def swap_status(previous, current):
    """Any swap disqualifies a trial. Zero requires complete observations."""
    if previous is True or current is True:
        return True
    if previous is None or current is None:
        return None
    return False


def _tree(pid, started):
    pending = [(pid, None)]
    seen = {pid}
    totals = dict(pss=0, anon=0, swap=0, swapped=False, ticks=0, read_bytes=0, write_bytes=0)
    switches = {}
    while pending:
        child, parent = pending.pop()
        ppid, birth, ticks, state = _stat(child)
        if (parent is None and birth != started) or (parent is not None and parent != ppid):
            return None

        root = _PROC / str(child)
        totals["ticks"] += ticks
        io = _fields(root / "io", (b"read_bytes", b"write_bytes"))
        for key in ("read_bytes", "write_bytes"):
            totals[key] = _add(totals[key], io.get(key.encode()))
        # Unreaped children still contribute counters but have no address space.
        if parent is None or state != b"Z":
            memory = _fields(root / "smaps_rollup", (b"Pss", b"Pss_Anon", b"SwapPss", b"Swap"))
            for key, field in (("pss", b"Pss"), ("anon", b"Pss_Anon"), ("swap", b"SwapPss")):
                totals[key] = _add(totals[key], memory.get(field))
            # A swapped shared page can contribute less than one KiB of SwapPss.
            swap = memory.get(b"Swap", memory.get(b"SwapPss"))
            if swap:
                totals["swapped"] = True
            elif swap is None and not totals["swapped"]:
                totals["swapped"] = None

        # Only the spawning thread lists a child. /proc/PID/status likewise
        # reports switches for the leader alone, unlike CPU and I/O.
        with os.scandir(root / "task") as tasks:
            for task in tasks:
                if len(switches) >= _MAX_THREADS:
                    return None
                thread = Path(task.path)
                with (thread / "children").open("rb") as source:
                    children = source.read(16 * _MAX_PROCESSES)
                if len(children) == 16 * _MAX_PROCESSES:
                    return None
                for descendant in map(int, children.split()):
                    if descendant in seen:
                        continue
                    if len(seen) >= _MAX_PROCESSES:
                        return None
                    seen.add(descendant)
                    pending.append((descendant, child))

                status = _fields(thread / "status", _SWITCH_KEYS)
                switches[(birth, task.name)] = _add(status.get(_SWITCH_KEYS[0]),
                                                    status.get(_SWITCH_KEYS[1]))
    return totals, switches


class Monitor:
    """Use with a freshly spawned PID. Call result() before tearing it down."""

    def __init__(self, pid: int):
        self._pid = pid
        self._started = None
        self._lock = threading.Lock()
        self._stop = threading.Event()
        self._wake = threading.Event()
        self._worker = None
        self._phases = dict(ready=None, stream=None, idle=None)
        self._high = {}
        self._previous = {}
        self._switches = None
        self._hz = None

    def __enter__(self):
        if sys.platform != "linux" or self._pid <= 0:
            return self
        try:
            self._hz = os.sysconf("SC_CLK_TCK")
            if self._hz <= 0:
                return self
            self._started = _stat(self._pid)[1]
        except (OSError, ValueError, IndexError):
            return self
        self._worker = threading.Thread(target=self._poll, daemon=True)
        self._worker.start()
        return self

    def __exit__(self, *exc):
        self._stop.set()
        self._wake.set()
        if self._worker is not None:
            self._worker.join()

    def request_stream(self):
        # Never wait on the sampler lock in the socket reader.
        self._wake.set()

    def _poll(self):
        while not self._stop.is_set():
            if self._wake.is_set():
                self._wake.clear()
                self.mark("stream")
            else:
                with self._lock:
                    self._sample()
            self._wake.wait(_INTERVAL)

    def _sample(self):
        if self._started is None:
            return None
        try:
            sample = _tree(self._pid, self._started)
        except (OSError, ValueError, IndexError):
            # A process or thread can disappear at any point in the walk.
            return None
        if sample is None:
            return None
        totals, switches = sample
        for key, value in totals.items():
            if key == "swapped":
                self._high[key] = swap_status(self._high.get(key, False), value)
            else:
                self._high[key] = _maximum(self._high.get(key), value)
        if switches and None not in switches.values():
            # Keep only one snapshot of thread counters, even on long runs.
            delta = sum(max(0, count - self._previous.get(tid, 0))
                        for tid, count in switches.items())
            self._switches = (self._switches or 0) + delta
            self._previous = switches
        return totals["pss"]

    def mark(self, phase: str):
        if phase not in self._phases:
            raise ValueError("Expected ready, stream or idle")
        with self._lock:
            pss = self._sample()
            if phase == "stream":
                pss = _maximum(self._phases[phase], pss)
            self._phases[phase] = pss

    def result(self) -> dict:
        def mib(kib):
            return None if kib is None else round(kib / 1024, 3)

        with self._lock:
            self._sample()
            ticks = self._high.get("ticks")
            swap = self._high.get("swap")
            return dict(
                peak_mib=mib(self._high.get("pss")),
                idle_mib=mib(self._phases["idle"]),
                ready_mib=mib(self._phases["ready"]),
                stream_mib=mib(self._phases["stream"]),
                anon_mib=mib(self._high.get("anon")),
                swap_mib=mib(swap),
                swapped=self._high.get("swapped"),
                cpu_ms=round(1000 * ticks / self._hz, 3) if ticks is not None else None,
                write_bytes=self._high.get("write_bytes"),
                read_bytes=self._high.get("read_bytes"),
                context_switches=self._switches,
            )
