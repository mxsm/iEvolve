def emit(order_id):
    return {"event": "OrderCancelled", "order_id": order_id}
