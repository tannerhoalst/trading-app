const WebSocket = require('ws');

// Connect to Pi
const ws = new WebSocket('ws://192.168.68.111:3001/ws');

let candles = new Map();
let historicalReceived = false;

ws.on('open', () => {
    console.log('Connected to Raspberry Pi WebSocket');
});

ws.on('message', (data) => {
    try {
        const msg = JSON.parse(data);
        
        if (msg.type === 'historical') {
            console.log(`\nReceived ${msg.data.length} historical candles`);
            
            // Store all candles in map by time
            msg.data.forEach(c => {
                candles.set(c.candle_open_time, c);
            });
            
            // Convert to array and sort
            const sortedCandles = Array.from(candles.values()).sort((a, b) => a.candle_open_time - b.candle_open_time);
            
            if (sortedCandles.length > 0) {
                // Check first few and last few candles
                console.log('\nFirst 3 candles:');
                sortedCandles.slice(0, 3).forEach(c => {
                    const time = new Date(c.candle_open_time * 1000).toLocaleTimeString();
                    console.log(`  ${time}: O=${c.candle.open.toFixed(2)}, H=${c.candle.high.toFixed(2)}, L=${c.candle.low.toFixed(2)}, C=${c.candle.close.toFixed(2)}`);
                });
                
                console.log('\nLast 3 candles:');
                sortedCandles.slice(-3).forEach(c => {
                    const time = new Date(c.candle_open_time * 1000).toLocaleTimeString();
                    console.log(`  ${time}: O=${c.candle.open.toFixed(2)}, H=${c.candle.high.toFixed(2)}, L=${c.candle.low.toFixed(2)}, C=${c.candle.close.toFixed(2)}`);
                });
                
                // Check for gaps
                console.log('\nChecking for time gaps...');
                let gaps = [];
                for (let i = 1; i < sortedCandles.length; i++) {
                    const prevTime = sortedCandles[i-1].candle_open_time;
                    const currTime = sortedCandles[i].candle_open_time;
                    const diff = currTime - prevTime;
                    
                    if (diff !== 60 && diff > 0) { // Should be 60 seconds apart
                        gaps.push({
                            index: i,
                            prevTime: new Date(prevTime * 1000).toLocaleTimeString(),
                            currTime: new Date(currTime * 1000).toLocaleTimeString(),
                            gapSeconds: diff
                        });
                    }
                }
                
                if (gaps.length > 0) {
                    console.log(`Found ${gaps.length} time gaps:`);
                    gaps.slice(0, 5).forEach(g => {
                        console.log(`  Gap: ${g.gapSeconds}s between ${g.prevTime} and ${g.currTime}`);
                    });
                } else {
                    console.log('No significant time gaps found');
                }
                
                // Check for weird OHLC relationships
                console.log('\nChecking candle integrity...');
                let weird = [];
                sortedCandles.forEach((c, i) => {
                    const candle = c.candle;
                    
                    // Check if high >= low (basic sanity)
                    if (candle.high < candle.low) {
                        weird.push(`Candle ${i}: High (${candle.high}) < Low (${candle.low})`);
                    }
                    
                    // Check if open/close within high/low
                    if (candle.open > candle.high || candle.open < candle.low) {
                        weird.push(`Candle ${i}: Open (${candle.open}) outside H/L range`);
                    }
                    if (candle.close > candle.high || candle.close < candle.low) {
                        weird.push(`Candle ${i}: Close (${candle.close}) outside H/L range`);
                    }
                    
                    // Check for zero or negative values
                    if (candle.open <= 0 || candle.high <= 0 || candle.low <= 0 || candle.close <= 0) {
                        weird.push(`Candle ${i} at ${new Date(c.candle_open_time * 1000).toLocaleTimeString()}: Has zero/negative price`);
                    }
                    
                    // Check for extreme price jumps (more than 1% in a minute)
                    if (i > 0) {
                        const prevCandle = sortedCandles[i-1].candle;
                        const priceChange = Math.abs(candle.close - prevCandle.close) / prevCandle.close;
                        if (priceChange > 0.01) { // 1% change
                            weird.push(`Candle ${i}: Large jump ${(priceChange * 100).toFixed(2)}% from previous`);
                        }
                    }
                });
                
                if (weird.length > 0) {
                    console.log(`Found ${weird.length} integrity issues:`);
                    weird.slice(0, 10).forEach(w => console.log(`  ${w}`));
                } else {
                    console.log('All candles pass integrity checks');
                }
                
                // Check for duplicates
                console.log('\nChecking for duplicate timestamps...');
                const timeCount = new Map();
                sortedCandles.forEach(c => {
                    const t = c.candle_open_time;
                    timeCount.set(t, (timeCount.get(t) || 0) + 1);
                });
                const duplicates = Array.from(timeCount.entries()).filter(([_, count]) => count > 1);
                if (duplicates.length > 0) {
                    console.log(`Found ${duplicates.length} duplicate timestamps:`);
                    duplicates.slice(0, 5).forEach(([time, count]) => {
                        console.log(`  ${new Date(time * 1000).toLocaleTimeString()}: ${count} candles`);
                    });
                } else {
                    console.log('No duplicate timestamps found');
                }
            }
            historicalReceived = true;
        } else if (msg.type === 'candle' && !historicalReceived) {
            // Log first few live candles before historical
            const time = new Date(msg.time * 1000).toLocaleTimeString();
            console.log(`Live candle (pre-historical): ${time} - O=${msg.open?.toFixed(2)}, H=${msg.high?.toFixed(2)}, L=${msg.low?.toFixed(2)}, C=${msg.close?.toFixed(2)}`);
        }
    } catch (error) {
        console.error('Error parsing message:', error.message);
    }
});

ws.on('error', (error) => {
    console.error('WebSocket error:', error);
});

ws.on('close', () => {
    console.log('\nWebSocket connection closed');
    process.exit(0);
});

// Close after 10 seconds
setTimeout(() => {
    console.log('\n\nClosing connection...');
    ws.close();
}, 10000);