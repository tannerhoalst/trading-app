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
	closed?: boolean | null;
	hurstExponent?: number | null;
	candleRevision?: number;
	tradeRevision?: number;
	rollingCvd?: { score: number | null; partial: boolean } | null;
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
	openInterestZScore?: number | null;
	openInterestOhlc?: OpenInterestOhlc | null;
	perpDelta?: number | null;
	spotDelta?: number | null;
	perpVolume?: number | null;
	spotVolume?: number | null;
	tradeCount?: number | null;
	deltaComplete?: boolean;
	deltaEndTime?: number;
	fundingRate?: number | null;
	fundingVenues?: number;
}

export type LivePatch = Partial<MarketBar> & Pick<MarketBar, 'time'>;
export interface ChartChange {
	kind: 'replace' | 'patch';
	removed?: number[];
	bars: MarketBar[];
}
