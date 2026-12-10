#!/usr/bin/env python3
"""Compare two release gateways on a loopback workload with real slow billing I/O."""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import http.client
import json
import os
import pathlib
import platform
import re
import secrets
import shutil
import socket
import statistics
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from run import percentile, process_cpu_time_ns

HOST = "127.0.0.1"
FIXTURE = pathlib.Path(__file__).with_name("gateway_fixture.sql")
KEY = "synthetic-gateway-bench-key"
CHAT = "/model/bench/v1/chat/completions"
BILLING_DELAY_S = 0.120
PAYLOAD_BYTES = 256 * 1024
PARALLELISM = 12
WARM_REQUESTS = 12
STEADY_REQUESTS = 96
STEADY_RPS = 24
BURST_REQUESTS = 12
COOLDOWN_S = 1.0
SAMPLE_S = 0.05


def allocate_port() -> int:
    with socket.socket() as listener:
        listener.bind((HOST, 0))
        return listener.getsockname()[1]


def child_env() -> dict[str, str]:
    # Never inherit existing PostgreSQL/Redis configuration or an HTTP proxy.
    return {
        **{
            k: v for k, v in os.environ.items()
            if not k.upper().startswith(("PG", "LINGUIST_"))
            and k.upper() not in {
                "ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "DATABASE_URL", "REDIS_URL",
            }
        },
        "NO_PROXY": HOST,
        "PGCONNECT_TIMEOUT": "3",
        "PGCLIENTENCODING": "UTF8",
        "LINGUIST_CATALOG_KEY": secrets.token_hex(32),
        "LINGUIST_OIDC_ADMIN_SUB": "unused-bench-admin",
        "RUST_LOG": "linguist=warn",
    }


def command(args: list, env: dict[str, str], timeout: int = 30) -> str:
    # On Windows, pg_ctl's long-lived postgres child can inherit its output handles.
    # Use files, not pipes: reading to EOF on a pipe can wait for the server to exit.
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        result = subprocess.run(args, env=env, stdin=subprocess.DEVNULL, stdout=stdout,
                                stderr=stderr, timeout=timeout)
        stdout.seek(0)
        output = stdout.read().decode(errors="replace").strip()
        stderr.seek(0)
        error = stderr.read().decode(errors="replace").strip()
    if result.returncode:
        error = error or output
        for key in ("PGPASSWORD", "LINGUIST_CATALOG_KEY"):
            if env.get(key):
                error = error.replace(env[key], "[redacted]")
        raise RuntimeError(f"{pathlib.Path(args[0]).name} failed: {error[-3000:]}")
    return output


class Database:
    def __init__(self, bin_dir: pathlib.Path, root: pathlib.Path):
        self.root = root
        self.data = root / "data"
        self.port = allocate_port()
        self.env = {**child_env(), "PGPASSWORD": secrets.token_hex(24)}
        self.tools = {
            name: (bin_dir / (name + (".exe" if os.name == "nt" else ""))).resolve(strict=True)
            for name in ("initdb", "pg_ctl", "psql")
        }

    def start(self) -> None:
        pwfile = self.root / "pg-password"
        pwfile.write_text(self.env["PGPASSWORD"], encoding="ascii")
        try:
            command([self.tools["initdb"], "-D", self.data, "-U", "postgres", "--encoding=UTF8",
                     "--locale=C", "--auth=scram-sha-256", f"--pwfile={pwfile}"], self.env, timeout=60)
        finally:
            pwfile.unlink()
        log = self.root / "pg.log"
        try:
            command([self.tools["pg_ctl"], "-D", self.data, "-l", log, "-o",
                     f"-h {HOST} -p {self.port} -c unix_socket_directories= -c timezone=UTC",
                     "-w", "-t", "20", "start"], self.env)
        except (RuntimeError, subprocess.TimeoutExpired) as error:
            excerpt = log.read_text(errors="replace")[-1800:] if log.is_file() else ""
            raise RuntimeError(f"disposable PostgreSQL startup failed: {error}\n{excerpt}") from error
        if pathlib.Path(self.sql("postgres", "-c", "SHOW data_directory")).resolve() != self.data.resolve():
            raise RuntimeError("refusing to use a PostgreSQL cluster outside the benchmark directory")

    def stop(self) -> None:
        if (self.data / "postmaster.pid").is_file():
            command([self.tools["pg_ctl"], "-D", self.data, "-m", "immediate", "-w", "-t", "20", "stop"], self.env)

    def sql(self, db: str, *args: str | pathlib.Path) -> str:
        return command([self.tools["psql"], "-XqAtw", "-v", "ON_ERROR_STOP=1", "-h", HOST, "-p", str(self.port),
                        "-U", "postgres", "-d", db, *args], self.env)

    def url(self, db: str) -> str:
        return f"postgresql://postgres:{self.env['PGPASSWORD']}@{HOST}:{self.port}/{db}?sslmode=disable"


class Mock(ThreadingHTTPServer):
    request_queue_size = 64

    def __init__(self) -> None:
        super().__init__((HOST, 0), MockHandler)
        self.lock = threading.Lock()
        self.price_calls = self.price_active = self.price_peak = 0
        self.chat_calls = self.chat_during_price = 0

    def snapshot(self) -> dict:
        with self.lock:
            return {"priceCalls": self.price_calls, "peakConcurrentPriceCalls": self.price_peak,
                    "chatCalls": self.chat_calls, "chatDuringPrice": self.chat_during_price}


class MockHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True

    def log_message(self, *args: object) -> None:
        pass

    def handle(self) -> None:
        # Windows can reset an idle pooled socket when the trial process stops.
        # Missing responses still fail the per-request and persistence checks.
        with contextlib.suppress(ConnectionResetError):
            super().handle()

    def respond(self, status: int, value: dict) -> None:
        body = json.dumps(value).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        with contextlib.suppress(ConnectionError):
            self.wfile.write(body)

    def do_GET(self) -> None:
        if self.path != "/price":
            self.respond(404, {})
            return
        with self.server.lock:
            self.server.price_calls += 1
            self.server.price_active += 1
            self.server.price_peak = max(self.server.price_peak, self.server.price_active)
        try:
            time.sleep(BILLING_DELAY_S)
            self.respond(200, {"inputPrice": "2", "outputPrice": "8"})
        finally:
            with self.server.lock:
                self.server.price_active -= 1

    def do_POST(self) -> None:
        if self.path != "/v1/chat/completions":
            self.respond(404, {})
            return
        length = int(self.headers.get("Content-Length", "0"))
        if not 0 < length <= PAYLOAD_BYTES + 1024:
            self.respond(400, {})
            return
        body = json.loads(self.rfile.read(length))
        if len(body["messages"][0]["content"]) != PAYLOAD_BYTES or body["model"] != "bench-upstream":
            self.respond(400, {})
            return
        with self.server.lock:
            self.server.chat_calls += 1
            self.server.chat_during_price += int(self.server.price_active > 0)
        self.respond(200, {
            "id": "bench", "object": "chat.completion", "model": "bench-upstream",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "benchmark-ok"},
                         "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12},
        })


class ProcessSampler:
    def __init__(self, process: subprocess.Popen):
        self.process = process
        self.phase = "startup"
        self.started = time.perf_counter()
        self.samples: list[dict] = []
        self.finished = threading.Event()
        self.thread = threading.Thread(target=self._run)
        self.error: Exception | None = None
        self.memory = memory_reader(process)

    def _run(self) -> None:
        try:
            while not self.finished.is_set():
                phase = self.phase
                elapsed = time.perf_counter() - self.started
                self.samples.append({"phase": phase, "elapsedMs": round(elapsed * 1000, 3), **self.memory()})
                self.finished.wait(SAMPLE_S)
        except (OSError, ValueError) as error:
            self.error = error

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *args: object) -> None:
        self.finished.set()
        self.thread.join()


def memory_reader(process: subprocess.Popen):
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes

        class Counters(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("pageFaultCount", wintypes.DWORD)] + [
                (name, ctypes.c_size_t) for name in (
                    "peak", "rss", "peakPaged", "paged", "peakNonPaged", "nonPaged", "commit", "peakCommit", "private",
                )
            ]

        api = ctypes.WinDLL("psapi", use_last_error=True).GetProcessMemoryInfo
        api.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
        api.restype = wintypes.BOOL

        def windows_sample() -> dict:
            counters = Counters()
            counters.cb = ctypes.sizeof(counters)
            if not api(process._handle, ctypes.byref(counters), counters.cb):
                raise ctypes.WinError(ctypes.get_last_error())
            return {"rssBytes": counters.rss, "osPeakRssBytes": counters.peak, "privateBytes": counters.private}

        return windows_sample

    status_path = pathlib.Path(f"/proc/{process.pid}/status")

    def linux_sample() -> dict:
        values = dict(re.findall(r"^(VmRSS|VmHWM):\s+(\d+)\s+kB$", status_path.read_text(), re.MULTILINE))
        if not {"VmRSS", "VmHWM"} <= values.keys():
            raise ValueError("could not read Linux RSS/peak counters")
        return {"rssBytes": int(values["VmRSS"]) * 1024, "osPeakRssBytes": int(values["VmHWM"]) * 1024}

    return linux_sample


def cpu_ns(process: subprocess.Popen) -> int | None:
    if os.name == "nt":
        return process_cpu_time_ns(process, None)
    fields = pathlib.Path(f"/proc/{process.pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) * 1_000_000_000 // os.sysconf("SC_CLK_TCK")


def request(port: int, path: str, payload: bytes | None = None, timeout: float = 10) -> tuple[int, dict]:
    conn = http.client.HTTPConnection(HOST, port, timeout=timeout)
    try:
        conn.request("GET" if payload is None else "POST", path, payload, {
            "Authorization": f"Bearer {KEY}", "Content-Type": "application/json",
        })
        response = conn.getresponse()
        return response.status, json.loads(response.read())
    finally:
        conn.close()


def workload(port: int, payload: bytes, count: int, rate: int | None = None) -> dict:
    def call(scheduled: float) -> dict:
        started = time.perf_counter()
        try:
            status, body = request(port, CHAT, payload)
            ok = (status == 200 and body.get("usage", {}).get("total_tokens") == 12
                  and body.get("choices", [{}])[0].get("message", {}).get("content") == "benchmark-ok")
            outcome = str(status) if ok or status != 200 else "invalid_response"
        except (OSError, ValueError, http.client.HTTPException):
            outcome, ok = "transport_or_decode_error", False
        return {"ok": ok, "outcome": outcome, "latencyUs": round((time.perf_counter() - started) * 1_000_000),
                "dispatchLagUs": round((started - scheduled) * 1_000_000)}

    with ThreadPoolExecutor(max_workers=PARALLELISM) as executor:
        started = time.perf_counter()
        futures = []
        for index in range(count):
            scheduled = started + (index / rate if rate else 0)
            if rate and (wait := scheduled - time.perf_counter()) > 0:
                time.sleep(wait)
            futures.append(executor.submit(call, scheduled))
        rows = [future.result() for future in futures]
    good = [row["latencyUs"] for row in rows if row["ok"]]
    return {"requests": rows, "successful": len(good), "offered": count,
            "wallMs": round((time.perf_counter() - started) * 1000, 3),
            "p95DispatchLagUs": percentile([row["dispatchLagUs"] for row in rows], 95),
            **{f"p{p}Us": percentile(good, p) if good else None for p in (50, 95, 99)}}


BILLING_COUNTS = """
SELECT count(*),
       count(*) FILTER (WHERE status_code = 200 AND attempt_index = 1
           AND upstream_status_code = 200 AND upstream_outcome = 'success'
           AND downstream_status_code = 200 AND downstream_outcome = 'delivered'
           AND billing_status = 'priced' AND billing_currency = 'USD' AND billing_amount = 0.000036
           AND input_tokens = 10 AND output_tokens = 2 AND total_tokens = 12
           AND script_state->>'profile' = 'slow-billing'),
       (SELECT COALESCE(sum(request_count), 0) FROM daily_model_stats)
FROM request_logs
"""


def persisted(db: Database, name: str, count: int) -> dict:
    start = time.perf_counter()
    while True:
        logs, priced, daily = map(int, db.sql(name, "-c", BILLING_COUNTS).split("|"))
        elapsed = time.perf_counter() - start
        if logs >= count or elapsed >= 20:
            return {"rows": logs, "correctlyPricedRows": priced, "dailyCount": daily, "waitMs": round(elapsed * 1000)}
        time.sleep(0.1)


def trial(binary: pathlib.Path, db: Database, root: pathlib.Path, index: int) -> dict:
    name = f"linguist_gateway_bench_{index}"
    db.sql("postgres", "-c", f"CREATE DATABASE {name}")
    mock = Mock()
    thread = threading.Thread(target=mock.serve_forever)
    thread.start()
    try:
        port = allocate_port()
        work = root / name
        work.mkdir()
        (work / "oidc-secret").write_text("synthetic-unused-oidc-secret", encoding="ascii")
        config = work / "config.toml"
        config.write_text(f'''[server]
host = "{HOST}"
port = {port}
[database]
url = "{db.url(name)}"
[redis]
enabled = false
[mcp]
enabled = false
[oidc]
issuer = "http://{HOST}:{mock.server_port}/unused"
client_id = "benchmark"
redirect_uri = "http://{HOST}:{port}/auth/callback"
client_secret_file = "oidc-secret"
[script_engine]
allowed_hosts = ["{HOST}"]
[ui]
timezone = "UTC"
''', encoding="ascii")
        launch = [binary, "--config", config]
        command([*launch, "check-config"], db.env)
        db.sql(name, "-v", f"mock_base=http://{HOST}:{mock.server_port}", "-f", FIXTURE)
        payload = json.dumps({"model": "bench-chat", "messages": [{"role": "user", "content": "x" * PAYLOAD_BYTES}]}).encode()
        log_path = work / "gateway.log"
        with log_path.open("w", encoding="utf-8") as log:
            process = subprocess.Popen([*launch, "serve"], env=db.env, cwd=work, stdout=log, stderr=log)
            try:
                with ProcessSampler(process) as sampler:
                    readiness_deadline = time.monotonic() + 15
                    while time.monotonic() < readiness_deadline:
                        if process.poll() is not None:
                            raise RuntimeError("gateway exited before readiness")
                        try:
                            code, body = request(port, "/healthz", timeout=0.5)
                            if code == 200 and body.get("database") == "ok":
                                break
                        except (OSError, ValueError, http.client.HTTPException):
                            pass
                        time.sleep(0.05)
                    else:
                        raise RuntimeError("gateway never reported database readiness")
                    start_cpu = cpu_ns(process)
                    phases = []
                    completed = offered = 0
                    valid_phases = True
                    for phase, count, rate in (("warmup", WARM_REQUESTS, STEADY_RPS),
                                               ("steady", STEADY_REQUESTS, STEADY_RPS),
                                               ("burst1", BURST_REQUESTS, None), ("burst2", BURST_REQUESTS, None)):
                        before = mock.snapshot()
                        sampler.phase = phase
                        result = workload(port, payload, count, rate)
                        completed += result["successful"]
                        offered += count
                        sampler.phase = f"{phase}_drain"
                        rows = persisted(db, name, completed)
                        after = mock.snapshot()
                        overlap = after["chatDuringPrice"] - before["chatDuringPrice"]
                        valid_phases &= (result["successful"] == count
                                         and rows["rows"] == rows["correctlyPricedRows"] == rows["dailyCount"] == offered
                                         and (phase != "steady" or overlap > 0))
                        phases.append({"phase": phase, **result, "persistedCumulative": rows, "chatDuringPrice": overlap})
                        sampler.phase = f"{phase}_cooldown"
                        time.sleep(COOLDOWN_S)
                    end_cpu = cpu_ns(process)
                if sampler.error or not sampler.samples:
                    raise RuntimeError(f"process metrics unavailable: {sampler.error}")
                counts = mock.snapshot()
                valid = valid_phases and counts["priceCalls"] == counts["chatCalls"] == completed
                return {"valid": valid, "phases": phases, "processSamples": sampler.samples, "upstream": counts,
                        "measuredPhaseCpuNs": end_cpu - start_cpu if end_cpu is not None and start_cpu is not None else None}
            except RuntimeError as error:
                excerpt = log_path.read_text(encoding="utf-8", errors="replace")[-2000:]
                raise RuntimeError(f"{error}\n{excerpt.replace(db.env['PGPASSWORD'], '[redacted]')}") from error
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
    finally:
        mock.shutdown()
        thread.join()
        mock.server_close()


def summarize(runs: list[dict]) -> dict:
    summary = {}
    for group in ("baseline", "candidate"):
        observed = [run for run in runs if run["group"] == group]
        if not observed:
            continue
        steady = [next(p for p in run["phases"] if p["phase"] == "steady") for run in observed]
        peaks = [max(sample["osPeakRssBytes"] for sample in run["processSamples"]) for run in observed]
        cpu_per_request = [run["measuredPhaseCpuNs"] / sum(phase["successful"] for phase in run["phases"])
                           for run in observed if run["valid"] and run["measuredPhaseCpuNs"] is not None]
        summary[group] = {
            "runs": len(observed), "validRuns": sum(run["valid"] for run in observed),
            **{f"medianSteadyP{p}Us": statistics.median(phase[f"p{p}Us"] for phase in steady)
               if all(phase[f"p{p}Us"] is not None for phase in steady) else None for p in (50, 95, 99)},
            "medianSteadyP95DispatchLagUs": statistics.median(phase["p95DispatchLagUs"] for phase in steady),
            "medianSteadySampledRssBytes": statistics.median(statistics.median(
                sample["rssBytes"] for sample in run["processSamples"] if sample["phase"] == "steady"
            ) for run in observed),
            "medianOsPeakRssBytes": statistics.median(peaks),
            "maxOsPeakRssBytes": max(peaks),
            "medianPhaseCpuNsPerSuccessfulRequest": statistics.median(cpu_per_request) if cpu_per_request else None,
        }
    return summary


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, type=pathlib.Path)
    parser.add_argument("--candidate", required=True, type=pathlib.Path)
    parser.add_argument("--baseline-sha", required=True)
    parser.add_argument("--candidate-sha", required=True)
    parser.add_argument("--pg-bin", required=True, type=pathlib.Path)
    parser.add_argument("--pairs", type=int, default=5, help="fresh process pairs; fewer than 5 are smoke-only")
    parser.add_argument("--output", required=True, type=pathlib.Path)
    args = parser.parse_args()
    if not 1 <= args.pairs <= 20 or not all(re.fullmatch(r"[a-f0-9]{40}", sha) for sha in (
        args.baseline_sha, args.candidate_sha,
    )) or args.baseline_sha == args.candidate_sha:
        parser.error("provide 1–20 pairs and two distinct full Git SHAs")
    if os.name != "nt" and platform.system() != "Linux":
        parser.error("process counters are supported on Windows and Linux")
    binaries = {group: getattr(args, group).resolve(strict=True) for group in ("baseline", "candidate")}
    digests = {group: hashlib.sha256(binary.read_bytes()).hexdigest() for group, binary in binaries.items()}
    if len(set(digests.values())) != 2:
        parser.error("baseline and candidate executables must differ")
    output = args.output.resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    report = {
        "schemaVersion": 1, "profile": "buffered-gateway-slow-billing", "completed": False,
        "recordedAt": datetime.now(timezone.utc).isoformat(), "platform": platform.platform(),
        "pairs": args.pairs, "smokeOnly": args.pairs < 5,
        "runnerSha256": hashlib.sha256(pathlib.Path(__file__).read_bytes()).hexdigest(),
        "fixtureSha256": hashlib.sha256(FIXTURE.read_bytes()).hexdigest(),
        "builds": {group: {"suppliedGitSha": getattr(args, group + "_sha"), "binarySha256": digests[group]}
                   for group in binaries},
        "workload": {"chatContentBytes": PAYLOAD_BYTES, "warmup": WARM_REQUESTS, "steady": STEADY_REQUESTS,
                     "steadyRps": STEADY_RPS, "parallelism": PARALLELISM, "burstRequests": BURST_REQUESTS,
                     "cooldownSeconds": COOLDOWN_S, "billingDelaySeconds": BILLING_DELAY_S, "sampleSeconds": SAMPLE_S},
        "runs": [],
    }

    def report_progress() -> None:
        temp = output.with_suffix(output.suffix + ".partial")
        temp.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        temp.replace(output)

    root = pathlib.Path(tempfile.mkdtemp(prefix="linguist-gateway-bench-"))
    db = None
    try:
        db = Database(args.pg_bin, root)
        db.start()
        print("disposable loopback PostgreSQL ready", flush=True)
        for pair in range(args.pairs):
            groups = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
            for group in groups:
                print(f"pair {pair + 1}: starting {group}", flush=True)
                observed = trial(binaries[group], db, root, len(report["runs"]) + 1)
                report["runs"].append({"group": group, "pair": pair + 1, **observed})
                report_progress()
                print(f"pair {pair + 1}: {group}, equivalent completed work={observed['valid']}", flush=True)
        equivalent_work = all(run["valid"] for run in report["runs"])
        report["equivalentCompletedWork"] = equivalent_work
        # Preserve unsuccessful trials, but don't summarize survivor latencies as a comparison.
        report["summary"] = summarize(report["runs"]) if equivalent_work else None
        report["completed"] = True
        report_progress()
        return 0 if equivalent_work else 1
    finally:
        if db:
            db.stop()
        shutil.rmtree(root)


if __name__ == "__main__":
    raise SystemExit(main())
