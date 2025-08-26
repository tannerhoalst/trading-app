/** @type {import('@sveltejs/kit').Handle} */
export async function handle({ event, resolve }) {
	const response = await resolve(event);
	
	// Set Content Security Policy
	response.headers.set(
		'Content-Security-Policy',
		[
			"default-src 'self'",
			"script-src 'self' 'unsafe-inline'",
			"style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net",
			"font-src 'self' https://cdn.jsdelivr.net", 
			"img-src 'self' data:",
			"connect-src 'self' ws://localhost:* wss://localhost:* ws://raspberrypi.local:* wss://raspberrypi.local:* ws://100.* wss://100.*",
			"frame-ancestors 'none'",
			"base-uri 'self'",
			"form-action 'self'"
		].join('; ')
	);
	
	return response;
}