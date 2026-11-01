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
	premiumIndex?: number | null;
	premiumSamples?: number;
	premiumVenues?: number;
	premiumComponents?: Array<{
		mark_price: number;
		index_price: number;
		mark_time: number;
		index_time: number;
		open_interest: number;
		open_interest_time: number;
		premium: number;
	} | null>;
	premiumCoverageChanged?: boolean;
	premiumIntervalMs?: number;
	liquidations?: number | null;
	longLiquidations?: number | null;
	shortLiquidations?: number | null;
	liquidationVenues?: number;
	liquidationPartial?: boolean;
}

export type LivePatch = Partial<MarketBar> & Pick<MarketBar, 'time'>;
export interface ChartChange {
	kind: 'replace' | 'update';
	bars: MarketBar[];
}
