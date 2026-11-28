For the next phase, I would build deterministic replay, a realistic execution simulator, simple benchmark models, and shadow decision logging first. Then evaluate reinforcement learning and ensembles against those benchmarks. Order reconciliation, accounting, independent risk limits, and kill switches must precede autonomous execution.





can you help me update the open interest indicator. 

instead of using a white line, i want green candles going up a midpoint line that represents 0. 
so if the open interest increases for that candle it would have a green candle going up. and if the open interest decreases for that candle it would have a red candle going down. but they both start at the same midpoint line. 

currently the background shading for the open interest indicator is based on the spot vs perp CVD imbalance. i want to keep that background shading, but transfer it to the funding rate indicator instead. 

then , we want to update the background color of the open interest indicator so that it is based on the z score of the open interest for the rolling window range we are using. (1440). this z score background should basically work the same as the z score background for the CVD and spot imbalance. 








can you help me make it so that the cvd imbalance also adds conibase and craken spot and perp cvd as well? and include coinbase and kraken in the aggregate open interest, and the aggregate funding rate calculations? basically every there is aggregate spot, OI, perp, etc. also please include kraken and coinbase as well now please. please let me know if there will be any issues with the historical data when adding these, etc.







can we also make it so tha the volume weighted rolling deviation bands we have are not just weighted by from binance volume, but the perp volume of every exchange?

im thinking it should take the high, low, close data from each eachange (for each candle), and weigh it by the exchange's perp volume for the candle. and that should be how we determine the high, low, and close for each candle. and then for the volume normalization part of the formula, it should multiply each candle by the total volume accross all the perp exchanges for that candle, and then divide it by the total cummulative volume. 

do you think this is the optimal way to do that? if so, please implement that

lets also remove the red and blue vwap from the rolling deviation bands frontned and backend... i dont think this vwap line give a good signal, and they seem kinda unhelpful and unnecessary for now. 





