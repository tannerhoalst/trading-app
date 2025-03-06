<script>
    import { onMount, onDestroy } from 'svelte';
    import { Chart } from '$lib/trading-charts/chart.js'; 
  
    let canvas;
    let chartInstance;
  
    async function loadCandles() {
      try {
        const response = await fetch('BTCUSDT-aggTrades-2025-02-23_filtered.json');
        if (!response.ok) {
          throw new Error(`HTTP error! status: ${response.status}`);
        }
        const data = await response.json();
  
        // Set candlestick data in the chart instance
        chartInstance.setData(data);
  
        // Map volume data: each data point is mapped to an object with time, volume value, and a color.
        const volumeData = data.map(item => ({
          time: item.time,
          value: item.volume,
          color: item.close >= item.open ? '#4bffb5' : '#ff4976'
        }));
  
        // Pass volume data to the chart instance.
        //chartInstance.setVolumeData(volumeData);
  
        // Re-render the chart
        chartInstance.render();
      } catch (error) {
        console.error("Error loading candle data:", error);
      }
    }
  
    onMount(() => {
      // Instantiate your custom Chart class using the canvas.
      // Pass any candle styling options and reserve space for a right-side price axis.
      chartInstance = new Chart(canvas, {
        candleOptions: {
          // For a physical 1px body, use 1/(window.devicePixelRatio) CSS pixels.
          width: 2 / (window.devicePixelRatio || 1),
          // Set the gap in physical pixels (e.g., 0 for no gap, 1 for a 1px gap).
          gap: 0,
          upColor: "#4AFEB4",
          downColor: "#FE4976",
          wickUpColor: "#828DA1",
          wickDownColor: "#828DA1"
        },
        rightMargin: 40
      });


  
      // Load the candlestick (and volume) data from your JSON file.
      loadCandles();
    });
  
    onDestroy(() => {
      // Perform any cleanup if needed.
      chartInstance = null;
    });
  </script>
  
  <canvas bind:this={canvas} class="w-full h-full"></canvas>
  
  <style>
    /* Ensure the canvas fills its container */
    canvas {
      width: 100%;
      height: 100%;
      display: block;
      background-color: #000101;
    }
  </style>
  