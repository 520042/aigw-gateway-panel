-- Prompt-cache counters, as the upstream reported them.
--
-- `cache_read_tokens` is what the upstream served from its own prompt cache
-- (OpenAI's `prompt_tokens_details.cached_tokens`, Anthropic's
-- `cache_read_input_tokens`). `cache_write_tokens` is what it wrote into that
-- cache (Anthropic's `cache_creation_input_tokens`; OpenAI-compatible upstreams
-- report nothing, so the column stays NULL).
--
-- `prompt_includes_cache` records the reporting convention, because the two
-- families disagree: OpenAI's `prompt_tokens` already counts cached tokens,
-- Anthropic's `input_tokens` does not. A hit rate computed without that
-- distinction would count the same tokens twice on one family and once on the
-- other. NULL means the upstream reported no cache figures at all.
ALTER TABLE requests ADD COLUMN cache_read_tokens INTEGER;
ALTER TABLE requests ADD COLUMN cache_write_tokens INTEGER;
ALTER TABLE requests ADD COLUMN prompt_includes_cache INTEGER;
