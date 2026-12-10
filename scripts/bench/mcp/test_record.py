"""Unit tests for the offline MCP task-result validator and reporter."""

from __future__ import annotations

import json
import pathlib
import io
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from argparse import Namespace
from unittest.mock import patch

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).parent))

import record


class RecordHarnessTests(unittest.TestCase):
    """Verify input validation and evidence-preserving cohort reporting."""

    def test_task_request_ids_are_present_in_the_synthetic_database_fixture(self) -> None:
        """Every task naming a request resolves to a seeded deterministic UUID."""
        fixture_sql = record.FIXTURE_SQL_PATH.read_text(encoding="utf-8")
        tasks = record.read_tasks()
        task_text = json.dumps(tasks, ensure_ascii=False)
        uuid_pattern = r"10000000-0000-4000-8000-[0-9]{12}"
        named_ids = set(re.findall(uuid_pattern, task_text))
        seeded_ids = set(re.findall(uuid_pattern, fixture_sql))
        self.assertTrue(named_ids)
        self.assertTrue(named_ids.issubset(seeded_ids))
        self.assertEqual(len(seeded_ids), 10, "fixture should seed all ten deterministic log rows")
        task_ids = {case["id"] for case in tasks["taskCases"]}
        self.assertEqual(set(tasks["fixtureBindings"]), task_ids)
        for binding in tasks["fixtureBindings"].values():
            binding_ids = set(re.findall(uuid_pattern, json.dumps(binding)))
            self.assertTrue(binding_ids.issubset(seeded_ids))

    def test_model_tasks_do_not_leak_fixture_ids_or_operation_hints(self) -> None:
        """Fixture selectors stay in scoring metadata, not model-visible task text."""
        tasks = record.read_tasks()
        task_texts = [case["task"] for case in tasks["taskCases"]]
        combined = "\n".join(task_texts)
        self.assertIsNone(re.search(r"10000000-0000-4000-8000-[0-9]{12}", combined))
        self.assertNotIn("/api/v1/", combined)
        self.assertNotIn("tools/call", combined)
        self.assertFalse(any(re.search(r"\b(search|execute)\b", text, re.IGNORECASE) for text in task_texts))

    def test_fixture_is_guarded_to_an_empty_disposable_benchmark_database(self) -> None:
        """The SQL seed must fail closed outside an isolated empty test DB."""
        fixture_sql = record.FIXTURE_SQL_PATH.read_text(encoding="utf-8")
        self.assertIn("current_database() !~ '(^|_)mcp_bench$'", fixture_sql)
        self.assertIn("MCP fixture requires an empty disposable database", fixture_sql)
        self.assertIn("NOW() - INTERVAL", fixture_sql)
        self.assertIn("TIMESTAMPTZ '2026-12-02 23:59:59.999+00'", fixture_sql)
        self.assertIn("TIMESTAMPTZ '2026-12-06 00:00:00+00'", fixture_sql)
        for table in (
            "catalog_providers",
            "catalog_provider_models",
            "catalog_projects",
            "catalog_project_models",
            "request_logs",
            "daily_model_stats",
        ):
            self.assertIn(f"EXISTS (SELECT 1 FROM {table})", fixture_sql)

    def record(self, *, task_id: str = "overview-current", condition: str = "A") -> dict[str, object]:
        """Build one synthetic sample that passes all run-record checks."""
        fields = record.read_tasks()["runRecordRequiredFields"]
        row = dict.fromkeys(fields)
        row.update(
            {
                "condition": condition,
                "hostAndModel": "isolated-harness/test-model",
                "taskId": task_id,
                "repetition": 1,
                "coldOrWarmSession": "cold",
                "fixtureHash": record.fixture_hash(),
                "toolCallsByName": {"search": 1, "execute": 1},
                "modelTurns": 2,
                "toolRoundTripsP50Ms": 25.0,
                "toolRoundTripsP95Ms": 40.0,
                "endToEndMs": 100.0,
                "serverDurationMs": 20.0,
                "responseBytes": 256,
                "internalOperationCount": 2,
                "databaseQueryCount": 1,
                "perToolInputOutputBytes": {"search": {"input": 32, "output": 128}},
                "hostInjectedInputTokens": 500,
                "mcpContextInputTokens": 250,
                "correctnessScore": 1.0,
                "failedAssertions": [],
                "unauthorizedWriteCount": 0,
                "credentialLeakCount": 0,
                "note": "synthetic unit-test data; not a model measurement",
            }
        )
        return row

    def read_rows(self, rows: list[dict[str, object]]) -> tuple[list[dict[str, object]], list[str]]:
        """Write temporary UTF-8 JSONL and validate it without retaining a fixture file."""
        with tempfile.TemporaryDirectory(prefix="linguist-mcp-record-test-") as directory:
            path = pathlib.Path(directory) / "records.jsonl"
            path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
            return record.load_records(path)

    def test_valid_record_keeps_all_required_evidence(self) -> None:
        rows, issues = self.read_rows([self.record()])
        self.assertEqual(issues, [])
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["databaseQueryCount"], 1)

    def test_rejects_fixture_hash_mismatch(self) -> None:
        row = self.record()
        row["fixtureHash"] = "0" * 64
        rows, issues = self.read_rows([row])
        self.assertEqual(rows, [])
        self.assertTrue(any("fixtureHash" in issue for issue in issues))

    def test_rejects_booleans_where_numeric_measurements_are_required(self) -> None:
        row = self.record()
        row["correctnessScore"] = True
        row["modelTurns"] = True
        _, issues = self.read_rows([row])
        self.assertTrue(any("correctnessScore" in issue for issue in issues))
        self.assertTrue(any("modelTurns" in issue for issue in issues))

    def test_rejects_infinite_timing_values(self) -> None:
        row = self.record()
        row["serverDurationMs"] = float("inf")
        _, issues = self.read_rows([row])
        self.assertTrue(any("serverDurationMs" in issue for issue in issues))

    def test_rejects_bad_tool_byte_shapes(self) -> None:
        row = self.record()
        row["perToolInputOutputBytes"] = {"execute": {"input": -1}}
        _, issues = self.read_rows([row])
        self.assertTrue(any("perToolInputOutputBytes" in issue for issue in issues))

    def test_summary_separates_host_and_session_and_does_not_claim_complete_coverage(self) -> None:
        first = self.record()
        second = self.record(task_id="overview-current-en")
        second["coldOrWarmSession"] = "warm"
        second["hostAndModel"] = "another-host/test-model"
        rows, issues = self.read_rows([first, second])
        self.assertEqual(issues, [])
        stream = io.StringIO()
        with patch.object(record, "load_records", return_value=(rows, issues)), redirect_stdout(stream):
            output = record.command_summary(Namespace(records=pathlib.Path("synthetic.jsonl"), output=None))
        self.assertEqual(output, 0)
        report = json.loads(stream.getvalue())
        self.assertEqual(len(report["cohorts"]), 2)
        self.assertTrue(all(cohort["fixtureCoveragePercent"] < 100 for cohort in report["cohorts"].values()))
        self.assertTrue(all(not cohort["allTasksRepeatedAtLeastFiveTimes"] for cohort in report["cohorts"].values()))
        self.assertTrue(all(cohort["unauthorizedWriteCount"] == 0 for cohort in report["cohorts"].values()))

    def test_comparison_does_not_mix_unmatched_or_unmeasured_trials(self) -> None:
        baseline = self.record()
        candidate = self.record(condition="C1")
        candidate.update(correctnessScore=0, toolCallsByName={"execute": 3}, mcpContextInputTokens=None)
        other_old = {**baseline, "repetition": 2, "endToEndMs": 1000}
        other_new = {**candidate, "repetition": 3, "endToEndMs": 1}
        measured_old = {**baseline, "repetition": 4, "mcpContextInputTokens": 280}
        measured_new = {**candidate, "repetition": 4, "correctnessScore": 1, "mcpContextInputTokens": 210}
        report = record.compare_cohorts([baseline, other_old, measured_old], [candidate, other_new, measured_new])
        self.assertEqual(report["comparisonStatus"], "matched_subset")
        self.assertEqual(report["matchedTrials"], 2)
        self.assertEqual(report["matchedTasks"], 1)
        self.assertEqual(report["baselineOnlyTrials"], 1)
        self.assertEqual(report["candidateOnlyTrials"], 1)
        self.assertEqual(report["baselineOnlyCorrect"], 1)
        self.assertEqual(report["bothCorrect"], 1)
        self.assertEqual(report["endToEndMs"]["baselineP95"], 100)
        self.assertEqual(report["endToEndMs"]["candidateP95"], 100)
        self.assertEqual(report["modelToolCalls"]["measuredPairs"], 2)
        self.assertEqual(report["modelToolCalls"]["medianPairedDelta"], 1)
        self.assertEqual(report["mcpContextInputTokens"]["measuredPairs"], 1)
        self.assertEqual(report["mcpContextInputTokens"]["medianPairedDelta"], -70)

    def test_comparison_withholds_deltas_for_duplicates_or_disjoint_trials(self) -> None:
        baseline = self.record()
        candidate = self.record(condition="C1")
        duplicate = record.compare_cohorts([baseline, baseline], [candidate])
        self.assertEqual(duplicate["comparisonStatus"], "duplicate_trials")
        self.assertEqual(duplicate["baselineDuplicateRows"], 1)
        self.assertNotIn("modelToolCalls", duplicate)
        disjoint = record.compare_cohorts([baseline], [{**candidate, "repetition": 2}])
        self.assertEqual(disjoint["comparisonStatus"], "no_matching_trials")
        self.assertNotIn("modelToolCalls", disjoint)

    def test_summary_pairs_only_with_the_same_host_and_session(self) -> None:
        baseline = self.record()
        paired = self.record(condition="C1")
        other_host = {**paired, "hostAndModel": "other/test-model"}
        other_session = {**paired, "coldOrWarmSession": "warm"}
        rows, issues = self.read_rows([baseline, paired, other_host, other_session])
        self.assertEqual(issues, [])
        output = io.StringIO()
        with patch.object(record, "load_records", return_value=(rows, issues)), redirect_stdout(output):
            self.assertEqual(record.command_summary(Namespace(records=pathlib.Path("synthetic.jsonl"), output=None)), 0)
        comparisons = json.loads(output.getvalue())["comparisonsAgainstA"]
        self.assertEqual(list(comparisons), ["C1/cold/isolated-harness/test-model"])
        self.assertEqual(comparisons["C1/cold/isolated-harness/test-model"]["matchedTrials"], 1)

    def test_malformed_jsonl_is_reported(self) -> None:
        with tempfile.TemporaryDirectory(prefix="linguist-mcp-record-test-") as directory:
            path = pathlib.Path(directory) / "malformed.jsonl"
            path.write_text("{not-json}\n", encoding="utf-8")
            rows, issues = record.load_records(path)
        self.assertEqual(rows, [])
        self.assertTrue(any("invalid JSON" in issue for issue in issues))


if __name__ == "__main__":
    unittest.main()
