const WebSocket = require('ws');

const ws = new WebSocket('ws://localhost:3001/ws');

let candles = [];
let historicalReceived = false;

ws.on('open', () => {
    console.log('Connected to WebSocket');
});

ws.on('message', (data) => {
    try {
        const msg = JSON.parse(data);
        
        if (msg.type === 'historical') {
            console.log(`\nReceived ${msg.data.length} historical candles`);
            if (msg.data.length > 0) {
                // Check first few and last few candles
                const first5 = msg.data.slice(0, 5);
                const last5 = msg.data.slice(-5);
                
                console.log('\nFirst 5 candles:');
                first5.forEach(c => {
                    const time = new Date(c.candle_open_time * 1000).toISOString();
                    console.log(`  ${time}: O=${c.candle.open.toFixed(2)}, H=${c.candle.high.toFixed(2)}, L=${c.candle.low.toFixed(2)}, C=${c.candle.close.toFixed(2)}`);
                });
                
                console.log('\nLast 5 candles:');
                last5.forEach(c => {
                    const time = new Date(c.candle_open_time * 1000).toISOString();
                    console.log(`  ${time}: O=${c.candle.open.toFixed(2)}, H=${c.candle.high.toFixed(2)}, L=${c.candle.low.toFixed(2)}, C=${c.candle.close.toFixed(2)}`);
                });
                
                // Check for gaps
                console.log('\nChecking for time gaps...');
                let gaps = [];
                for (let i = 1; i < msg.data.length; i++) {
                    const prevTime = msg.data[i-1].candle_open_time;
                    const currTime = msg.data[i].candle_open_time;
                    const diff = currTime - prevTime;
                    
                    if (diff !== 60) { // Should be 60 seconds apart
                        gaps.push({
                            index: i,
                            prevTime: new Date(prevTime * 1000).toISOString(),
                            currTime: new Date(currTime * 1000).toISOString(),
                            gapSeconds: diff
                        });
                    }
                }
                
                if (gaps.length > 0) {
                    console.log(`Found ${gaps.length} time gaps:`);
                    gaps.slice(0, 10).forEach(g => {
                        console.log(`  Gap at index ${g.index}: ${g.gapSeconds}s between ${g.prevTime} and ${g.currTime}`);
                    });
                } else {
                    console.log('No time gaps found - all candles are 60 seconds apart');
                }
                
                // Check for invalid OHLC values
                console.log('\nChecking for invalid OHLC values...');
                let invalid = [];
                msg.data.forEach((c, i) => {
                    const candle = c.candle;
                    if (candle.high < candle.low || 
                        candle.open < candle.low || 
                        candle.open > candle.high ||
                        candle.close < candle.low ||
                        candle.close > candle.high ||
                        candle.open <= 0 ||
                        candle.high <= 0 ||
                        candle.low <= 0 ||
                        candle.close <= 0) {
                        invalid.push({
                            index: i,
                            time: new Date(c.candle_open_time * 1000).toISOString(),
                            o: candle.open,
                            h: candle.high,
                            l: candle.low,
                            c: candle.close
                        });
                    }
                });
                
                if (invalid.length > 0) {
                    console.log(`Found ${invalid.length} candles with invalid OHLC:`);
                    invalid.slice(0, 5).forEach(inv => {
                        console.log(`  ${inv.time}: O=${inv.o}, H=${inv.h}, L=${inv.l}, C=${inv.c}`);
                    });
                } else {
                    console.log('All OHLC values are valid');
                }
            }
            historicalReceived = true;
        } else if (msg.type === 'candle' && historicalReceived) {
            const time = new Date(msg.time * 1000).toISOString();
            console.log(`Live candle: ${time} - O=${msg.open.toFixed(2)}, H=${msg.high.toFixed(2)}, L=${msg.low.toFixed(2)}, C=${msg.close.toFixed(2)}`);
        }
    } catch (error) {
        console.error('Error parsing message:', error.message);
    }
});

ws.on('error', (error) => {
    console.error('WebSocket error:', error);
});

ws.on('close', () => {
    console.log('WebSocket connection closed');
});

// Keep the script running
setTimeout(() => {
    console.log('\nClosing connection...');
    ws.close();
    process.exit(0);
}, 30000);