import { encodeChartBar } from '../packages/market-features/wire.js';
import { performance } from 'node:perf_hooks';
import { chartFeatures } from '../packages/market-features/chart.js';
import { PRICE_HISTORY_MINUTES, TIMEFRAMES } from '../packages/market-features/contract.js';
const start = Date.UTC(2026,9,1);
const rows = Array.from({length:PRICE_HISTORY_MINUTES},(_,i)=>({
    candle_open_time:start/1000+i*60,candle:{open:100+i%17,high:120,low:90,close:101+i%17,volume:10},
    trade_delta:{perp:i%13-6,spot:2,complete:true,perp_volume:100,spot_volume:100,trade_count:100},
    open_interest:10000,open_interest_ohlc:{open:10000,high:10000,low:10000,close:10000,coverage_complete:true}
}));
const snapshot={schema_version:2,feature_schema_version:2,symbol:'BTCUSDT',through_sequence:1,journal_hash:'test',as_of_ms:start+rows.length*60000-30000,rows};
const result=[];
for (const timeframe of Object.keys(TIMEFRAMES)) {
    const began=performance.now(); const frame=chartFeatures(snapshot,timeframe); const bytes=Buffer.byteLength(JSON.stringify({...frame,bars:frame.bars.map(encodeChartBar)}));
    result.push({timeframe,elapsed_ms:Math.round(performance.now()-began),bars:frame.bars.length,bytes});
}
console.log(JSON.stringify({node:process.version,rows:rows.length,result,max_rss_mib:Math.round(process.resourceUsage().maxRSS/1024)},null,2));
