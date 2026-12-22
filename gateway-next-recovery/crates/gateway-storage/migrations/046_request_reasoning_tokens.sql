-- Reasoning tokens an upstream splits out of its output count (OpenAI's
-- `completion_tokens_details.reasoning_tokens`). NULL means "did not report",
-- never zero, and rows written before this column existed stay NULL. When a
-- vendor does report it, the figure is already part of `output_tokens` — the
-- column says how much of the output was thinking, not an extra count.
ALTER TABLE requests ADD COLUMN reasoning_tokens INTEGER;
