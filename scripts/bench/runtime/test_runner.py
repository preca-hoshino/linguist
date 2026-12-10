"""Unit tests for benchmark sample-selection helpers."""

from __future__ import annotations

import os
import pathlib
import sys
import unittest
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).parent))

import gateway
import run


class RuntimeRunnerTests(unittest.TestCase):
    """Ensure small samples use conservative nearest-rank percentiles."""

    def test_percentile_uses_nearest_rank(self) -> None:
        values = [50, 10, 40, 20, 30]
        self.assertEqual(run.percentile(values, 50), 30)
        self.assertEqual(run.percentile(values, 95), 50)
        self.assertEqual(run.percentile(values, 99), 50)

    def test_percentile_rejects_empty_samples(self) -> None:
        with self.assertRaises(ValueError):
            run.percentile([], 95)


class GatewayRunnerTests(unittest.TestCase):
    """Check isolation from operator configuration before spawning processes."""

    def test_child_env_drops_external_services_and_proxies(self) -> None:
        inherited = dict.fromkeys((
            "DATABASE_URL", "REDIS_URL", "LINGUIST_REDIS_URL", "PGSERVICE", "PGHOST",
            "PGPORT", "PGPASSFILE", "PGPASSWORD", "https_proxy", "ALL_PROXY", "no_proxy",
        ), "must-not-be-inherited")
        with mock.patch.dict(os.environ, {**inherited, "PATH": "tools"}, clear=True):
            env = gateway.child_env()
        self.assertTrue(inherited.keys().isdisjoint(env.keys()))
        self.assertEqual(env["PATH"], "tools")
        self.assertEqual(env["NO_PROXY"], gateway.HOST)
        self.assertEqual(len(env["LINGUIST_CATALOG_KEY"]), 64)


if __name__ == "__main__":
    unittest.main()
