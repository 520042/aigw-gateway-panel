-- Long-context prices.
--
-- models.dev marks a second set of rates for requests over 200k tokens
-- (`cost.context_over_200k`). Without them a 300k-token request is priced at the
-- base rate and the recorded cost understates the bill by the margin the vendor
-- charges for the long context. The column holds that second set as JSON
-- (input/output/cache_read/cache_write), NULL when the source prices one rate.
ALTER TABLE model_prices ADD COLUMN over_200k TEXT;
