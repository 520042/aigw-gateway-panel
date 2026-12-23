import { readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const ref = name => ({ $ref: `#/components/schemas/${name}` });
const object = (properties, required = []) => ({ type: 'object', additionalProperties: false, ...(required.length ? { required } : {}), properties });
const toolName = { type: 'string', pattern: '^[A-Za-z0-9_-]{1,64}$' };
const toolId = { type: 'string', pattern: '^[A-Za-z0-9_-]{1,128}$' };
const text = { type: 'string' };
const messageName = { ...toolName, description: 'Optional non-null name; not accepted on tool result messages.' };
const schemas = {
  ErrorBody: {type:'object',required:['error'],properties:{error:{type:'object',required:['code','message','request_id','retryable'],properties:{code:{type:'string'},message:{type:'string'},request_id:{type:'string'},retryable:{type:'boolean'}}}}},
  LocalizedText: object({ default: text, translations: { type: 'object', additionalProperties: text, default: {} } }, ['default']),
  FieldKind: { description: 'Serde externally tagged FieldKind: unit variants are strings; select is an object, not a kind/options pair.', oneOf: [{ enum: ['text', 'url', 'secret', 'number', 'boolean'] }, object({ select: object({ options: { type: 'array', minItems: 1, items: { type: 'string', minLength: 1 } } }, ['options']) }, ['select'])] },
  FieldSchema: object({ id: text, label: ref('LocalizedText'), kind: ref('FieldKind'), required: { type: 'boolean', default: false }, sensitive: { type: 'boolean', default: false }, description: { anyOf: [ref('LocalizedText'), { type: 'null' }] }, binding: { enum: ['base_url', 'secret', 'allow_private'], description: 'Bounded host binding to an existing SourceInput slot. Unknown bindings are rejected; no arbitrary credential/config map.' } }, ['id', 'label', 'kind']),
  AuthSchema: object({ fields: { type: 'array', items: ref('FieldSchema'), default: [] } }),
  SourceSchema: object({ fields: { type: 'array', items: ref('FieldSchema'), default: [] } }),
  ResponseFieldMap: { ...object(Object.fromEntries(['choices', 'content', 'finish_reason', 'prompt_tokens', 'completion_tokens', 'total_tokens'].map(key => [key, { type: 'string', maxLength: 256, pattern: '^(?:/[A-Za-z0-9_-]+){1,8}(?![\\s\\S])' }])), ['choices', 'content', 'finish_reason']), description: 'For non-streaming JSON on first-party OpenAI-compatible descriptors without tools or a built-in adapter. choices and counters are read from the response root; content and finish_reason from each choice. Only known completion slots are emitted; SSE and package replies are not mapped.' },
  ProtocolProfile: { ...object({
    chat_path: text, models_path: text,
    models_shape: { enum: ['open_ai_data', 'models_array', 'data_array', 'categories', 'chat_display_name'] },
    models_tolerant: { type: 'boolean' },
    auth_placement: { enum: ['bearer', 'header', 'cookie', 'basic', 'none'], default: 'bearer' },
    auth_header: { type: ['string', 'null'] }, api_version_header: { type: ['string', 'null'] }, api_version: { type: ['string', 'null'] },
    request_fields: object({ ...Object.fromEntries(['model', 'messages', 'stream', 'max_tokens', 'temperature', 'tools', 'tool_choice'].map(key => [key, { type: ['string', 'null'] }])), fixed: { type: 'object', additionalProperties: text } }),
    response_fields: ref('ResponseFieldMap'),
    fixed_headers: { type: 'object', additionalProperties: text }, builtin_id: text,
    signing: { type: 'object', description: 'Signing recipe; validated by the host.' },
    auto_approve_remote_actions: { const: false },
  }, ['chat_path', 'models_path']), description: 'Relative paths only; scheme/host/port stay in the configured base URL. Header placement requires auth_header; other placements prohibit a non-null auth_header. API version name/value must be set together. Rust validates paths, header safety and these relationships.' },
  Plugin: {type:'object',required:['id','version','api_version','name','adapter_kind','chat','streaming','tool_calling','built_in'],properties:{id:{type:'string'},version:{type:'string'},api_version:{type:'integer'},name:{type:'string'},description:{type:['string','null']},adapter_kind:{type:'string'},chat:{type:'boolean'},embeddings:{type:'boolean'},streaming:{type:'boolean'},tool_calling:{type:'boolean'},vision:{type:'boolean'},built_in:{type:'boolean'},manifest:{type:['string','null'],description:'Manifest file name only; absolute host paths are not exposed.'},name_i18n:ref('LocalizedText'),description_i18n:{anyOf:[ref('LocalizedText'),{type:'null'}]},auth_schema:ref('AuthSchema'),source_schema:ref('SourceSchema'),protocol_profile:ref('ProtocolProfile'),runnable:{type:'boolean'},unavailable_reason:{type:['string','null']}},description:'Additive localized schemas, protocol profile and host execution availability. Older summary clients may ignore them. Metadata contains no credential values; runnable is host support, not a live upstream health result.'},
  PluginList: {type:'object',required:['plugins','skipped'],properties:{plugins:{type:'array',items:{$ref:'#/components/schemas/Plugin'}},skipped:{type:'array',items:{type:'object',required:['manifest','code'],properties:{manifest:{type:'string'},code:{type:'string',description:'Stable reason code; manifest contents are never echoed.'}}}}}},
  AccessKey: {type:'object',required:['id','label','prefix','enabled','created_at'],properties:{id:{type:'string'},label:{type:'string'},prefix:{type:'string'},enabled:{type:'boolean'},created_at:{type:'integer'}}},
  SubscriptionAccount: {type:'object',additionalProperties:false,required:['id','platform','name','status','expires_at','last_refresh_at','last_refresh_error','linked_sources','linked_source_ids','created_at','updated_at'],properties:{id:{type:'string'},platform:{enum:['oauth2','static_token','claude_code'],description:'Connector kind of the stored account. claude_code appears only for accounts created through the preset authorization flow, never by entering a credential.'},name:{type:'string'},status:{enum:['active','expiring','expired','invalid','unknown']},expires_at:{type:['integer','null']},last_refresh_at:{type:['integer','null']},last_refresh_error:{type:['string','null']},linked_sources:{type:'integer',minimum:0},linked_source_ids:{type:'array',items:{type:'string'}},created_at:{type:'integer'},updated_at:{type:'integer'}},description:'Subscription account metadata. Credential bytes live only in the encrypted vault and are never returned.'},
  SubscriptionInput: {type:'object',additionalProperties:false,required:['platform','name','credential'],properties:{platform:{enum:['oauth2','static_token'],description:'Connector kind accepted by this write endpoint, which takes a credential: a generic OAuth2 endpoint the user names explicitly, or a static credential with known expiry. Preset platforms such as claude_code are rejected here (USE_PLATFORM_AUTHORIZATION) because they are created only through their own authorization flow.'},name:{type:'string',maxLength:120},allow_private:{type:'boolean',default:false},credential:{oneOf:[{type:'object',additionalProperties:false,required:['kind','token_endpoint','client_id','refresh_token'],properties:{kind:{const:'oauth2'},token_endpoint:{type:'string',format:'uri'},client_id:{type:'string'},client_secret:{type:['string','null'],writeOnly:true},refresh_token:{type:'string',writeOnly:true},scope:{type:['string','null']}}},{type:'object',additionalProperties:false,required:['kind','token'],properties:{kind:{const:'static_token'},token:{type:'string',writeOnly:true},expires_at:{type:['integer','null']}}}]}}},
  ModelRoute: {type:'object',additionalProperties:false,required:['alias','source_id','model','last_used_at','targets'],properties:{alias:{type:'string',description:'Stable model name an agent calls; authoritative for exactly one upstream target.'},source_id:{type:'string'},model:{type:'string'},last_used_at:{type:['integer','null']},targets:{type:'array',minItems:1,description:'The chain in the order it will be tried; entry 0 repeats source_id/model.',items:ref('ModelRouteTarget')}}},
  ModelCatalogueModel: {type:'object',additionalProperties:false,required:['model','display_name','owned_by','context_window','max_output_tokens','modalities','reasoning','free','status','in_groups'],properties:{model:{type:'string'},display_name:{type:['string','null']},owned_by:{type:['string','null']},context_window:{type:['integer','null']},max_output_tokens:{type:['integer','null']},modalities:{type:'array',items:{type:'string'}},reasoning:{type:'boolean'},free:{type:'boolean'},status:{type:'string'},in_groups:{type:'array',items:{type:'object',required:['name','position'],properties:{name:{type:'string'},position:{type:'integer'}}}}}},
  ModelCatalogueConnection: {type:'object',additionalProperties:false,required:['id','provider_id','display_name','enabled','capabilities','models'],properties:{id:{type:'string'},provider_id:{type:'string'},display_name:{type:'string'},enabled:{type:'boolean'},capabilities:{type:'array',items:{type:'string'}},models:{type:'array',items:ref('ModelCatalogueModel')}}},
  ModelCatalogue: {type:'object',additionalProperties:false,required:['connections'],properties:{connections:{type:'array',items:ref('ModelCatalogueConnection')}}},
  FoundGroup: {type:'object',additionalProperties:false,required:['name','model','ref','providers','members'],properties:{name:{type:'string'},model:{type:'string'},ref:{type:'string'},providers:{type:'integer'},members:{type:'array',items:{type:'object',additionalProperties:false,required:['source_id','model','display_name','provider_id'],properties:{source_id:{type:'string'},model:{type:'string'},display_name:{type:'string'},provider_id:{type:'string'}}}}}},
  FoundGroups: {type:'object',additionalProperties:false,required:['on','groups'],properties:{on:{type:'boolean'},groups:{type:'array',items:ref('FoundGroup')},skip:{type:'array',items:{type:'string'},description:'Provider ids kept out of every found group.'},off:{type:'array',items:{type:'string'},description:'Found group names the operator switched off.'},skippable:{type:'array',items:{type:'object',additionalProperties:false,required:['id','name','skipped'],properties:{id:{type:'string'},name:{type:'string'},skipped:{type:'boolean'}}}}}},
  ModelRouteTarget: {type:'object',additionalProperties:false,required:['source_id','model'],properties:{source_id:{type:'string'},model:{type:'string'}}},
  KeyCreated: {type:'object',required:['key','token'],properties:{key:{$ref:'#/components/schemas/AccessKey'},token:{type:'string',description:'Only returned at creation/rotation'}}},
  FunctionDefinition: object({ name: toolName, description: text, parameters: { type: 'object', additionalProperties: true, description: 'Opaque provider JSON Schema object; all nested keywords are preserved, not validated or executed by the gateway.' }, strict: { type: 'boolean' } }, ['name']),
  ToolDefinition: object({ type: { const: 'function' }, function: ref('FunctionDefinition') }, ['type', 'function']),
  FunctionCall: object({ name: toolName, arguments: { type: 'string', description: 'Opaque JSON-encoded argument string; never parsed, rewritten or executed by the gateway. Maximum 64 KiB UTF-8.' } }, ['name', 'arguments']),
  ToolCall: object({ id: toolId, type: { const: 'function' }, function: ref('FunctionCall') }, ['id', 'type', 'function']),
  NamedToolChoice: object({ type: { const: 'function' }, function: object({ name: toolName }, ['name']) }, ['type', 'function']),
  ToolChoice: { oneOf: [{ enum: ['none', 'auto', 'required'] }, ref('NamedToolChoice')], description: 'Optional but not null. auto/required require tools; a named choice must match a supplied definition. none is allowed without tools.' },
  ContentPart: { oneOf: [
    object({ type: { const: 'text' }, text: { type: 'string', maxLength: 1048576 } }, ['type', 'text']),
    object({ type: { const: 'image_url' }, image_url: object({ url: { type: 'string', maxLength: 6291456 }, detail: { enum: ['auto', 'low', 'high'] } }, ['url']) }, ['type', 'image_url']),
  ], description: 'One part of a multi-part user turn. Only text and image references are represented: the gateway transmits them, and never fetches, decodes or stores an image. An unknown part kind is rejected with UNSUPPORTED_CONTENT_PART rather than dropped.' },
  AgentPreviewInput: object({ base_url: { type: ['string', 'null'], description: 'Where the agent reaches this gateway; defaults to the console origin.' }, model: { type: ['string', 'null'], description: 'A model id from the gateway catalogue; omitted means connection keys only.' } }),
  AgentApplyInput: object({ confirm: { const: true }, paths_hash: { type: 'string', description: 'The previewed key-set hash. A different set is refused with AGENT_PREVIEW_STALE.' }, base_url: { type: ['string', 'null'] }, model: { type: ['string', 'null'] } }, ['confirm', 'paths_hash']),
  AgentRestoreInput: object({ confirm: { const: true } }, ['confirm']),
  ChatMessage: {
    ...object({ role: { enum: ['system', 'developer', 'user', 'assistant', 'tool'] }, content: { oneOf: [{ type: ['string', 'null'] }, { type: 'array', minItems: 1, maxItems: 32, items: ref('ContentPart') }] }, name: messageName, tool_calls: { type: 'array', minItems: 1, maxItems: 128, items: ref('ToolCall') }, tool_call_id: toolId }, ['role']),
    oneOf: [
      { properties: { role: { enum: ['system', 'developer', 'user', 'assistant'] }, content: text, tool_calls: false, tool_call_id: false }, required: ['content'] },
      { properties: { role: { const: 'assistant' }, tool_call_id: false }, required: ['tool_calls'] },
      { properties: { role: { const: 'tool' }, content: text, name: false, tool_calls: false }, required: ['content', 'tool_call_id'] },
      { properties: { role: { const: 'user' }, content: { type: 'array', minItems: 1, maxItems: 32, items: ref('ContentPart') }, tool_calls: false, tool_call_id: false }, required: ['content'] },
    ],
    description: 'Text content is required for system/developer/user, assistant without tool_calls, and tool results (empty string allowed); a user turn may instead carry a non-empty part array. Only assistant with nonempty tool_calls may omit content or use null; absent, null and text are preserved distinctly. Optional name/tool_calls/tool_call_id never accept null. Tool results require tool_call_id and prohibit name/tool_calls. Rust additionally requires each result to answer a pending call exactly once, all pending calls resolved before a later non-tool message, globally unique call ids and at most 128 calls total. An assistant tool-call message may end the request without results.',
  },
  ChatRequest: { ...object({ model: { type: 'string', minLength: 1, description: 'Use model@source-id to select a source explicitly. Rust rejects whitespace-only names and enforces a 400-byte UTF-8 maximum.' }, messages: { type: 'array', minItems: 1, maxItems: 256, items: ref('ChatMessage') }, stream: { type: 'boolean', default: false }, temperature: { type: ['number', 'null'], minimum: 0, maximum: 2 }, max_tokens: { type: ['integer', 'null'], minimum: 1, maximum: 4294967295 }, tools: { type: 'array', minItems: 1, maxItems: 128, items: ref('ToolDefinition') }, tool_choice: ref('ToolChoice') }, ['model', 'messages']), description: 'OpenAI-compatible text, image-reference and function-tool transport only, never tool execution. tools/tool_choice may be absent but not null; max_tokens/temperature may be absent or null. Unknown transport properties are rejected at every level except the opaque parameters schema object. Rust also checks unique definition names, tool-choice references, call/result sequence, 64 KiB per parameters object/arguments string, and a 2 MiB serialized request bound; HTTP JSON extraction has a separate 1 MiB body limit. These byte and cross-message constraints are not fully expressed by this structural schema.' },
  Usage: {type:'object',required:['input_tokens','output_tokens','total_tokens'],properties:{...Object.fromEntries(['input_tokens','output_tokens','total_tokens','cache_read_tokens','cache_write_tokens'].map(k=>[k,{type:['integer','null']}])),prompt_includes_cache:{type:'boolean',description:'True when input_tokens already counts the cached prompt tokens (OpenAI-compatible families); false when it counts only uncached input (Anthropic). cache_read_tokens null means the upstream reported no cache figures.'}}},
  RequestSkip: {type:'object',required:['request_id','position','source_id','account_id','reason','created_at'],properties:{request_id:{type:'string'},position:{type:'integer',minimum:0},source_id:{type:'string'},account_id:{type:'string'},reason:{type:'string',description:'Stable reason the candidate was not tried, e.g. account_cooling.'},created_at:{type:'integer'}}},
  RequestAttempt: {type:'object',required:['request_id','position','source_id','account_id','model','status','status_code','error_code','duration_ms','created_at'],properties:{request_id:{type:'string'},position:{type:'integer',minimum:0},source_id:{type:'string'},account_id:{type:['string','null'],description:'Opaque Vault account id, never an email or token.'},model:{type:'string'},status:{enum:['success','error']},status_code:{type:'integer'},error_code:{type:['string','null']},duration_ms:{type:'integer',minimum:0},created_at:{type:'integer'}}},
  RequestRecord: {type:'object',required:['id','source_id','model','key_id','status','status_code','stream','duration_ms','usage','created_at'],properties:{id:{type:'string'},source_id:{type:'string'},model:{type:'string'},key_id:{type:['string','null'],description:'Opaque client key id that issued the request; null for admin-console calls and verification probes. Never the token.'},status:{enum:['success','error','cancelled','running']},status_code:{type:'integer'},error_code:{type:['string','null']},stream:{type:'boolean'},ttfb_ms:{type:['integer','null']},duration_ms:{type:'integer'},usage:{$ref:'#/components/schemas/Usage'},created_at:{type:'integer'}}},
  Health: {type:'object',additionalProperties:false,required:['version','mode','database','encryption','connections','enabled_connections','legacy_sources_retired','requests','plugins','skipped_plugins','admin_auth_required','data_auth_required','limitations'],properties:Object.fromEntries([['version',{type:'string'}],['mode',{type:'string'}],['database',{type:'string'}],['encryption',{type:'string'}],...['connections','enabled_connections','requests','plugins','skipped_plugins'].map(k=>[k,{type:'integer'}]),...['legacy_sources_retired','admin_auth_required','data_auth_required'].map(k=>[k,{type:'boolean'}]),['limitations',{type:'array',items:{type:'string'}}]])},
  RetirementPreview: {type:'object',additionalProperties:false,required:['legacy_present','legacy','connections','accounts'],properties:{legacy_present:{type:'boolean'},legacy:{type:'object',additionalProperties:false,required:['sources','enabled_sources','source_models','source_accounts','source_account_models','source_adjustments','verification_batches','aliases','alias_legacy_targets','group_legacy_members','free_legacy_members','requests'],properties:Object.fromEntries(['sources','enabled_sources','source_models','source_accounts','source_account_models','source_adjustments','verification_batches','aliases','alias_legacy_targets','group_legacy_members','free_legacy_members','requests'].map(k=>[k,{type:'integer',minimum:0}]))},connections:{type:'object',additionalProperties:false,required:['total','enabled','with_credential','models'],properties:Object.fromEntries(['total','enabled','with_credential','models'].map(k=>[k,{type:'integer',minimum:0}]))},accounts:{type:'object',additionalProperties:false,required:['total','bound_to_connections','bound_to_legacy_sources'],properties:Object.fromEntries(['total','bound_to_connections','bound_to_legacy_sources'].map(k=>[k,{type:'integer',minimum:0}]))}},description:'Read-only counts of retained legacy rows. No credential, ciphertext, account id or model name is returned.'},
  InstalledPackage: {type:'object',required:['id','package','version','integrity','sha256','size_bytes','installed_at','active','disabled_at','status','manifest','files','runnable','blocked_reason'],properties:{id:{type:'string'},package:{type:'string'},version:{type:'string'},integrity:{type:'string',description:'SRI sha512 value the downloaded tarball was checked against.'},sha256:{type:'string'},size_bytes:{type:'integer',minimum:0},installed_at:{type:'integer'},active:{type:'boolean'},disabled_at:{type:['integer','null']},status:{enum:['installed','enabled','disabled']},manifest:{type:'object',description:'Allowlisted package.json summary: name, version, kind, provider_ids, has_install_scripts, os/cpu. The raw manifest is never executed.'},files:{type:'array',items:{type:'string'}},runnable:{type:'boolean',description:'True when the isolated provider host can execute this package. A fact about the host binary, not a promise that the vendor accepts the credential.'},blocked_reason:{type:['string','null'],description:'PROVIDER_HOST_UNAVAILABLE when the host cannot run; null otherwise. Capability scope is reported per market entry, not here.'}}}
};
schemas.ProviderConnection = {
  type: 'object',
  additionalProperties: false,
  required: ['id','provider_id','display_name','site','implementation_kind','implementation_id','package_name','package_version','package_sha256','execution_fingerprint','base_url','allow_private','auth_kind','credential_ref','capabilities','enabled','checkin_enabled','status','last_error','revision','created_at','updated_at'],
  properties: {
    id: { type: 'string', description: 'Stable connection id; routes target (connection_id, upstream_model), never a provider name alone.' },
    provider_id: { type: 'string' },
    display_name: { type: 'string' },
    site: { type: ['string','null'], description: 'Site/variant within one Provider; same-named sites on different Providers never share a binding.' },
    implementation_kind: { enum: ['first_party','package'] },
    implementation_id: { type: ['string','null'], description: 'First-party implementation id; null for package connections.' },
    package_name: { type: ['string','null'] },
    package_version: { type: ['string','null'] },
    package_sha256: { type: ['string','null'], description: 'Content digest of the exact installed artefact.' },
    execution_fingerprint: { type: ['string','null'], description: 'Fingerprint of the host execution contract the package was tested against.' },
    base_url: { type: ['string','null'], format: 'uri' },
    allow_private: { type: 'boolean', description: 'Explicit opt-in for a loopback/private base URL; never inferred.' },
    auth_kind: { enum: ['none','api_key','oauth','device','cookie','static_token'], description: 'Credential shape metadata only; no credential bytes are returned.' },
    credential_ref: { type: ['string','null'], description: 'Opaque Vault account reference; never a token, cookie or secret.' },
    capabilities: { type: 'array', uniqueItems: true, items: { enum: ['chat','stream','tools','models','auth','usage','checkin','middleware','hooks','page','agent','search','tool'] }, description: 'Capabilities explicitly approved by the operator. Empty means none; installation alone grants nothing.' },
    enabled: { type: 'boolean' },
    checkin_enabled: { type: 'boolean', description: 'Whether the background check-in loop visits this connection. Manual check-in ignores it.' },
    status: { enum: ['unconfigured','ready','disabled'], description: 'Configuration status only; not a live upstream health or routing verdict.' },
    last_error: { type: ['string','null'] },
    revision: { type: 'integer' },
    created_at: { type: 'integer' },
    updated_at: { type: 'integer' }
  }
};
schemas.ProviderConnectionInput = {
  type: 'object',
  additionalProperties: false,
  required: ['provider_id','display_name','implementation_kind','auth_kind'],
  properties: {
    provider_id: { type: 'string', maxLength: 64 },
    display_name: { type: 'string', maxLength: 120 },
    site: { type: ['string','null'], maxLength: 120, description: 'Bare site/variant name; no scheme, path or whitespace.' },
    implementation_kind: { enum: ['first_party','package'] },
    implementation_id: { type: ['string','null'], maxLength: 64, description: 'Required for first_party; forbidden for package.' },
    package: { anyOf: [{ type: 'null' }, { type: 'object', additionalProperties: false, required: ['name','version','sha256','execution_fingerprint'], properties: { name: { type: 'string', maxLength: 214 }, version: { type: 'string', maxLength: 64 }, sha256: { type: 'string', pattern: '^[0-9a-fA-F]{64}$' }, execution_fingerprint: { type: 'string', maxLength: 128 } } }], description: 'Required for package; must match an installed package name/version/digest.' },
    base_url: { type: ['string','null'], format: 'uri' },
    allow_private: { type: 'boolean', default: false },
    auth_kind: { enum: ['none','api_key','oauth','device','cookie','static_token'] },
    credential_ref: { type: ['string','null'], maxLength: 128, pattern: '^[A-Za-z0-9_-]+$' },
    secret: { type: ['string','null'], writeOnly: true, maxLength: 4096, description: 'Direct API key or token, stored encrypted with the connection id. Mutually exclusive with credential_ref; never returned.' },
    capabilities: { type: 'array', maxItems: 16, uniqueItems: true, items: { enum: ['chat','stream','tools','models','auth','usage','checkin','middleware','hooks','page','agent','search','tool'] }, default: [] },
    models: { type: 'array', maxItems: 256, uniqueItems: true, items: { type: 'string', minLength: 1, maxLength: 200 }, default: [], description: 'Models this connection serves, for a vendor without a model list endpoint (Cloudflare’s compatible path answers 405 to /models). Seeded at create; when non-empty the console does not ask the vendor. A later sync merges the vendor’s answer.' },
    enabled: { type: 'boolean', default: false }
  }
};
schemas.ProviderConnectionPatch = {
  type: 'object',
  additionalProperties: false,
  properties: {
    capabilities: { type: 'array', maxItems: 16, uniqueItems: true, items: { enum: ['chat','stream','tools','models','auth','usage','checkin','middleware','hooks','page','agent','search','tool'] }, description: 'Replaces the approved set. Granting a capability is an explicit operator action; disabling keeps it recorded.' },
    credential_ref: { type: ['string','null'], maxLength: 128, pattern: '^[A-Za-z0-9_-]+$' },
    base_url: { type: ['string','null'], format: 'uri' },
    enabled: { type: 'boolean' },
    checkin_enabled: { type: 'boolean', description: 'Stops or resumes the background check-in for this connection only.' },
    secret: { type: ['string','null'], maxLength: 4096, description: 'Write-only direct credential. Refused while the connection is bound to an account (CREDENTIAL_SOURCE_CONFLICT), because the account wins.' },
    auth_kind: { type: ['string','null'], enum: ['none','api_key','oauth','device','cookie','static_token'], description: 'Credential kind for the connection; a pasted key sets api_key.' },
    package_pin: { type: 'boolean', description: 'Pin a package connection to its current version so enabling another version leaves it alone (including when it is on the active version now); false releases the pin so it follows again. Only meaningful for package connections.' }
  },
  description: 'Only the fields present are changed. Implementation identity is immutable; a different version is a new connection. `package_pin` toggles whether a package connection follows active-version switches.'
};
schemas.ProviderConnectionModel = {
  type: 'object',
  additionalProperties: false,
  required: ['model','display_name','owned_by','context_window','max_output_tokens','modalities','reasoning','free','status','fetched_at','first_seen_at','last_seen_at'],
  properties: {
    model: { type: 'string' },
    display_name: { type: ['string','null'] },
    owned_by: { type: ['string','null'] },
    context_window: { type: ['integer','null'] },
    max_output_tokens: { type: ['integer','null'] },
    modalities: { type: 'array', items: { type: 'string' } },
    reasoning: { type: 'boolean' },
    free: { type: 'boolean' },
    status: { enum: ['available','deprecated'] },
    fetched_at: { type: ['integer','null'] },
    first_seen_at: { type: 'integer' },
    last_seen_at: { type: 'integer' }
  }
};
const array=name=>({type:'array',items:ref(name)});
const content=schema=>({'application/json':{schema}});
const input=schema=>({required:true,content:content(schema)});
const op=(id,response,body,status=200)=>{
  const success = Object.fromEntries((Array.isArray(status)?status:[status]).map(code=>[code,{description:'Successful operation',...(response?{content:content(response)}:{})}]));
  return {operationId:id,...(body?{requestBody:input(body)}:{}),responses:{...success,default:{description:'Gateway error',content:content(ref('ErrorBody'))}}};
};
// G6: the route still exists, but every method answers 410. No request body is
// read and no row is written; documented so an old client sees the deliberate
// withdrawal instead of guessing from a 404.
const retired=id=>({operationId:id,responses:{410:{description:'Legacy source API retired',content:content(ref('ErrorBody'))},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}});
const paths={
 '/api/v1/health':{get:op('health',ref('Health'))},
 '/api/v1/retirement/preview':{get:op('retirementPreview',ref('RetirementPreview'))},
 '/api/v1/plugins':{get:op('listPlugins',ref('PluginList'))},
 '/api/v1/market':{get:op('pluginMarket',{type:'object',description:'Community registry discovery only; no package is downloaded or executed. A failed refresh keeps the last valid cache.'})},
 '/api/v1/market/refresh':{post:op('refreshPluginMarket',{type:'object',description:'Same shape as GET /api/v1/market.'})},
 '/api/v1/market/mirror':{get:op('getMarketMirror',{type:'object',required:['on','npm_registry','dist_base','source'],properties:{on:{type:'boolean'},npm_registry:{type:'string'},dist_base:{type:'string'},source:{enum:['mirror','primary']}}}),post:op('setMarketMirror',{type:'object',required:['on','npm_registry','dist_base','source'],properties:{on:{type:'boolean'},npm_registry:{type:'string'},dist_base:{type:'string'},source:{enum:['mirror','primary']}}})},
 '/api/v1/market/tagged':{get:op('marketTagged',{type:'object',required:['available','fetched_at','plugins'],properties:{available:{type:'boolean'},generated:{type:['string','null']},fetched_at:{type:'integer'},error:{type:['string','null'],description:'Set when the last refresh failed and plugins is the last good copy kept on disk.'},source_url:{type:'string',description:'The address that answered.'},plugins:{type:'array',items:{type:'object',required:['spec','package'],properties:{spec:{type:'string'},package:{type:'string'},repo:{type:['string','null']},owner:{type:['string','null']},stars:{type:['integer','null']},pushed:{type:['string','null']},license:{type:['string','null']},description:{type:['string','null']},kind:{type:['string','null']},icon:{type:['string','null']}}}}}})},
 '/api/v1/market/stats':{get:op('marketStats',{type:'object',required:['available','fetched_at','packages'],properties:{available:{type:'boolean'},fetched_at:{type:['integer','null']},packages:{type:'object'}}})},
 '/api/v1/market/packages':{get:op('installedPackages',{type:'object',required:['packages','runtime'],properties:{packages:{type:'array',items:ref('InstalledPackage')},runtime:{type:'object',required:['supported','reason'],properties:{supported:{type:'boolean'},reason:{type:'string'}}}}})},
 '/api/v1/market/packages/latest':{get:op('latestPackageVersion',{type:'object',required:['package','version','source'],properties:{package:{type:'string'},version:{type:'string'},source:{enum:['npm','dist']}}})},
 '/api/v1/market/packages/{id}/options':{
   get:op('packageOptions',{type:'object',required:['defaults','options','effective'],properties:{
     defaults:{type:['object','null'],description:'What the package declares under magpie.options; null when it declares none.'},
     options:{type:['object','null'],description:'The operator override; null when none is stored.'},
     effective:{type:'object',description:'What middleware, strategies and hooks actually receive.'}
   }}),
   put:op('savePackageOptions',{type:'object',required:['defaults','options','effective'],properties:{
     defaults:{type:['object','null']},options:{type:['object','null']},effective:{type:'object'}
   }},{type:'object',additionalProperties:false,required:['options'],properties:{options:{type:['object','null'],description:'A JSON object, or null to clear the override and go back to the package defaults. At most 16 KiB.'}}})
 },
 '/api/v1/market/packages/{id}/agent/preview':{post:op('previewAgentConfig',{type:'object',required:['agent','gateway','files','paths_hash','not_applied','warnings'],properties:{agent:{type:'object',required:['id','name'],properties:{id:{type:'string'},name:{type:'string'}}},notice:{type:['string','null']},gateway:{type:'object',required:['url','v1','key'],properties:{url:{type:'string'},v1:{type:'string'},key:{type:'string',description:'A placeholder until apply mints the real key; the hash covers key paths, not values.'}}},model_key:{type:['string','null']},paths_hash:{type:'string',description:'Hash of the sorted <file>|<key> set. apply must echo it.'},not_applied:{type:'array',items:{type:'string'}},warnings:{type:'array',items:{type:'string'}},files:{type:'array',items:{type:'object',required:['path','display','format','supported','exists','changes'],properties:{path:{type:'string'},display:{type:'string'},format:{type:'string'},supported:{type:'boolean'},reason:{type:['string','null'],description:'Why this build will not edit it: path_outside_home, format: <fmt>, unparsable_json, file_too_large.'},exists:{type:'boolean'},changes:{type:'array',items:{type:'object',required:['key','current','next'],properties:{key:{type:'string'},current:{type:['object','array','string','number','boolean','null']},next:{type:['object','array','string','number','boolean','null']}}}}}}}}},ref('AgentPreviewInput'))},
 '/api/v1/market/packages/{id}/agent/apply':{post:op('applyAgentConfig',{type:'object',required:['applied','backup','key_id','key_created'],properties:{applied:{type:'array',items:{type:'string'}},backup:{type:'string'},key_id:{type:'string'},key_created:{type:'boolean'},notice:{type:['string','null']}}},ref('AgentApplyInput'))},
 '/api/v1/market/packages/{id}/agent/restore':{post:op('restoreAgentConfig',{type:'object',required:['restored','removed','kept'],properties:{restored:{type:'array',items:{type:'string'}},removed:{type:'array',items:{type:'string'}},kept:{type:'array',items:{type:'object'}}}},ref('AgentRestoreInput'))},
 '/api/v1/market/packages/{id}/page/open':{post:op('openPluginPage',{type:'object',required:['token','expires_at','base','page','frame_url','service_port','service_error'],properties:{token:{type:'string'},expires_at:{type:'integer'},base:{type:'string',description:'URL prefix for the page bridge and reads; it carries the token.'},frame_url:{type:'string',description:'What the frame loads: the package service on loopback when it declares one, else the page file under base.'},service_port:{type:['integer','null'],description:'The loopback port the package service listens on, when it started.'},service_error:{type:['string','null'],description:'Why the package service did not start; the static page still opens.'},page:{type:'object',required:['file','permissions'],properties:{file:{type:'string'},title:{type:['string','null']},icon:{type:['string','null']},permissions:{type:'array',items:{type:'string'},description:'The reads the page declares. Any other read is refused.'},service:{type:['object','null'],additionalProperties:true,description:'The package page service declaration: {port, option}. Magpie contract: main default export {id, server}.'},replaces:{type:'string',description:'The console page this page takes the place of (usage, routing, sessions, library); empty when it asks for none. Only usage maps to a page this console draws.'}}}}},{type:'object',additionalProperties:false,properties:{file:{type:['string','null'],description:'A declared panel file to open instead of the page entry. Only the page entry and the package declared panels are accepted.'}}},201)},
 // Frame routes carry their own token and are not under /api: an iframe cannot
 // send the admin header. They return the package's own files, not JSON.
 '/pkg-page/{id}/{token}/_magpie/bridge.js':{get:op('pluginPageBridge',undefined)},
 '/pkg-page/{id}/{token}/read':{post:op('pluginPageRead',{type:'object',required:['name','data'],properties:{name:{type:'string'},data:{type:'object'}}},{type:'object',additionalProperties:false,required:['name'],properties:{name:{enum:['providers','groups','requests','usage','usage:summary','usage:day','providers:list'],description:'The read name a page asks for. `usage:day` returns one UTC calendar day of spend ({date, from, tz, calls, errors, unpriced, priced, tokens, cost, models}); params carry date=YYYY-MM-DD and optionally from=YYYY-MM-DD, tz.'},params:{type:['object','null']}}})},
 '/pkg-page/{id}/{token}/options':{get:op('pluginPageOptions',{type:'object',required:['options'],properties:{options:{type:'object',additionalProperties:true,description:'The options the page and its middleware/hooks share: one store, as the reference keeps in plugins.json.'}}}),put:op('pluginPageSaveOptions',{type:'object',required:['options'],properties:{options:{type:'object',additionalProperties:true}}},{type:['object','null'],description:'The options object to save, or null to clear the page override. At most 16 KiB.'})},
 '/pkg-page/{id}/{token}/*path':{get:op('pluginPageFile',undefined)},
 '/api/v1/market/panels':{get:op('pluginPanels',{type:'object',required:['panels','pages','entries'],properties:{panels:{type:'array',items:{type:'object',required:['package_id','package','name','title','slot','file','permissions'],properties:{package_id:{type:'string'},package:{type:'string'},name:{type:'string'},title:{type:['string','null']},slot:{enum:['agents','usage','settings','provider'],description:'Where the panel goes. agents names the reference Agents page; this console draws none.'},file:{type:'string'},permissions:{type:'array',items:{type:'string'}}}}},pages:{type:'array',description:'Enabled pages that take a built-in page place.',items:{type:'object',required:['package_id','package','name','title','replaces','permissions'],properties:{package_id:{type:'string'},package:{type:'string'},name:{type:'string'},title:{type:['string','null']},replaces:{enum:['usage','routing','sessions','library']},permissions:{type:'array',items:{type:'string'}}}}},entries:{type:'array',description:'Enabled page packages, with or without a replaces; the console sidebar lists these as clickable pages.',items:{type:'object',required:['package_id','package','name','title','icon','replaces','permissions'],properties:{package_id:{type:'string'},package:{type:'string'},name:{type:'string'},title:{type:['string','null']},icon:{type:['string','null']},replaces:{type:['string','null'],enum:['usage','routing','sessions','library',null]},permissions:{type:'array',items:{type:'string'}}}}}}})},
 '/api/v1/market/actions':{get:op('pluginActions',{type:'object',required:['actions'],properties:{actions:{type:'array',items:{type:'object',required:['package_id','package','name','page_title','id','menu','title','titles'],properties:{package_id:{type:'string'},package:{type:'string'},name:{type:'string'},page_title:{type:['string','null']},id:{type:'string',pattern:'^[a-z0-9-]{1,40}$'},menu:{enum:['provider','agent']},title:{type:['string','null']},titles:{type:'object',additionalProperties:{type:'string'}}}}}}})},
 '/api/v1/market/packages/install':{post:op('installPackage',ref('InstalledPackage'),{type:'object',additionalProperties:false,required:['package','version'],properties:{package:{type:'string',description:'An exact npm/dist package name. Unlisted names require allow_unlisted=true.'},version:{type:'string',description:'Exact semver; no ranges or dist-tags. The registry metadata must publish a sha512 integrity value.'},allow_unlisted:{type:'boolean',default:false,description:'Explicit consent to install a package outside the community catalogue. The tarball is still integrity-checked and its kind must be declared or discoverable; the package is never auto-enabled.'}}},201)},
 '/api/v1/market/packages/updates':{post:op('checkPackageUpdates',{type:'object',required:['packages'],properties:{packages:{type:'array',items:{type:'object',required:['package','latest_version','latest_reported','source','installed_versions','update_available','error'],properties:{package:{type:'string'},current_version:{type:'string'},latest_version:{type:['string','null']},latest_reported:{type:['string','null']},source:{enum:['npm','dist']},installed_versions:{type:'array',items:{type:'string'}},update_available:{type:'boolean'},error:{type:['string','null']}}}}}})},
 '/api/v1/market/packages/{id}':{get:op('packageDetail',{type:'object',required:['readme','auth_methods','needs_node'],properties:{readme:{type:'string'},auth_methods:{type:'array',description:'Every sign-in method of every provider the package serves; see methods_source for runtime vs static.',items:{type:'object',required:['type','label'],properties:{type:{enum:['oauth','api']},label:{type:'string'},provider_id:{type:'string'}}}},needs_node:{type:'boolean',description:'The source imports node: built-ins; the QuickJS describe host cannot execute it, but the Node enumeration sidecar can read its factories.'},methods_source:{enum:['runtime','static']},providers_runtime:{type:'array',description:'Present when methods_source=runtime: each exported factory live provider and auth.methods, including providers the registry never listed.',items:{type:'object',required:['id','name','methods'],properties:{id:{type:'string'},name:{type:'string'},export:{type:'string'},methods:{type:'array',items:{type:'object',required:['type','label'],properties:{type:{enum:['oauth','api']},label:{type:'string'},prompts:{type:'array',items:{type:'object',required:['key','kind'],properties:{key:{type:'string'},kind:{enum:['text','password']},message:{type:'string'},placeholder:{type:'string'}}}}}}}}}}},description:'Installed package facts plus readme and the full sign-in matrix; enumeration runs factories in an isolated sidecar (no network/spawn/write), never install scripts.'}),delete:op('removePackage',null,null,204)},
 '/api/v1/market/packages/{id}/enable':{post:op('enablePackage',ref('InstalledPackage'))},
 '/api/v1/market/packages/{id}/disable':{post:op('disablePackage',ref('InstalledPackage'))},
 '/api/v1/market/packages/{id}/rollback':{post:op('rollbackPackage',ref('InstalledPackage'),{type:'object',additionalProperties:false,properties:{version:{type:['string','null'],description:'An already installed version of the same package. Omitted selects the newest other installed version.'}}})},
 '/api/v1/market/packages/{id}/describe':{post:op('describePackage',{type:'object',required:['package','version','provider','runnable','blocked_reason'],properties:{package:{type:'string'},version:{type:'string'},provider:{type:'object',required:['id','name','base_url','models'],properties:{id:{type:'string'},name:{type:'string'},base_url:{type:'string',format:'uri'},models:{type:'array',items:{type:'object',required:['id','name','context_window','max_output_tokens','modalities','reasoning'],properties:{id:{type:'string'},name:{type:'string'},context_window:{type:['integer','null']},max_output_tokens:{type:['integer','null']},modalities:{type:'array',items:{type:'string'}},reasoning:{type:'boolean'}}}}}},runnable:{type:'boolean'},blocked_reason:{type:['string','null']}},description:'Runs the installed package in the out-of-process QuickJS host and returns its provider config. No package code runs in gatewayd; no secret is passed.'})},
 '/api/v1/market/packages/{id}/source':{post:retired('createSourceFromPackageRetired')},
 '/api/v1/market/packages/{id}/models':{post:op('packageModels',{type:'object',required:['package','version','models','runnable','blocked_reason'],properties:{package:{type:'string'},version:{type:'string'},models:{type:'array',items:{type:'object'}},runnable:{type:'boolean'},blocked_reason:{type:['string','null']}}},{type:'object',additionalProperties:false,required:['api_key'],properties:{api_key:{type:'string',writeOnly:true,description:'Only held in memory for the host call; never logged, returned or stored.'}}},201)},
 '/api/v1/sources':{get:retired('listSourcesRetired'),post:retired('createSourceRetired')},
 '/api/v1/sources/{id}':{put:retired('updateSourceRetired'),delete:retired('deleteSourceRetired')},
 '/api/v1/sources/{id}/sync':{post:retired('syncSourceRetired')},
 '/api/v1/sources/{id}/catalogue':{get:retired('sourceCatalogueRetired')},
 '/api/v1/sources/{id}/accounts':{get:retired('sourceAccountsRetired')},
 '/api/v1/sources/{id}/adjustments':{get:retired('sourceAdjustmentsRetired')},
 '/api/v1/sources/probe-models':{post:retired('probeModelsRetired')},
 '/api/v1/sources/{id}/probe':{post:retired('probeSourceRetired')},
 '/api/v1/sources/{id}/test':{post:retired('testSourceRetired')},
 '/api/v1/sources/{id}/verification':{get:retired('modelVerificationRetired'),post:retired('verifyModelsRetired')},
 '/api/v1/sources/{id}/verification/stop':{post:retired('stopModelVerificationRetired')},
 '/api/v1/keys':{get:op('listKeys',array('AccessKey')),post:op('createKey',ref('KeyCreated'),{type:'object',required:['label'],properties:{label:{type:'string'}}},201)},
 '/api/v1/keys/{id}':{patch:op('setKeyEnabled',ref('AccessKey'),{type:'object',required:['enabled'],properties:{enabled:{type:'boolean'}}}),delete:op('deleteKey',null,null,204)},
 '/api/v1/keys/{id}/rotate':{post:op('rotateKey',ref('KeyCreated'),{type:'object'})},
 '/api/v1/requests':{get:op('requests',array('RequestRecord'))},
 '/api/v1/requests/{id}/attempts':{get:op('requestAttempts',array('RequestAttempt'))},
 '/api/v1/requests/{id}/skips':{get:op('requestSkips',array('RequestSkip'))},
 '/api/v1/subscriptions/oauth/pkce':{post:{operationId:'startPkceAuthorization',requestBody:input({type:'object',additionalProperties:false,required:['name','authorize_endpoint','token_endpoint','client_id','redirect_uri'],properties:{name:{type:'string',maxLength:120},authorize_endpoint:{type:'string',format:'uri'},token_endpoint:{type:'string',format:'uri'},client_id:{type:'string',maxLength:256},client_secret:{type:['string','null'],writeOnly:true},scope:{type:['string','null'],maxLength:512},redirect_uri:{type:'string',format:'uri',description:'Must be this gateway callback path.'},allow_private:{type:'boolean',default:false}}}),responses:{200:{description:'Successful operation',content:content({type:'object',required:['authorization_id','authorization_url','expires_in'],properties:{authorization_id:{type:'string'},authorization_url:{type:'string'},expires_in:{type:'integer'}}})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/subscriptions/oauth/preset':{post:{operationId:'startPresetAuthorization',requestBody:input({type:'object',additionalProperties:false,required:['platform','name'],properties:{platform:{enum:['claude_code'],description:'Preset platform connector; its endpoints, client id and scopes are fixed by the connector.'},name:{type:'string',maxLength:120}}}),responses:{200:{description:'Successful operation',content:content({type:'object',required:['authorization_id','authorization_url','expires_in','redirect_uri','manual_code'],properties:{authorization_id:{type:'string'},authorization_url:{type:'string'},expires_in:{type:'integer'},redirect_uri:{type:'string'},manual_code:{type:'boolean'}}})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/subscriptions/oauth/preset/complete':{post:{operationId:'completePresetAuthorization',requestBody:input({type:'object',additionalProperties:false,required:['authorization_id','code'],properties:{authorization_id:{type:'string'},code:{type:'string',description:'The value shown by the provider page, either code or code#state.'}}}),responses:{200:{description:'Successful operation',content:content({type:'object',required:['status'],properties:{status:{enum:['authorized']}}})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/subscriptions/oauth/callback':{get:{operationId:'oauthCallback',parameters:[{name:'code',in:'query',required:false,schema:{type:'string'}},{name:'state',in:'query',required:false,schema:{type:'string'}},{name:'error',in:'query',required:false,schema:{type:'string'}}],responses:{200:{description:'Self-contained HTML page reporting success or failure; never API data.',content:{'text/html':{schema:{type:'string'}}}},default:{description:'Gateway error',content:content(ref('ErrorBody'))}},description:'Provider redirect target. Browser-reachable by design: protected by the single-use state value, not the admin header.'}},
 '/api/v1/subscriptions/oauth/device':{post:{operationId:'startDeviceAuthorization',requestBody:input({type:'object',additionalProperties:false,required:['name','device_authorization_endpoint','token_endpoint','client_id'],properties:{name:{type:'string',maxLength:120},device_authorization_endpoint:{type:'string',format:'uri'},token_endpoint:{type:'string',format:'uri'},client_id:{type:'string',maxLength:256},client_secret:{type:['string','null'],writeOnly:true},scope:{type:['string','null'],maxLength:512},allow_private:{type:'boolean',default:false}}}),responses:{200:{description:'Successful operation',content:content({type:'object',required:['authorization_id','user_code','verification_uri','interval_seconds','expires_in'],properties:{authorization_id:{type:'string'},user_code:{type:'string'},verification_uri:{type:'string'},interval_seconds:{type:'integer'},expires_in:{type:'integer'}}})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/subscriptions/oauth/device/{id}':{get:{operationId:'pollDeviceAuthorization',parameters:[{name:'id',in:'path',required:true,schema:{type:'string'}}],responses:{200:{description:'Successful operation',content:content({type:'object',required:['status'],properties:{status:{enum:['pending','authorized']},interval_seconds:{type:'integer'}}})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/subscriptions':{get:op('listSubscriptions',array('SubscriptionAccount')),post:op('createSubscription',ref('SubscriptionAccount'),ref('SubscriptionInput'),201)},
 '/api/v1/subscriptions/import':{post:op('importSubscription',ref('SubscriptionAccount'),{type:'object',additionalProperties:false,required:['provider','credential'],properties:{provider:{type:'string',pattern:'^[a-z0-9_.#-]{1,64}$',description:'Provider id the credential belongs to, e.g. agnes, qoder-cn, or the reference app’s provider#account label.'},name:{type:['string','null'],maxLength:120},credential:{type:'object',additionalProperties:true,description:'A sign-in object obtained elsewhere: {key} for a key, or {access, refresh, expires, deviceToken, uid, chatHost, identityHost} for an OAuth account, plus any fields the package reads (metadata, accountId, uid). At most 16 KiB. Importing the same provider and name again replaces the credential in place (200) so bound connections keep working; a new account answers 201.'}}},[200,201])},
 '/api/v1/subscriptions/{id}':{delete:op('deleteSubscription',null,null,204)},
 '/api/v1/subscriptions/{id}/refresh':{post:op('refreshSubscription',{type:'object',required:['outcome','account'],properties:{outcome:{enum:['renewed','already_fresh','not_refreshable']},account:ref('SubscriptionAccount')}})},
 '/api/v1/sources/{id}/subscription':{put:retired('linkSourceSubscriptionRetired')},
 '/api/v1/routes':{get:op('listRoutes',array('ModelRoute')),put:op('saveRoute',ref('ModelRoute'),{type:'object',additionalProperties:false,properties:{alias:{type:'string',maxLength:256},source_id:{type:'string'},model:{type:'string'},targets:{type:'array',minItems:1,maxItems:8,description:'An ordered fallback chain; the first entry becomes the primary target. Omitted keeps the single-target shape.',items:ref('ModelRouteTarget')}}},201)},
 '/api/v1/routes/{id}':{delete:op('deleteRoute',null,null,204)},
 '/v1/messages':{post:{operationId:'anthropicMessages',requestBody:{required:true,content:content({type:'object',description:'Anthropic Messages request. Unknown fields are rejected rather than dropped; content may be a string or typed blocks (text, tool_use, tool_result).'})},responses:{200:{description:'Successful operation',content:content({type:'object',description:'Anthropic message shape (id/type/role/model/content blocks/stop_reason/usage); SSE event stream when stream=true.'})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/metrics':{get:op('metrics',{type:'string',description:'Prometheus text exposition. Admin-only: source and key counts are business data. Contains no labels carrying keys, prompts or upstream bodies.'})},
 '/mcp':{post:{operationId:'mcpEndpoint',requestBody:{required:true,content:content({type:'object',description:'A JSON-RPC 2.0 request. Methods: initialize, ping, tools/list, tools/call. A request without an id is a notification and is answered with 202 and no body. Unsupported methods are JSON-RPC -32601; a tool failure is a successful JSON-RPC result with isError=true. Streamable HTTP, stateless: GET is 405 because there are no server-initiated messages.'})},responses:{200:{description:'JSON-RPC response',content:content({type:'object',description:'{jsonrpc, id, result} or {jsonrpc, id, error}'})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/v1/magpie/accounts':{get:op('magpieAccounts',{type:'object',required:['accounts'],properties:{accounts:{type:'array',items:{type:'object',required:['id','pin','kind','label','user','plan','on'],properties:{id:{type:'string',description:'Account id, or the connection id for a key lane. Never a credential.'},pin:{type:'string',description:'The value X-Magpie-Account takes: <provider>/<id>.'},kind:{enum:['account','key','none']},label:{type:'string'},user:{type:['string','null'],description:'Absent in this gateway: it knows a connector, not a vendor login name.'},plan:{type:['string','null']},on:{type:'boolean'}}}}},description:'Accounts a caller may pin. A connection bound to a subscription account is an account; one holding its own credential is a key; the anonymous lane is none. No credential is ever listed.'})},
 '/mcp/magpie/tools':{post:{operationId:'mcpMagpieTools',requestBody:{required:true,content:content({type:'object',description:'The same MCP server as /mcp, at the address the reference project documents, so a configuration copied from its docs works unchanged. Methods: initialize, ping, tools/list, tools/call; a request without an id is a notification and gets 202.'})},responses:{200:{description:'JSON-RPC response',content:content({type:'object',description:'{jsonrpc, id, result} or {jsonrpc, id, error}'})},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/strategies':{get:op('groupStrategies',{
    type:'object',required:['builtin','plugins'],
    description:'Every strategy a group may name: the built-ins plus what enabled gateway packages declare. A plugin strategy runs in the isolated host, one process per decision, so a failure falls back to the listed order.',
    properties:{
      builtin:{type:'array',items:{type:'string'},description:'The built-in orderings.'},
      plugins:{type:'array',items:{type:'object',required:['id','name','package','package_id'],properties:{
        id:{type:'string',description:'The value a group stores: the package short name, a slash, the strategy name.'},
        name:{type:'string'},package:{type:'string'},package_id:{type:'string'}
      }}}
    }
  })},
 '/v1/models':{get:op('models',{type:'object',required:['object','data'],properties:{object:{const:'list'},data:{type:'array',items:{type:'object'}}}})},
 '/v1/chat/completions':{post:op('clientChat',{type:'object'},ref('ChatRequest'))},
 '/v1/responses':{post:{operationId:'responsesCreate',requestBody:{required:true,content:content({type:'object',description:'OpenAI Responses request, scoped to text and function tools. previous_response_id and store=true are rejected because the gateway keeps no response state; unknown fields are rejected. A user message may carry input_text and input_image parts.'})},responses:{200:{description:'Successful operation',content:{'application/json':{schema:{type:'object',description:'Responses object: output items (a message with output_text content, or function_call items) plus usage.'}},'text/event-stream':{schema:{type:'string'},description:'Responses event stream: response.created, item/content/delta events, then response.completed, or response.failed when the upstream answer is a gateway error. No [DONE] sentinel.'}}},default:{description:'Gateway error',content:content(ref('ErrorBody'))}}}},
 '/api/v1/chat/completions':{post:op('adminChat',{type:'object'},ref('ChatRequest'))},
};
paths['/api/v1/model-catalogue']={get:op('modelCatalogue',ref('ModelCatalogue'))};
paths['/api/v1/groups/{name}/switch']={
  post:op('switchGroup',{type:'object',additionalProperties:false,required:['name','enabled'],properties:{name:{type:'string'},enabled:{type:'boolean'}}},{type:'object',additionalProperties:false,required:['on'],properties:{on:{type:'boolean',description:'False keeps the group and its members but refuses calls that name it.'}}}),
};
paths['/api/v1/groups/order']={
  post:op('orderGroups',{type:'object',additionalProperties:false,required:['order'],properties:{order:{type:'array',maxItems:512,uniqueItems:true,items:{type:'string'}}}},{type:'object',additionalProperties:false,required:['order'],properties:{order:{type:'array',items:{type:'string'}}}}),
};
const sharedMember={type:'object',additionalProperties:false,required:['provider','model','weight'],properties:{provider:{type:'string',description:'Provider id, not a local connection id: it must resolve on the importing machine.'},model:{type:'string'},weight:{type:'integer',minimum:1,maximum:1000},tier:{enum:['fast','ultrafast'],description:'Optional fast-mode preference of the member (magpie Group.Fast / Group.Ultra). Absent means standard.'}}};
const sharedPattern={type:'object',additionalProperties:false,required:['pattern','weight'],properties:{pattern:{type:'string',maxLength:256,description:'`<provider>/<model glob>`, optionally `free:`-prefixed. Expanded against the importing machine’s catalogue.'},weight:{type:'integer',minimum:1,maximum:1000}}};
const sharedNested={type:'object',additionalProperties:false,required:['name','weight'],properties:{name:{type:'string',description:'Another group on the importing machine. Travels by name; its members are never inlined, and a missing group is reported rather than flattened away.'},weight:{type:'integer',minimum:1,maximum:1000}}};
const sharedRule={type:'object',additionalProperties:false,required:['targets'],properties:{
  min_tokens:{type:'integer',minimum:0,description:'The turn must be at least this long (estimated at about four characters per token).'},
  images:{type:'boolean',description:'The turn must carry an image.'},
  effort:{type:['string','null'],enum:['on','low','medium','high','xhigh','max',null],description:'`on` means any reasoning; a level means at least that level.'},
  agents:{type:'array',items:{type:'string'},description:'Agent labels the caller must match, case-insensitive.'},
  targets:{type:'array',minItems:1,maxItems:8,items:{type:'object',additionalProperties:false,required:['provider','model'],properties:{provider:{type:'string'},model:{type:'string'}}}},
}};
const sharedGroup={type:'object',additionalProperties:false,required:['format','version','name','strategy','members'],properties:{format:{const:'gateway-next/route-group'},version:{type:'integer'},name:{type:'string'},description:{type:['string','null']},strategy:{type:'string'},members:{type:'array',items:sharedMember},patterns:{type:'array',items:sharedPattern},nested:{type:'array',items:sharedNested},picked:{type:['object','null'],additionalProperties:false,required:['provider','model'],properties:{provider:{type:'string'},model:{type:'string'}},description:'A manual group’s fixed member, by provider/model.'},affinity:{enum:['off','session','turn','auto','strict']},rules:{type:'array',items:sharedRule},}};
schemas.SharedRouteGroup=sharedGroup;
paths['/api/v1/groups/{name}/share']={get:op('shareGroup',ref('SharedRouteGroup'))};
paths['/api/v1/groups/{name}/copy']={
  post:op('copyGroup',ref('SharedRouteGroup'),{type:'object',additionalProperties:false,required:['name'],properties:{name:{type:'string',description:'The new group name; a taken name is refused rather than overwritten.'}}},201),
};
paths['/api/v1/groups/import']={
  post:op('importGroup',{type:'object',additionalProperties:false,required:['name','members','missing','replaced'],properties:{name:{type:'string'},members:{type:'integer',description:'How many members resolved on this machine.'},patterns:{type:'integer',description:'How many patterns the document carried; expanded against this machine’s catalogue.'},nested:{type:'integer',description:'How many nested groups resolved here. The rest are named in missing_groups.'},rules:{type:'integer',description:'How many rules survived: a rule whose targets all vanished is reported in missing_rules and dropped.'},missing_rules:{type:'integer'},picked:{type:'boolean',description:'Whether the document named a manual pick this machine could resolve.'},missing:{type:'array',items:{type:'object',description:'Members this machine cannot serve; reported, not silently dropped.'}},missing_groups:{type:'array',items:{type:'object',description:'Nested groups this machine does not have; reported, not flattened into members.'}},replaced:{type:'boolean'}}},{type:'object',additionalProperties:false,required:['text'],properties:{text:{type:'string',description:'The shared document as JSON text.'},replace:{type:'boolean',default:false,description:'Overwrite a group of the same name. Without it a taken name is refused.'}}},201),
};
paths['/api/v1/groups/found']={
  get:op('foundGroups',ref('FoundGroups')),
  post:op('setFoundGroups',ref('FoundGroups'),{type:'object',additionalProperties:false,required:['on'],properties:{on:{type:'boolean'},skip:{type:'array',maxItems:512,items:{type:'string'},description:'Provider ids to keep out of found groups; omitted leaves the stored list.'}}}),
};
paths['/api/v1/groups/found/{name}/switch']={
  post:op('switchFoundGroup',ref('FoundGroups'),{type:'object',additionalProperties:false,required:['on'],properties:{on:{type:'boolean',description:'False hides this found group and refuses calls naming it; true brings it back.'}}}),
};
paths['/api/v1/provider-connections'] = {
  get: op('listProviderConnections', array('ProviderConnection')),
  post: op('registerProviderConnection', ref('ProviderConnection'), ref('ProviderConnectionInput'), 201)
};
paths['/api/v1/provider-connections/summary'] = {
  get: op('providerConnectionSummary', { type: 'object', required: ['connections'], properties: { connections: { type: 'array', items: { type: 'object', required: ['connection_id', 'models', 'last_synced_at'], properties: { connection_id: { type: 'string' }, models: { type: 'integer', description: 'Catalogue rows this connection owns.' }, last_synced_at: { type: ['integer', 'null'], description: 'Newest fetched_at in the catalogue; null when never synced.' } } } } } })
};
paths['/api/v1/provider-connections/{id}'] = {
  get: op('getProviderConnection', ref('ProviderConnection')),
  patch: op('approveProviderConnection', ref('ProviderConnection'), ref('ProviderConnectionPatch')),
  delete: op('deleteProviderConnection', null, null, 204)
};
paths['/api/v1/provider-connections/{id}/models'] = {
  get: op('listProviderConnectionModels', array('ProviderConnectionModel'))
};
paths['/api/v1/provider-connections/{id}/sync'] = {
  post: op('syncProviderConnectionModels', array('ProviderConnectionModel'), { type: 'object', additionalProperties: false })
};
paths['/api/v1/market/packages/{id}/enable'].post.responses[422] = {
  description: 'A candidate version failed stored artefact integrity or dependency preparation. The active version and its connections are unchanged.',
  content: content(ref('ErrorBody')),
};
paths['/api/v1/market/packages/{id}/rollback'].post.responses[409] = {
  description: 'The named source version is no longer active (PACKAGE_ACTIVE_VERSION_CHANGED), or the requested target is the same version. No change is made.',
  content: content(ref('ErrorBody')),
};
paths['/api/v1/provider-connections/{id}/model-check'] = {
  post: { ...op('checkProviderConnectionModel', object({ model: text, outcome: { enum: ['available', 'failed', 'inconclusive'] }, duration_ms: { type: 'integer', minimum: 0 }, request_id: { type: ['string','null'] }, code: { type: ['string','null'] } }, ['model','outcome','duration_ms','request_id','code']), object({ model: { type: 'string', minLength: 1, maxLength: 256 } }, ['model'])),
    description: 'Admin-only manual text check of one catalogued model on this exact connection. May incur upstream charges. Does not change catalogue or connection health fields. A valid nonempty completion is available; a routed error is failed; no usable text or timeout is inconclusive. Configuration errors use ErrorBody. No upstream body is returned.' },
};
// Usage is served from the cache the background loop keeps warm; running the
// package's hook per console view cost a Node child and a vendor round trip.
paths['/api/v1/provider-connections/{id}/usage'] = {
  get: op('providerConnectionUsage', ref('ConnectionUsage'))
};
paths['/api/v1/otlp'] = { get: op('otlpStatus', { type: 'object', additionalProperties: true }) };
paths['/api/v1/otlp/test'] = { post: op('otlpTest', { type: 'object', additionalProperties: true }, null, 200) };
paths['/api/v1/requests/export.csv'] = { get: op('exportRequestsCsv', { type: 'string' }) };
paths['/api/v1/requests/stream'] = { get: op('streamRequests', { type: 'string' }) };
paths['/api/v1/provider-connections/{id}/usage/refresh'] = {
  post: op('refreshProviderConnectionUsage', ref('ConnectionUsage'))
};
for(const [path,item] of Object.entries(paths)){
 if(path.includes('{id}'))item.parameters=[{name:'id',in:'path',required:true,schema:{type:'string'}}];
 for(const method of ['get','post','put','patch','delete'])if(item[method])item[method].security=path.startsWith('/api/')?[{adminToken:[]}]:[{accessKey:[]}];
 // Provider redirects are reached by the browser, not the console: they are
 // authenticated by the single-use state/flow id, not the admin header.
 if(path==='/api/v1/subscriptions/oauth/callback')item.get.security=[];
 if(path==='/api/v1/subscriptions/login/{id}/callback'&&item.get)item.get.security=[];
 // A community page's frame: an iframe cannot send the admin header, and these
 // are not access-key calls. The random token in the path authorises them; it is
 // bound to one package and expires.
 if(path.startsWith('/pkg-page/'))for(const method of ['get','post','put'])if(item[method])item[method].security=[];
 if(path.endsWith('chat/completions'))item.post.responses['200'].content['text/event-stream']={schema:{type:'string'},description:'OpenAI data frames, including tool-call deltas. Success requires a finish_reason and an actual upstream [DONE]. In-stream failure emits a gateway error frame and closes without synthesizing [DONE]; disconnect/cancellation may close without an error frame.'};
}
// This generator owns the paths it knows. It does not own the whole contract:
// login, groups, insights and provider catalogue entries are maintained in the
// checked-in file by other changes. Merging instead of replacing is what stops
// a regeneration from deleting them (which it did once, silently).
// Runtime counters a package reports after it has run. Optional: absent until
// the package's hooks, middleware or strategies have been called, and reset when
// the process restarts (persisted counters would let a restart hide a failure).
schemas.InstalledPackage.properties.activity={type:'object',additionalProperties:false,required:['requests','request_failures','responses','signins','strategies','strategy_failures','middleware','middleware_failures','middleware_events','middleware_event_failures','average_ms','last_error','last_at'],properties:{requests:{type:'integer',description:'onRequest invocations of the async request hooks.'},request_failures:{type:'integer'},responses:{type:'integer',description:'onResponse notifications.'},signins:{type:'integer'},strategies:{type:'integer',description:'Routing decisions.'},strategy_failures:{type:'integer'},middleware:{type:'integer',description:'Gateway middleware onRequest calls, run in-process on QuickJS.'},middleware_failures:{type:'integer'},middleware_events:{type:'integer',description:'onEvent calls, one per streamed event.'},middleware_event_failures:{type:'integer'},average_ms:{type:'integer',description:'Average over timed calls (hooks, middleware, decisions); notifications are not timed.'},last_error:{type:['string','null']},last_at:{type:'integer'}}};
// A route group's members may also be patterns, matched when a request is
// planned. The schema lives here rather than being patched into the checked-in
// file, so a regeneration cannot drop it. `RouteGroup` and the save body both
// reference it; the components are merged after this point.
schemas.RouteGroupPattern={type:'object',additionalProperties:false,required:['pattern','weight'],properties:{pattern:{type:'string',maxLength:256,description:'`<provider>/<model glob>`, optionally `free:`-prefixed. `*` matches any run, `?` one character; anchored and case-sensitive. A malformed pattern is refused (INVALID_GROUP_PATTERN).'},weight:{type:'integer',minimum:1,maximum:1000,default:1}}};
// A group may hold another group as a member. The reference is stored by name and
// expanded when a request is planned, up to eight levels; cycles are refused at
// save time (GROUP_NESTING_CYCLE), so the plan is never ambiguous.
schemas.RouteGroupNested={type:'object',additionalProperties:false,required:['name','weight'],properties:{name:{type:'string',description:'Another group, expanded in place when this one is planned. A switched-off group contributes nothing.'},weight:{type:'integer',minimum:1,maximum:1000,default:1,description:'Only weighted ordering reads it: scales every member the inner group brings.'}}};
schemas.RouteGroupPicked={type:'object',additionalProperties:false,required:['source_id','model'],properties:{source_id:{type:'string'},model:{type:'string'}}};
schemas.RouteGroupRuleTarget={type:'object',additionalProperties:false,required:['source_id','model'],properties:{source_id:{type:'string'},model:{type:'string'}}};
schemas.RouteGroupRule={type:'object',additionalProperties:false,required:['min_tokens','images','effort','agents','targets'],properties:{
  min_tokens:{type:'integer',minimum:0,maximum:10000000,description:'The turn’s estimated length must be at least this; 0 means unset.'},
  images:{type:'boolean'},
  effort:{type:['string','null'],enum:['on','low','medium','high','xhigh','max',null]},
  agents:{type:'array',maxItems:8,items:{type:'string'}},
  targets:{type:'array',minItems:1,maxItems:8,items:{$ref:'#/components/schemas/RouteGroupRuleTarget'}},
}};
// A member sent in its vendor's fast mode (magpie Group.Fast / Group.Ultra):
// `fast` = service_tier priority on Chat/Responses, `ultrafast` = service_tier
// ultrafast where the vendor has it (falling back to priority elsewhere).
// A member with no entry is standard and sends no field.
schemas.RouteGroupTier={type:'object',additionalProperties:false,required:['source_id','model','tier'],properties:{source_id:{type:'string'},model:{type:'string'},tier:{enum:['fast','ultrafast']}}};
const target=fileURLToPath(new URL('../openapi.json',import.meta.url));
let existing={};
try{ existing=JSON.parse(await readFile(target,'utf8')); }catch{ /* first generation */ }
if (existing.components?.schemas?.RouteGroup) {
  const group = existing.components.schemas.RouteGroup.properties;
  group.patterns = {type:'array',maxItems:16,items:{$ref:'#/components/schemas/RouteGroupPattern'},description:'Members matched at request time, so a model published later joins without an edit.'};
  group.nested = {type:'array',maxItems:8,items:{$ref:'#/components/schemas/RouteGroupNested'},description:'Other groups held as members, expanded at plan time. Depth is capped at eight levels.'};
  group.picked = {anyOf:[{$ref:'#/components/schemas/RouteGroupPicked'},{type:'null'}],description:'The member a manual group sends every request to; null for any other strategy.'};
  group.affinity = {enum:['off','session','turn','auto','strict'],description:'Whether a conversation stays on the member that answered it.'};
  group.accounts = {type:'array',maxItems:64,items:{type:'string'},description:'Connection ids this group may use; empty means every account.'};
  group.keys = {type:'array',maxItems:64,items:{type:'string'},description:'Gateway key ids allowed to call this group; empty means any key.'};
  group.rules = {type:'array',maxItems:8,items:{$ref:'#/components/schemas/RouteGroupRule'},description:'Turn rules, checked in order; a matching rule puts its targets first.'};
  group.tiers = {type:'array',items:{$ref:'#/components/schemas/RouteGroupTier'},description:'Members sent in their vendor’s fast mode (fast = service_tier priority, ultrafast = service_tier ultrafast). A member with no entry is standard.'};
  if (group.strategy?.enum && !group.strategy.enum.includes('manual')) group.strategy.enum.push('manual');
}
if (existing.paths?.['/api/v1/groups']?.put?.requestBody?.content?.['application/json']?.schema?.properties) {
  const properties = existing.paths['/api/v1/groups'].put.requestBody.content['application/json'].schema.properties;
  properties.patterns = {
    type:'array',maxItems:16,items:{$ref:'#/components/schemas/RouteGroupPattern'},
    description:'Omitted keeps the stored patterns; an empty array clears them.',
  };
  properties.nested = {
    type:'array',maxItems:8,items:{$ref:'#/components/schemas/RouteGroupNested'},
    description:'Omitted keeps the stored nested groups; an empty array clears them. Each name must exist, may not be this group, and may not close a cycle or exceed eight levels (GROUP_NESTING_CYCLE / GROUP_NESTING_TOO_DEEP / GROUP_NESTED_MISSING).',
  };
  properties.picked = {
    anyOf:[{$ref:'#/components/schemas/RouteGroupPicked'},{type:'null'}],
    description:'Omitted keeps the stored pick; null clears it. A manual group must name a member of its own list (GROUP_PICKED_REQUIRED / GROUP_PICKED_MISSING).',
  };
  properties.affinity = {enum:['off','session','turn','auto','strict'],description:'Omitted keeps the stored mode. `strict` refuses a call instead of moving a conversation when its member cannot serve (GROUP_AFFINITY_STRICT).'};
  properties.accounts = {type:'array',maxItems:64,items:{type:'string'},description:'Omitted keeps the stored scope; an empty array allows every account. An unknown connection is refused (INVALID_GROUP_ACCOUNT).'};
  properties.keys = {type:'array',maxItems:64,items:{type:'string'},description:'Omitted keeps the stored binding; an empty array allows any key. An unknown key is refused (INVALID_GROUP_KEY).'};
  properties.rules = {type:'array',maxItems:8,items:{$ref:'#/components/schemas/RouteGroupRule'},description:'Omitted keeps the stored rules; an empty array clears them. A rule needs a condition and at least one target that is a member (GROUP_RULE_NO_CONDITION / INVALID_GROUP_RULE).'};
  properties.tiers = {type:'array',items:{$ref:'#/components/schemas/RouteGroupTier'},description:'Omitted keeps the stored fast-mode set; a member listed with `standard` is cleared. An unknown tier or a non-member is refused (INVALID_GROUP_TIER).'};
  if (properties.strategy?.enum && !properties.strategy.enum.includes('manual')) properties.strategy.enum.push('manual');
}
if (existing.components?.schemas?.GroupPlan) {
  existing.components.schemas.GroupPlan.properties = {
    ...existing.components.schemas.GroupPlan.properties,
    nested: {type:'array',items:{$ref:'#/components/schemas/RouteGroupNested'},description:'The nested references whose members were expanded into `members`.'},
    picked: {anyOf:[{$ref:'#/components/schemas/RouteGroupPicked'},{type:'null'}]},
    affinity: {enum:['off','session','turn','auto','strict']},
    accounts: {type:'array',items:{type:'string'}},
    keys: {type:'array',items:{type:'string'}},
    tiers: {type:'array',items:{$ref:'#/components/schemas/RouteGroupTier'}},
    rules: {type:'array',items:{$ref:'#/components/schemas/RouteGroupRule'}},
  };
}
if (existing.paths?.['/api/v1/groups/{name}/plan']) {
  const planPath = existing.paths['/api/v1/groups/{name}/plan'];
  planPath.parameters = [
    ...(planPath.parameters ?? []),
    {name:'tokens',in:'query',required:false,schema:{type:'integer',minimum:0},description:'Preview the rules against a turn of this estimated length.'},
    {name:'images',in:'query',required:false,schema:{type:'boolean'},description:'Preview with an image in the turn.'},
    {name:'effort',in:'query',required:false,schema:{enum:['off','none','low','medium','high','xhigh','max']},description:'Preview the reasoning level the caller states.'},
    {name:'agent',in:'query',required:false,schema:{type:'string'},description:'Preview the caller agent label a rule matches.'},
    {name:'session',in:'query',required:false,schema:{type:'string'},description:'Read the hold a conversation is kept on; a bare value is treated as its X-Gateway-Session header. Reading never writes a hold.'},
    {name:'within_turn',in:'query',required:false,schema:{type:'boolean'},description:'Preview a request inside one turn (a tool result following an assistant call); omitted means a user turn. The `turn` and `auto` affinity modes read it; `auto` also holds a fresh (warm) hold across turns.'},
  ];
}
const mergedPaths={...(existing.paths??{}),...paths};
for (const path of [
  '/api/v1/subscriptions/login',
  '/api/v1/market/packages/{id}/login',
  '/api/v1/market/packages/{id}/account',
]) {
  const operation = mergedPaths[path].post;
  operation.requestBody.content['application/json'].schema.properties.connection_id = {
    type: ['string', 'null'],
    description: 'Existing connection selected at sign-in. The gateway binds only this unchanged connection. Omit to save an unbound account.',
  };
  operation.responses[409] = {
    description: 'Conflict, including LOGIN_CONNECTION_MISMATCH when the selected connection uses a different provider or implementation.',
    content: content(ref('ErrorBody')),
  };
}
// A disabled package retains its administrative catalogue, but an explicit
// request to that version or an operation that would run it must fail closed.
for (const path of [
  '/v1/chat/completions', '/api/v1/chat/completions', '/v1/messages', '/v1/responses',
  '/api/v1/provider-connections/{id}/sync', '/api/v1/provider-connections/{id}/checkin',
  '/api/v1/provider-connections/{id}/usage/refresh',
]) {
  const responses = mergedPaths[path]?.post?.responses;
  if (responses) responses[409] = {
    description: path.endsWith('/sync')
      ? 'Conflict: CONNECTION_CATALOGUE_STALE when configuration changed during sync; CONNECTION_DISABLED or PACKAGE_DISABLED when explicitly disabled.'
      : 'Conflict. For an explicitly disabled package version, the gateway returns PACKAGE_DISABLED without running it.',
    content: content(ref('ErrorBody')),
  };
}
for (const path of ['/v1/chat/completions', '/api/v1/chat/completions', '/v1/messages', '/v1/responses']) {
  const operation = mergedPaths[path].post;
  operation.responses[200].headers = {
    ...operation.responses[200].headers,
    'X-Gateway-Request-Id': { schema: { type: 'string' }, description: 'Gateway request identifier for correlation with request history and logs.' },
  };
  operation.parameters = [
    ...(operation.parameters ?? []).filter(parameter =>
      !['x-magpie-account', 'x-gateway-account'].includes(parameter.name?.toLowerCase())),
    ...['X-Magpie-Account', 'X-Gateway-Account'].map(name => ({
      name, in: 'header', required: false, schema: { type: 'string', maxLength: 128 },
      description: name === 'X-Magpie-Account'
        ? 'Pin from GET /v1/magpie/accounts (<provider>/<id>), or a bare id. Only one eligible destination may match; no account substitution or failover.'
        : 'Legacy spelling of X-Magpie-Account, with the same routing semantics. If both headers are sent, their values must match.',
    })),
  ];
  operation.responses[400] = {
    description: 'Bad request, including INVALID_ACCOUNT_PIN for malformed or repeated pins and ACCOUNT_PIN_CONFLICT when the header values disagree.',
    content: content(ref('ErrorBody')),
  };
  operation.responses[409] = {
    description: 'Conflict, including ACCOUNT_PIN_UNAVAILABLE when the pin does not identify exactly one eligible destination and PACKAGE_DISABLED for an explicitly disabled package.',
    content: content(ref('ErrorBody')),
  };
}
const mergedSchemas={...(existing.components?.schemas??{}),...schemas};
// G6 retired these schemas. The merge above preserves checked-in components, so
// remove the old names explicitly instead of leaving a contract for an API that
// now answers 410.
for(const name of ['Source','SourceInput','VerificationSettings','ModelCheck','VerificationState'])delete mergedSchemas[name];
const document={openapi:'3.1.0',info:{title:'gateway-next single-node API',version:'0.2.0',description:'Normal gateway startup requires an admin token of at least 24 characters, including on loopback. Management APIs require X-Gateway-Admin; client APIs require a separate Bearer access key. OpenAI-compatible text Chat and function-tool transport (never execution); /v1/messages converts the Anthropic Messages protocol onto the same canonical request. Text and image-reference transport (images are forwarded, never decoded or stored), plus an OpenAI Responses entry for text and function tools. Subscription accounts are generic OAuth2/static connectors; no specific platform is claimed verified. Unknown Chat transport fields are rejected; opaque function parameters preserve provider schema keywords.'},paths:mergedPaths,components:{...(existing.components??{}),securitySchemes:{adminToken:{type:'apiKey',in:'header',name:'X-Gateway-Admin'},accessKey:{type:'http',scheme:'bearer'}},schemas:mergedSchemas}};
await writeFile(target,JSON.stringify(document,null,2)+'\n');
console.log(`Wrote ${target}`);
