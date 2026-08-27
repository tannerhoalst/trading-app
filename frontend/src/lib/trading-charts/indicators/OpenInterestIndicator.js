import { VisibleRangeLineIndicator } from './VisibleRangeLineIndicator.js';

/** Visible-range aggregate open-interest line using BTC on the Y axis. */
export class OpenInterestIndicator extends VisibleRangeLineIndicator {
	constructor(options = {}) {
		super({
			field: 'openInterest',
			color: '#38bdf8',
			lineWidth: 1.25,
			showMidline: false,
			...options
		});
		this.name = 'Aggregate Open Interest';
	}
}
