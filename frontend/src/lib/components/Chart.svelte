<script>
  import { onMount, onDestroy } from 'svelte';
  import { Chart } from '$lib/trading-charts/chart.js';

  // Define the moving average function (if needed).
  function movingAverage(data, windowSize) {
    return data.map((d, i, arr) => {
      const start = Math.max(0, i - windowSize + 1);
      const subset = arr.slice(start, i + 1);
      const sum = subset.reduce((acc, pt) => acc + pt.value, 0);
      return {
        time: d.time,
        value: sum / subset.length
      };
    });
  }

  let canvas;
  let chartInstance;

  async function loadCandles() {
    try {
      const response = await fetch('BTCUSDT-aggTrades-2025-02-23_filtered.json');
      if (!response.ok) {
        throw new Error(`HTTP error! status: ${response.status}`);
      }
      const data = await response.json();

      // Set candlestick data.
      chartInstance.setData(data);

      // Map volume data.
      const volumeData = data.map(item => ({
        time: item.time,
        value: item.volume,
        color: '#134965'
      }));
      chartInstance.setVolumeData(volumeData);

      // Set CVD data.
      // (Assuming the data has candlestick fields such as open, high, low, close.)
      let cumulative = 0;
      const cvdData = data.map(item => {
        const open = cumulative;
        cumulative += item.net_volume_delta;
        const close = cumulative;
        return {
          time: item.time,
          open,
          high: Math.max(open, close),
          low: Math.min(open, close),
          close,
          color: '#134965'
        };
      });
      chartInstance.setCvdData(cvdData);

      // (Optional) Set tape speed data.
      /*
      const rawTapeSpeedData = data.map(item => ({
        time: item.time,
        value: item.number_of_trades
      }));
      const smoothedTapeSpeedData = movingAverage(rawTapeSpeedData, 15);
      chartInstance.setTapeSpeedData(smoothedTapeSpeedData);
      */

      // Render the chart.
      chartInstance.render();
    } catch (error) {
      console.error("Error loading candle data:", error);
    }
  }

  onMount(() => {
    chartInstance = new Chart(canvas, {
      candleOptions: {
        width: 1 / (window.devicePixelRatio || 1),
        gap: 0,
        upColor: "#4AFEB4",
        downColor: "#FE4976",
        wickUpColor: "#828DA1",
        wickDownColor: "#828DA1"
      },
      rightMargin: 40
    });
    loadCandles();
  });

  onDestroy(() => {
    chartInstance = null;
  });
</script>

<canvas bind:this={canvas} class="w-full h-full"></canvas>

<style>
  canvas {
    width: 100%;
    height: 100%;
    display: block;
    background-color: #000101;
  }
</style>
