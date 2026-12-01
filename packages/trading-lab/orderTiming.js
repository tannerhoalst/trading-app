// All fields are milliseconds. Expiry runs before market events at the same timestamp.
export function orderTiming(created, transport, ack, ttl) {
	return {
		created_ms: created,
		arrival_ms: created + transport,
		ack_ms: created + transport + ack,
		expires_ms: created + ttl,
	};
}

export function executableQuote(quote, order, maxAge) {
	const exchange = quote.exchange_at_ms,
		available = quote.available_at_ms;
	return (
		Number.isSafeInteger(exchange) &&
		Number.isSafeInteger(available) &&
		available >= order.ack_ms &&
		available < order.expires_ms &&
		exchange >= order.arrival_ms &&
		exchange > order.created_ms &&
		exchange <= available &&
		available - exchange <= maxAge
	);
}
