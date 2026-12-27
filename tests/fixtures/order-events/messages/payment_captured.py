def emit(order_id):
    return {"event": "PaymentCaptured", "order_id": order_id}
