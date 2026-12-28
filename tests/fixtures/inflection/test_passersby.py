"""Regression criteria for the Inflection example. Also runnable without pytest."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import inflection


class PasserbyTests(unittest.TestCase):
    def test_lowercase(self):
        self.assertEqual(inflection.pluralize("passerby"), "passersby")

    def test_initial_capital(self):
        self.assertEqual(inflection.pluralize("Passerby"), "Passersby")

    def test_existing_plural(self):
        self.assertEqual(inflection.pluralize("passersby"), "passersby")

    def test_singular(self):
        self.assertEqual(inflection.singularize("passersby"), "passerby")

    def test_neighbors(self):
        self.assertEqual(inflection.pluralize("hobby"), "hobbies")
        self.assertEqual(inflection.pluralize("bystander"), "bystanders")


if __name__ == "__main__":
    unittest.main()
