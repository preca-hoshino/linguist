#!/usr/bin/env python3
"""Run isolated-process Rust runtime microbenchmarks and retain raw observations."""

from __future__ import annotations

import argparse
import ctypes
import json
import os
import pathlib
import platform
import statistics
import subprocess
import sys
import time
from collections.abc import Sequence


def child_cpu_snapshot_ns() -> int | None:
    """Return cumulative child CPU time on POSIX; Windows is measured from process handles."""
    if os.name == "nt":
        return None
    import resource

    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return int((usage.ru_utime + usage.ru_stime) * 1_000_000_000)


def process_cpu_time_ns(process: subprocess.Popen[str], before_ns: int | None) -> int | None:
    """Read one child's user+kernel CPU time without measuring unrelated process wall time."""
    if os.name == "nt":
        from ctypes import wintypes

        class FileTime(ctypes.Structure):
            _fields_ = [("low", wintypes.DWORD), ("high", wintypes.DWORD)]

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.GetProcessTimes.argtypes = [
            wintypes.HANDLE,
            ctypes.POINTER(FileTime),
            ctypes.POINTER(FileTime),
            ctypes.POINTER(FileTime),
            ctypes.POINTER(FileTime),
        ]
        kernel32.GetProcessTimes.restype = wintypes.BOOL
        creation, exit_time, kernel_time, user_time = FileTime(), FileTime(), FileTime(), FileTime()
        ok = kernel32.GetProcessTimes(
            wintypes.HANDLE(process._handle),
            ctypes.byref(creation),
            ctypes.byref(exit_time),
            ctypes.byref(kernel_time),
            ctypes.byref(user_time),
        )
        if not ok:
            return None

        def ticks(file_time: FileTime) -> int:
            return (file_time.high << 32) | file_time.low

        return (ticks(kernel_time) + ticks(user_time)) * 100

    after_ns = child_cpu_snapshot_ns()
    return after_ns - before_ns if after_ns is not None and before_ns is not None else None


def percentile(values: Sequence[int], percent: int) -> int:
    ordered = sorted(values)
    if not ordered:
        raise ValueError("percentile requires at least one sample")
    index = min(len(ordered) - 1, (len(ordered) * percent + 99) // 100 - 1)
    return ordered[index]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=pathlib.Path, help="built runtime-baseline executable")
    parser.add_argument("--runs", type=int, default=5, help="independent processes per context size (minimum: 5)")
    parser.add_argument("--iterations", type=int, default=250, help="measured hook calls in each process and context size")
    parser.add_argument("--output", required=True, type=pathlib.Path, help="JSON report destination")
    args = parser.parse_args()

    if args.runs < 5:
        parser.error("--runs must be at least 5")
    if args.iterations < 1:
        parser.error("--iterations must be at least 1")

    binary = args.binary.resolve(strict=True)
    raw_runs: list[dict[str, object]] = []
    for index in range(args.runs):
        started = time.perf_counter_ns()
        cpu_before = child_cpu_snapshot_ns()
        process = subprocess.Popen(
            [str(binary), str(args.iterations)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            env={**os.environ, "RUST_LOG": "off"},
        )
        try:
            stdout, stderr = process.communicate(timeout=180)
        except subprocess.TimeoutExpired:
            process.kill()
            stdout, stderr = process.communicate()
            print(f"run {index + 1} exceeded the 180-second process timeout: {stderr[-4000:]}", file=sys.stderr)
            return 1
        process_wall_ns = time.perf_counter_ns() - started
        process_cpu_ns = process_cpu_time_ns(process, cpu_before)
        if process.returncode != 0:
            print(f"run {index + 1} failed (exit {process.returncode}): {stderr[-4000:]}", file=sys.stderr)
            return process.returncode or 1
        try:
            observation = json.loads(stdout.strip().splitlines()[-1])
        except (json.JSONDecodeError, IndexError) as error:
            print(f"run {index + 1} did not emit JSON: {error}", file=sys.stderr)
            return 1
        if observation.get("schemaVersion") != 1:
            print(f"run {index + 1} has an unknown schema version", file=sys.stderr)
            return 1
        counts = [observation.get("warm", {}).get(name, {}).get("successfulCalls") for name in ("smallContext", "largeContext")]
        if counts != [args.iterations, args.iterations]:
            print(f"run {index + 1} reported unsuccessful or missing hook calls: {counts}", file=sys.stderr)
            return 1
        counters = observation.get("runtimeCounters", {})
        if counters.get("lifecycleErrors") != 0:
            print(f"run {index + 1} had lifecycle hook errors", file=sys.stderr)
            return 1
        if counters.get("lifecycleCalls") != 1 + 8 + (2 * args.iterations):
            print(f"run {index + 1} lifecycle call counter does not match successful phases", file=sys.stderr)
            return 1
        for key in ("p50Ns", "p95Ns", "p99Ns"):
            if any(key not in observation["warm"][case] for case in ("smallContext", "largeContext")):
                print(f"run {index + 1} is missing warm percentile {key}", file=sys.stderr)
                return 1
        rss = observation.get("rssBytes", {}).get("afterVmWarmup")
        if not isinstance(rss, int) or rss <= 0:
            print(f"run {index + 1} has no valid after-warmup RSS sample", file=sys.stderr)
            return 1
        observation["runIndex"] = index + 1
        observation["processWallNs"] = process_wall_ns
        observation["processCpuNs"] = process_cpu_ns
        raw_runs.append(observation)
        print(
            f"run {index + 1}/{args.runs}: "
            f"small p95={observation['warm']['smallContext']['p95Ns']} ns, "
            f"large p95={observation['warm']['largeContext']['p95Ns']} ns, "
            f"RSS after warm-up={observation['rssBytes']['afterVmWarmup']} bytes"
        )

    case_names = ("smallContext", "largeContext")
    summary: dict[str, object] = {}
    for case_name in case_names:
        observations = [run["warm"][case_name] for run in raw_runs]
        p95 = [int(observation["p95Ns"]) for observation in observations]
        p50 = [int(observation["p50Ns"]) for observation in observations]
        rss = [int(run["rssBytes"]["afterVmWarmup"]) for run in raw_runs]
        summary[case_name] = {
            "runCount": len(observations),
            "successfulCallsPerProcess": args.iterations,
            "medianProcessP50Ns": int(statistics.median(p50)),
            "medianProcessP95Ns": int(statistics.median(p95)),
            "medianWarmupRssBytes": int(statistics.median(rss)),
            "maxWarmupRssBytes": max(rss),
            "processP95Ns": p95,
            "warmupRssBytes": rss,
        }

    process_cpu = [int(run["processCpuNs"]) for run in raw_runs if run["processCpuNs"] is not None]
    successful_hook_calls = 1 + 8 + (2 * args.iterations)
    report = {
        "schemaVersion": 1,
        "benchmark": "boa-lifecycle-onResponse",
        "machine": {"os": platform.platform(), "python": platform.python_version(), "architecture": platform.machine()},
        "binary": str(binary),
        "runsPerCase": len(raw_runs),
        "iterationsPerCasePerRun": args.iterations,
        "processCpuSummary": {
            "runCount": len(process_cpu),
            "wholeProcessCpuNsMedian": int(statistics.median(process_cpu)) if process_cpu else None,
            "wholeProcessCpuNsPerSuccessfulHookEquivalentMedian": int(statistics.median(process_cpu) / successful_hook_calls) if process_cpu else None,
            "successfulHookCallsPerProcess": successful_hook_calls,
            "note": "Whole process CPU spans initialization plus both context cases; it is not attributed separately to either case.",
        },
        "summary": summary,
        "runs": raw_runs,
        "limitations": [
            "Synthetic synchronous onResponse hook only; no gateway/upstream/database throughput claim.",
            "RSS is sampled at process phase boundaries; it is not a process high-water mark or PSS.",
            "Cold compilation and first-call latency are present in each raw run but excluded from warm summaries.",
            "Run baseline and candidate builds on the same machine with identical compiler, binary profile, and system load.",
        ],
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {len(raw_runs)} isolated runs to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
