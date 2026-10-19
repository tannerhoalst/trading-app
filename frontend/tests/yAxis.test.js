import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.window ??= { devicePixelRatio: 1 };

const { YAxis } = await import('../src/lib/chart/renderers/YAxis.js');

function renderLineDashes(showCurrentLine, devicePixelRatio = 1) {
	const lineDashes = [];
	const rectangles = [];
	const moves = [];
	const strokeWidths = [];
	const context = {
		fillStyle: '',
		font: '',
		lineWidth: 1,
		strokeStyle: '',
		textAlign: '',
		textBaseline: '',
		beginPath() {},
		clip() {},
		closePath() {},
		fill() {},
		fillRect() {},
		fillText() {},
		lineTo(x, y) {
			moves.push(['lineTo', x, y]);
		},
		moveTo(x, y) {
			moves.push(['moveTo', x, y]);
		},
		rect(...values) {
			rectangles.push(values);
		},
		restore() {},
		save() {},
		setLineDash(dashes) {
			lineDashes.push([...dashes]);
		},
		stroke() {
			strokeWidths.push(this.lineWidth);
		}
	};
	const axis = new YAxis({ initialMin: 60_000, initialMax: 70_000 });
	axis.dpr = devicePixelRatio;
	axis.setCurrentValue(65_000);
	axis.render(context, 500, 0, 80, 400, {
		showGrid: false,
		showCurrentValue: true,
		showCurrentLine,
		gridWidth: 500,
		formatOptions: { isPrice: true }
	});
	return { lineDashes, rectangles, moves, strokeWidths };
}

test('last-price line is only drawn when its indicator is enabled', () => {
	const disabled = renderLineDashes(false);
	assert.equal(
		disabled.lineDashes.some((dashes) => dashes.join(',') === '4,4'),
		false
	);

	const enabled = renderLineDashes(true);
	assert.ok(enabled.lineDashes.some((dashes) => dashes.join(',') === '4,4'));
	assert.deepEqual(enabled.rectangles[0], [0, 0, 500, 400]);
	assert.ok(enabled.moves.some((move) => move[0] === 'moveTo' && move[1] === 0));
	assert.ok(enabled.moves.some((move) => move[0] === 'lineTo' && move[1] === 500));
	assert.equal(enabled.strokeWidths[0], 1);

	const highDpi = renderLineDashes(true, 2);
	assert.equal(highDpi.strokeWidths[0], 0.5);
});

test('ENA prices retain five decimals while Bitcoin retains two', () => {
	const axis = new YAxis({ priceDecimals: 5 });
	assert.equal(axis.formatValue(0.18735, { isPrice: true }), '0.18735');
	assert.notEqual(
		axis.formatValue(0.18735, { isPrice: true }),
		axis.formatValue(0.18736, { isPrice: true })
	);
	axis.priceDecimals = 2;
	assert.equal(axis.formatValue(67234.56, { isPrice: true }), '67,234.56');
});
