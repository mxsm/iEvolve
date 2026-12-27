def emit(order_id):
    return {"event": "OrderCreated", "order_id": order_id}
