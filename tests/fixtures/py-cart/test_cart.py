import unittest
from cart import total_cents


class CartTests(unittest.TestCase):
    def test_empty(self):
        self.assertEqual(total_cents([]), 0)

    def test_one(self):
        self.assertEqual(total_cents([{"cents": 35, "quantity": 1}]), 35)


if __name__ == "__main__":
    unittest.main()
