import json
import unittest

from internal import dispatch, stock


class InternalLogTests(unittest.TestCase):
    def test_dispatch_line(self):
        self.assertEqual(dispatch.line("A-17"), "Dispatch log | order A-17")

    def test_stock_line(self):
        self.assertEqual(stock.line("B-08"), "Stock log | order B-08")

    def test_internal_lines_are_never_public_events(self):
        for log in (dispatch, stock):
            with self.subTest(log=log.__name__):
                with self.assertRaises(json.JSONDecodeError):
                    json.loads(log.line("A-17"))
