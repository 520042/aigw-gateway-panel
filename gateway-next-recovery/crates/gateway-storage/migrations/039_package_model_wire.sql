-- The request wire a package model speaks.
--
-- A Magpie/OpenCode provider declares its request shape with the AI SDK package
-- in `api.npm`. Most declare `@ai-sdk/openai-compatible` and take the gateway's
-- OpenAI-shaped body; some, Kiro among them, are written for
-- `@ai-sdk/anthropic` and only answer `/messages` with an Anthropic body. The
-- gateway used to send one shape to every package, so those connections synced
-- their catalogue and then failed every chat with a 404 from the plugin.
--
-- Kept beside the model rather than on the connection because a provider may mix
-- wires (an image model beside chat models). A missing row is the default:
-- OpenAI-compatible, exactly the behaviour before this table existed.
CREATE TABLE package_model_wires (
    connection_id TEXT NOT NULL,
    model TEXT NOT NULL,
    wire TEXT NOT NULL,
    PRIMARY KEY (connection_id, model)
);
