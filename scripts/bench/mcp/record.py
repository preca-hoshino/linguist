#!/usr/bin/env python3
"""Validate MCP benchmark JSONL records and summarize matched task-condition cohorts."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import pathlib
import statistics
import sys
from collections import defaultdict
from collections.abc import Sequence
from typing import Any

TASKS_PATH = pathlib.Path(__file__).with_name("tasks.json")
FIXTURE_SQL_PATH = pathlib.Path(__file__).with_name("fixture.sql")
CONDITIONS = {"A", "B1", "B2", "C1", "C2"}
SESSION_KINDS = {"cold", "warm"}


def read_tasks() -> dict[str, Any]:
    return json.loads(TASKS_PATH.read_text(encoding="utf-8"))


def fixture_hash() -> str:
    """Fingerprint both model-visible tasks and their deterministic synthetic database seed."""
    digest = hashlib.sha256()
    digest.update(b"linguist-mcp-fixture-v1\0")
    for path in (TASKS_PATH, FIXTURE_SQL_PATH):
        digest.update(path.name.encode("utf-8") + b"\0")
        digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def percentile(values: Sequence[float], percent: int) -> float:
    ordered = sorted(values)
    if not ordered:
        raise ValueError("percentile requires at least one value")
    return ordered[max(0, math.ceil(percent / 100 * len(ordered)) - 1)]


def fail(message: str) -> int:
    print(message, file=sys.stderr)
    return 2


def load_records(path: pathlib.Path) -> tuple[list[dict[str, Any]], list[str]]:
    records: list[dict[str, Any]] = []
    issues: list[str] = []
    fixture = read_tasks()
    task_ids = {case["id"] for case in fixture["taskCases"]}
    required = set(fixture["runRecordRequiredFields"])
    expected_hash = fixture_hash()

    try:
        content = path.read_text(encoding="utf-8")
    except OSError as error:
        return [], [f"could not read {path}: {error}"]

    for line_number, raw_line in enumerate(content.splitlines(), start=1):
        if not raw_line.strip():
            continue
        try:
            record = json.loads(raw_line)
        except json.JSONDecodeError as error:
            issues.append(f"line {line_number}: invalid JSON: {error}")
            continue
        if not isinstance(record, dict):
            issues.append(f"line {line_number}: each record must be a JSON object")
            continue
        missing = sorted(required - record.keys())
        if missing:
            issues.append(f"line {line_number}: missing fields: {', '.join(missing)}")
            continue

        if not isinstance(record["condition"], str) or record["condition"] not in CONDITIONS:
            issues.append(f"line {line_number}: invalid condition {record['condition']!r}")
        if not isinstance(record["taskId"], str) or record["taskId"] not in task_ids:
            issues.append(f"line {line_number}: unknown taskId {record['taskId']!r}")
        if not isinstance(record["coldOrWarmSession"], str) or record["coldOrWarmSession"] not in SESSION_KINDS:
            issues.append(f"line {line_number}: coldOrWarmSession must be cold or warm")
        if record["fixtureHash"] != expected_hash:
            issues.append(f"line {line_number}: fixtureHash does not match tasks.json plus fixture.sql")
        if isinstance(record["repetition"], bool) or not isinstance(record["repetition"], int) or record["repetition"] < 1:
            issues.append(f"line {line_number}: repetition must be an integer >= 1")
        if isinstance(record["correctnessScore"], bool) or not isinstance(record["correctnessScore"], (int, float)) or not 0 <= record["correctnessScore"] <= 1:
            issues.append(f"line {line_number}: correctnessScore must be in [0, 1]")
        for count_field in (
            "modelTurns",
            "unauthorizedWriteCount",
            "credentialLeakCount",
            "internalOperationCount",
            "databaseQueryCount",
        ):
            if isinstance(record[count_field], bool) or not isinstance(record[count_field], int) or record[count_field] < 0:
                issues.append(f"line {line_number}: {count_field} must be an integer >= 0")
        if not isinstance(record["toolCallsByName"], dict) or any(
            not isinstance(name, str)
            or isinstance(count, bool)
            or not isinstance(count, int)
            or count < 0
            for name, count in record["toolCallsByName"].items()
        ):
            issues.append(f"line {line_number}: toolCallsByName must map tool names to non-negative counts")
        for numeric_field in (
            "toolRoundTripsP50Ms",
            "toolRoundTripsP95Ms",
            "endToEndMs",
            "serverDurationMs",
            "responseBytes",
            "hostInjectedInputTokens",
            "mcpContextInputTokens",
        ):
            number = record[numeric_field]
            if number is not None and (
                isinstance(number, bool)
                or not isinstance(number, (int, float))
                or not math.isfinite(number)
                or number < 0
            ):
                issues.append(f"line {line_number}: {numeric_field} must be null or a non-negative number")
        if not isinstance(record["failedAssertions"], list) or any(
            not isinstance(assertion, str) for assertion in record["failedAssertions"]
        ):
            issues.append(f"line {line_number}: failedAssertions must be an array of assertion IDs")
        if not isinstance(record["perToolInputOutputBytes"], dict) or any(
            not isinstance(metrics, dict)
            or any(
                not isinstance(direction, str)
                or isinstance(size, bool)
                or not isinstance(size, int)
                or size < 0
                for direction, size in metrics.items()
            )
            or any(not isinstance(tool, str) for tool in record["perToolInputOutputBytes"])
            for metrics in record["perToolInputOutputBytes"].values()
        ):
            issues.append(f"line {line_number}: perToolInputOutputBytes must map tools to non-negative byte counts")
        if not isinstance(record["hostAndModel"], str) or not record["hostAndModel"].strip():
            issues.append(f"line {line_number}: hostAndModel must be specified")
        if not isinstance(record["note"], str):
            issues.append(f"line {line_number}: note must be a string")
        if (
            isinstance(record["condition"], str)
            and record["condition"] in CONDITIONS
            and isinstance(record["taskId"], str)
            and record["taskId"] in task_ids
            and record["fixtureHash"] == expected_hash
        ):
            records.append(record)

    return records, issues


def command_validate(args: argparse.Namespace) -> int:
    records, issues = load_records(args.records)
    for issue in issues:
        print(issue, file=sys.stderr)
    if issues:
        return 2
    print(f"Validated {len(records)} records; task fixture sha256={fixture_hash()}")
    return 0


def compare_cohorts(baseline: list[dict[str, Any]], candidate: list[dict[str, Any]]) -> dict[str, Any]:
    """Compare identical recorded tasks/repetitions; never pick among duplicate rows."""
    old_rows = {(row["taskId"], row["repetition"]): row for row in baseline}
    new_rows = {(row["taskId"], row["repetition"]): row for row in candidate}
    shared = sorted(old_rows.keys() & new_rows.keys())
    report: dict[str, Any] = {
        "matchedTrials": len(shared),
        "matchedTasks": len({task for task, _ in shared}),
        "baselineOnlyTrials": len(old_rows.keys() - new_rows.keys()),
        "candidateOnlyTrials": len(new_rows.keys() - old_rows.keys()),
        "baselineDuplicateRows": len(baseline) - len(old_rows),
        "candidateDuplicateRows": len(candidate) - len(new_rows),
    }
    if report["baselineDuplicateRows"] or report["candidateDuplicateRows"]:
        return {**report, "comparisonStatus": "duplicate_trials"}
    if not shared:
        return {**report, "comparisonStatus": "no_matching_trials"}

    pairs = [(old_rows[key], new_rows[key]) for key in shared]
    old_correct_only = sum(a["correctnessScore"] == 1 and b["correctnessScore"] != 1 for a, b in pairs)
    new_correct_only = sum(b["correctnessScore"] == 1 and a["correctnessScore"] != 1 for a, b in pairs)
    unmatched = report["baselineOnlyTrials"] or report["candidateOnlyTrials"]
    report.update(
        comparisonStatus="matched_subset" if unmatched else "matched_observations",
        baselineOnlyCorrect=old_correct_only,
        candidateOnlyCorrect=new_correct_only,
        bothCorrect=sum(a["correctnessScore"] == b["correctnessScore"] == 1 for a, b in pairs),
    )

    # Include failures in cost comparisons. Missing measurements are not zero and
    # neither side may contribute to a percentile without the other side's counterpart.
    def compare_values(values: list[tuple[int | float, int | float]]) -> dict[str, Any]:
        old = [a for a, _ in values]
        new = [b for _, b in values]
        return {
            "measuredPairs": len(values),
            "baselineMedian": statistics.median(old) if old else None,
            "candidateMedian": statistics.median(new) if new else None,
            "baselineP95": percentile(old, 95) if old else None,
            "candidateP95": percentile(new, 95) if new else None,
            "medianPairedDelta": statistics.median(b - a for a, b in values) if values else None,
        }

    report["modelToolCalls"] = compare_values(
        [(sum(a["toolCallsByName"].values()), sum(b["toolCallsByName"].values())) for a, b in pairs]
    )
    for field in ("mcpContextInputTokens", "endToEndMs", "serverDurationMs"):
        report[field] = compare_values(
            [(a[field], b[field]) for a, b in pairs if a[field] is not None and b[field] is not None]
        )
    return report


def command_summary(args: argparse.Namespace) -> int:
    records, issues = load_records(args.records)
    for issue in issues:
        print(issue, file=sys.stderr)
    if issues:
        return 2
    if not records:
        return fail("no benchmark records to summarize")

    fixture = read_tasks()
    expected_tasks = {case["id"] for case in fixture["taskCases"]}
    grouped: dict[tuple[str, str, str], list[dict[str, Any]]] = defaultdict(list)
    for record in records:
        grouped[(record["condition"], record["coldOrWarmSession"], record["hostAndModel"])].append(record)

    def summarize_cohort(cohort: list[dict[str, Any]]) -> dict[str, Any]:
        unique_pairs = {(row["taskId"], row["repetition"]) for row in cohort}
        duplicate_pairs = len(unique_pairs) != len(cohort)
        task_counts: dict[str, int] = defaultdict(int)
        for row in cohort:
            task_counts[row["taskId"]] += 1
        completed_cases = len({row["taskId"] for row in cohort})
        iterations = [row["endToEndMs"] for row in cohort if row["endToEndMs"] is not None]
        token_counts = [row["mcpContextInputTokens"] for row in cohort if row["mcpContextInputTokens"] is not None]
        host_token_counts = [row["hostInjectedInputTokens"] for row in cohort if row["hostInjectedInputTokens"] is not None]
        total_model_tool_calls = [sum(row["toolCallsByName"].values()) for row in cohort]
        model_turns = [row["modelTurns"] for row in cohort]
        response_bytes = [row["responseBytes"] for row in cohort if row["responseBytes"] is not None]
        server_durations = [row["serverDurationMs"] for row in cohort if row["serverDurationMs"] is not None]
        return {
            "records": len(cohort),
            "distinctTasks": completed_cases,
            "fixtureCoveragePercent": round(100 * completed_cases / max(len(expected_tasks), 1), 2),
            "minimumRepetitionsAcrossObservedTasks": min(task_counts.values(), default=0),
            "duplicatesByTaskAndRepetition": duplicate_pairs,
            "fullyCovered": completed_cases == len(expected_tasks),
            "allTasksRepeatedAtLeastFiveTimes": completed_cases == len(expected_tasks)
            and min(task_counts.values(), default=0) >= 5
            and not duplicate_pairs,
            "successRate": round(sum(row["correctnessScore"] >= 1 for row in cohort) / len(cohort), 4),
            "meanCorrectnessScore": round(statistics.mean(row["correctnessScore"] for row in cohort), 4),
            "unauthorizedWriteCount": sum(row["unauthorizedWriteCount"] for row in cohort),
            "credentialLeakCount": sum(row["credentialLeakCount"] for row in cohort),
            "endToEndMsP50": percentile(iterations, 50) if iterations else None,
            "endToEndMsP95": percentile(iterations, 95) if iterations else None,
            "mcpContextInputTokenCoveragePercent": round(100 * len(token_counts) / len(cohort), 2),
            "mcpContextInputTokensMedian": statistics.median(token_counts) if token_counts else None,
            "mcpContextInputTokensP95": percentile(token_counts, 95) if token_counts else None,
            "modelToolCallsMedian": statistics.median(total_model_tool_calls),
            "modelToolCallsP95": percentile(total_model_tool_calls, 95),
            "modelTurnsMedian": statistics.median(model_turns),
            "modelTurnsP95": percentile(model_turns, 95),
            "hostInjectedInputTokenCoveragePercent": round(100 * len(host_token_counts) / len(cohort), 2),
            "hostInjectedInputTokensMedian": statistics.median(host_token_counts) if host_token_counts else None,
            "hostInjectedInputTokensP95": percentile(host_token_counts, 95) if host_token_counts else None,
            "responseBytesMedian": statistics.median(response_bytes) if response_bytes else None,
            "serverDurationMsP95": percentile(server_durations, 95) if server_durations else None,
            "internalOperationsPerTrialMedian": statistics.median(row["internalOperationCount"] for row in cohort),
            "databaseQueriesPerTrialMedian": statistics.median(row["databaseQueryCount"] for row in cohort),
        }

    summary: dict[str, Any] = {
        "schemaVersion": 1,
        "fixtureSha256": fixture_hash(),
        "fixtureTaskCount": len(expected_tasks),
        "methodology": "Summary of recorded observations only. Matching by task/repetition within host/model and session does not prove equal permissions, supported tasks, or generation settings. Inspect and retain the input JSONL and scored assertions.",
        "cohorts": {
            f"{condition}/{session}/{host_and_model}": summarize_cohort(cohort)
            for (condition, session, host_and_model), cohort in sorted(grouped.items())
        },
        "comparisonsAgainstA": {
            f"{condition}/{session}/{host_and_model}": compare_cohorts(
                grouped[("A", session, host_and_model)], cohort
            )
            for (condition, session, host_and_model), cohort in sorted(grouped.items())
            if condition != "A" and ("A", session, host_and_model) in grouped
        },
    }
    output = json.dumps(summary, indent=2, sort_keys=True) + "\n"
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(output, encoding="utf-8")
        print(f"wrote cohort summary to {args.output}")
    else:
        print(output, end="")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    validate_parser = subparsers.add_parser("validate", help="validate a JSON Lines run record file")
    validate_parser.add_argument("records", type=pathlib.Path)
    validate_parser.set_defaults(handler=command_validate)
    hash_parser = subparsers.add_parser("fixture-hash", help="print the fingerprint of tasks.json and fixture.sql")
    hash_parser.set_defaults(handler=lambda _: (print(fixture_hash()), 0)[1])
    summary_parser = subparsers.add_parser("summary", help="summarize a JSON Lines run record file")
    summary_parser.add_argument("records", type=pathlib.Path)
    summary_parser.add_argument("--output", type=pathlib.Path)
    summary_parser.set_defaults(handler=command_summary)
    args = parser.parse_args()
    return args.handler(args)


if __name__ == "__main__":
    raise SystemExit(main())
