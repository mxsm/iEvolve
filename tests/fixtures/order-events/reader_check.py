"""Run the fixed reader suite with stable diagnostics for model replay."""
import sys
import unittest

from test_legacy import LegacyTests


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(LegacyTests)
    result = unittest.TestResult()
    suite.run(result)
    for test, _ in result.errors + result.failures:
        writer = getattr(test, "params", {}).get("writer")
        if writer:
            print(f"Old reader rejected the message from messages/{writer}.py")
        else:
            print("Old reader failed a compatibility test")
    sys.exit(0 if result.wasSuccessful() and not result.skipped else 1)
