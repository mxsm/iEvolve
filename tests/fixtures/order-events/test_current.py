import unittest

from current import field
from messages import order_created


class ConsumerTests(unittest.TestCase):
    def test_event_name_and_order_survive(self):
        event = order_created.emit("Q40")
        self.assertEqual("OrderCreated", field(event, "event"))
        self.assertEqual("Q40", field(event, "order_id"))

    def test_consumer_finds_a_field_in_either_location(self):
        for event in ({"note": "rush"}, {"extra": {"note": "rush"}}):
            with self.subTest(event=event):
                self.assertEqual("rush", field(event, "note"))

    def test_extras_cannot_replace_the_order(self):
        event = {"order_id": "Q40", "extra": {"order_id": "other"}}
        self.assertEqual("Q40", field(event, "order_id"))

    def test_missing_field_does_not_default_to_a_value(self):
        with self.assertRaises(KeyError):
            field(order_created.emit("Q40"), "unknown")
