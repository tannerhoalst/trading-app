/**
 * volume.js
 *
 * This module handles rendering volume bars.
 * You can configure the bar width (in CSS pixels), the gap (specified as an integer number of physical pixels),
 * and the colors for up/down volume.
 */
export class VolumeChart {
    /**
     * @param {Object} options - Options for rendering volume.
     * @param {number} options.barWidth - The width of each volume bar (in CSS pixels).
     *                                    For example, 1/(devicePixelRatio) if you want 1 physical pixel.
     * @param {number} [options.gap=0] - The gap between bars, specified as an integer (in physical pixels).
     * @param {string} options.upColor - Color for volume when the corresponding candle is up.
     * @param {string} options.downColor - Color for volume when the corresponding candle is down.
     */
    constructor(options = {}) {
      this.options = {
        barWidth: options.barWidth || 1,
        gap: options.gap !== undefined ? options.gap : 0,
        upColor: options.upColor || "#4bffb5",
        downColor: options.downColor || "#ff4976",
      };
    }
  
    /**
     * Renders the volume chart.
     *
     * @param {CanvasRenderingContext2D} ctx - The canvas drawing context.
     * @param {Array} volumeData - Array of volume objects (each with { time, value, color }).
     * @param {number} xOrigin - The x-origin of the volume panel (in CSS pixels).
     * @param {number} yOrigin - The y-origin of the volume panel (in CSS pixels).
     * @param {number} panelWidth - The width of the volume panel (in CSS pixels).
     * @param {number} panelHeight - The height of the volume panel (in CSS pixels).
     * @param {number} panTimeOffset - The horizontal pan offset (in CSS pixels).
     * @param {number} dpr - Device pixel ratio.
     */
    render(ctx, volumeData, xOrigin, yOrigin, panelWidth, panelHeight, panTimeOffset, dpr) {
      if (!volumeData.length) return;
  
      // Determine the maximum volume for scaling.
      const volumeMax = volumeData.reduce((max, v) => Math.max(max, v.value), 0);
      // Convert the gap from physical pixels to CSS pixels.
      const gapCss = this.options.gap / dpr;
      const barWidth = this.options.barWidth;
      
      // Render each volume bar sequentially.
      for (let i = 0; i < volumeData.length; i++) {
        const vol = volumeData[i];
        // Compute xCenter sequentially.
        const xCenter = xOrigin + i * (barWidth + gapCss) + barWidth / 2 + panTimeOffset;
        // Scale volume so that the maximum volume fills the panel height.
        const barHeight = volumeMax > 0 ? (vol.value / volumeMax) * panelHeight : 0;
        // Compute the left coordinate of the bar.
        const xBar = xCenter - barWidth / 2;
        // Draw the bar from the bottom of the panel upward.
        const yBar = yOrigin + panelHeight - barHeight;
        // Use the provided color (or fall back to the upColor).
        ctx.fillStyle = vol.color || this.options.upColor;
        ctx.fillRect(xBar, yBar, barWidth, barHeight);
      }
    }
  }
  