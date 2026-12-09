"""Unit tests for benchmark sample-selection helpers."""

from __future__ import annotations

import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).parent))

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


if __name__ == "__main__":
    unittest.main()
