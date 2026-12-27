def emit(order_id):
    return {"event": "OrderDelivered", "order_id": order_id}
