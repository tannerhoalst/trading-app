import { TRADE_DELTA_FIELDS } from '../indicators/rollingCvd.js';

export const DERIVATIVE_FIELDS = [
	'fundingRate',
	'fundingVenues',
	'premiumIndex',
	'premiumSamples',
	'premiumVenues',
	'premiumComponents',
	'premiumCoverageChanged',
	'liquidations',
	'longLiquidations',
	'shortLiquidations',
	'liquidationVenues',
	'liquidationPartial'
];

export const HISTORICAL_INDICATOR_FIELDS = [
	...TRADE_DELTA_FIELDS,
	'openInterest',
	'openInterestOhlc',
	'perpCvd',
	'spotCvd'
];
