import { TRADE_DELTA_FIELDS } from '../indicators/rollingCvd.js';

export const FUNDING_FIELDS = ['fundingRate', 'fundingVenues'];

export const HISTORICAL_INDICATOR_FIELDS = [
	...TRADE_DELTA_FIELDS,
	'openInterest',
	'openInterestOhlc'
];
