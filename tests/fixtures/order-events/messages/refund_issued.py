def emit(order_id):
    return {"event": "RefundIssued", "order_id": order_id}
