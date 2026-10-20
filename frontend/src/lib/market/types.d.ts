/** Millisecond timestamps aligned to candle opens after protocol normalization. */
export interface Candle {
	time: number;
	open: number;
	high: number;
	low: number;
	close: number;
	volume: number;
}

export interface OpenInterestOhlc {
	open: number;
	high: number;
	low: number;
	close: number;
	coverage_complete: boolean;
}

export interface MarketBar extends Candle {
	flowExhaustion?:
		ReturnType<typeof import('../indicators/flowExhaustion.js').flowExhaustion>[number] | null;
	rollingCvd?: ReturnType<typeof import('../indicators/rollingCvd.js').rollingCvd>[number] | null;
	rollingBands?: {
		vwap: number | null;
		bandStd: number | null;
		upperBand: number | null;
		lowerBand: number | null;
		innerUpperBand: number | null;
		innerLowerBand: number | null;
		windowCount: number;
		sampleCount: number;
		partial: boolean;
	} | null;
	bandMoment?: {
		weight: number;
		weighted_price: number;
		weighted_squared: number;
		multiplier: number;
	} | null;
	bandSessionStart?: number | null;
	bandObservedFrom?: number | null;
	bandPartial?: boolean | null;
	bandTime?: number | null;
	openInterest?: number | null;
	openInterestOhlc?: OpenInterestOhlc | null;
	perpDelta?: number | null;
	spotDelta?: number | null;
	perpVolume?: number | null;
	spotVolume?: number | null;
	tradeCount?: number | null;
	deltaComplete?: boolean;
	deltaEndTime?: number;
	perpCvd?: number | null;
	spotCvd?: number | null;
	fundingRate?: number | null;
	fundingVenues?: number;
	liquidations?: number | null;
	longLiquidations?: number | null;
	shortLiquidations?: number | null;
	liquidationVenues?: number;
	liquidationPartial?: boolean;
	vwap?: number | null;
	bandStd?: number | null;
	upperBand?: number | null;
	lowerBand?: number | null;
	innerUpperBand?: number | null;
	innerLowerBand?: number | null;
}

export type LivePatch = Partial<MarketBar> & Pick<MarketBar, 'time'>;
export interface ChartChange {
	kind: 'replace' | 'update';
	bars: MarketBar[];
}
