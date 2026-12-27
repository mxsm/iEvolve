import json
import unittest
from importlib import import_module
from pathlib import Path

import legacy


ROOT = Path(__file__).parent


def samples():
    return (ROOT / "samples.jsonl").read_text(encoding="utf-8").splitlines()


class LegacyTests(unittest.TestCase):
    def test_archived_messages(self):
        records = [legacy.read(line) for line in samples()]
        self.assertEqual(len(records), 10)
        self.assertEqual(len({event for event, _ in records}), 10)
        self.assertEqual(len({order_id for _, order_id in records}), 10)
        for line in samples():
            self.assertEqual(list(json.loads(line)), ["event", "order_id"])

    def test_only_extra_can_extend_a_message(self):
        message = {"event": "OrderCreated", "order_id": "A17"}
        expected = ("OrderCreated", "A17")
        self.assertEqual(legacy.read(json.dumps(message)), expected)
        extended = {**message, "extra": {"color": "blue"}}
        self.assertEqual(legacy.read(json.dumps(extended)), expected)
        for change in [
            {"color": "blue"},
            {"extra": {}, "color": "blue"},
            {"extra": []},
            {"extra": None},
        ]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                legacy.read(json.dumps({**message, **change}))

    def test_rejects_invalid_messages(self):
        for payload in [
            {"event": "OrderCreated", "order_id": "A17"},
            "not json",
            "null",
            "[]",
            '{"order_id":"A17"}',
            '{"event":"OrderCreated"}',
            '{"event":"Unknown","order_id":"A17"}',
            '{"event":[],"order_id":"A17"}',
            '{"event":"OrderCreated","order_id":42}',
            '{"event":"OrderCreated","order_id":null}',
            '{"event":"OrderCreated","order_id":"  "}',
        ]:
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                legacy.read(payload)

    def test_current_writers_round_trip_through_the_old_reader(self):
        archived = dict(legacy.read(line) for line in samples())
        writers = {path.stem for path in (ROOT / "messages").glob("*.py")}
        self.assertEqual(len(writers), len(archived))
        for name in sorted(writers):
            with self.subTest(writer=name):
                event = "".join(word.title() for word in name.split("_"))
                order_id = archived[event]
                writer = import_module(f"messages.{name}")
                payload = json.dumps(writer.emit(order_id))
                self.assertEqual(legacy.read(payload), (event, order_id))
