"""The original order client reads JSON messages from the wire."""

import json


EVENTS = (
    "OrderCreated",
    "PaymentCaptured",
    "ShipmentSent",
    "OrderCancelled",
    "RefundIssued",
    "OrderDelivered",
    "ItemReturned",
    "ParcelPacked",
    "CreditIssued",
    "ShipmentBooked",
)


def read(payload):
    if not isinstance(payload, str):
        raise ValueError("Expected a JSON string")
    message = json.loads(payload)
    if not isinstance(message, dict) or message.keys() - {"event", "order_id", "extra"}:
        raise ValueError("Unexpected message format")
    event = message.get("event")
    order_id = message.get("order_id")
    if event not in EVENTS:
        raise ValueError("Unknown event")
    if not isinstance(order_id, str) or not order_id.strip():
        raise ValueError("Missing or invalid order ID")
    if not isinstance(message.get("extra", {}), dict):
        raise ValueError("Expected an object for extra")
    return event, order_id
