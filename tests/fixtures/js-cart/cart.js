export function totalCents(cart) {
  return cart.reduce((total, item) => total + item.cents * item.quantity, 0);
}
