import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer } from 'node:net';
import { request as httpRequest } from 'node:http';

const executable = process.argv[2];
assert.ok(executable, 'Usage: node scripts/integration.mjs /path/to/gatewayd');
const data = await mkdtemp(join(tmpdir(), 'gateway-next-test-'));
const children = new Set();
let checks = 0;
async function freePort() { const server = createServer(); await new Promise((r) => server.listen(0, '127.0.0.1', r)); const port = server.address().port; await new Promise((r) => server.close(r)); return port; }
function start(args) { const child = spawn(executable, args, { stdio: ['ignore', 'pipe', 'pipe'] }); children.add(child); let output=''; child.stdout.on('data', (b)=>output+=b); child.stderr.on('data', (b)=>output+=b); child.on('error', (e)=>output+=e.message); child.diagnostics=()=>output; return child; }
async function stop(child) { if (child.exitCode === null) { const exited=new Promise((r)=>child.once('exit',r)); child.kill(); await exited; } children.delete(child); }
async function ready(url, child) { for(let n=0;n<100;n++){ if(child.exitCode!==null)throw new Error(child.diagnostics()); try {const r=await fetch(url);if(r.ok)return;} catch{} await new Promise(r=>setTimeout(r,80));}throw new Error('Server did not become ready: '+child.diagnostics()); }
function passed(name) { checks++; console.log(`PASS ${name}`); }
function sseFrames(text) {
  return text.trim().split(/\r?\n\r?\n/).map((frame) => {
    const data = frame.split(/\r?\n/).filter((line) => line.startsWith('data:')).map((line) => line.slice(5).trimStart()).join('\n');
    assert.ok(data, 'SSE frame must contain data');
    return data === '[DONE]' ? data : JSON.parse(data);
  });
}
try {
  const port = await freePort(), mockPort = await freePort();
  const base=`http://127.0.0.1:${port}`, mockBase=`http://127.0.0.1:${mockPort}`;
  const mock=start(['--mock-only','--port',String(mockPort)]);
  await ready(mockBase+'/v1/models',mock);
  const adminToken='integration-test-admin-token-long-enough';
  const args=['--port',String(port),'--data-dir',join(data,'data'),'--key-file',join(data,'secrets','master.key'),'--admin-token',adminToken];
  let gateway=start(args); await ready(base+'/healthz',gateway);
  async function request(path,method='GET',body,token){return fetch(base+path,{method,headers:{...(body===undefined?{}:{'content-type':'application/json'}),...(path.startsWith('/api/')?{'x-gateway-admin':adminToken}:{}),...(token?{authorization:`Bearer ${token}`}:{})},body:body===undefined?undefined:JSON.stringify(body),signal:AbortSignal.timeout(20000)});}
  async function cancelStream(body) {
    return await new Promise((resolve, reject) => {
      const parsed = new URL(base + '/api/v1/chat/completions');
      const payload = JSON.stringify(body);
      const req = httpRequest({ hostname: parsed.hostname, port: parsed.port, path: parsed.pathname, method: 'POST', headers: { 'content-type': 'application/json', 'x-gateway-admin': adminToken, 'content-length': Buffer.byteLength(payload) } }, response => {
        const id = response.headers['x-gateway-request-id'];
        response.once('data', () => { response.destroy(); req.destroy(); resolve({ status: response.statusCode, id }); });
        response.once('error', error => reject(error));
      });
      req.once('error', error => { if (!req.destroyed) reject(error); });
      req.end(payload);
    });
  }
  const input={provider_id:'integration-local',display_name:'Integration connection',implementation_kind:'first_party',implementation_id:'openai-compatible',base_url:mockBase+'/auth/v1',auth_kind:'api_key',enabled:true,allow_private:true,models:['demo-chat'],capabilities:['chat','stream','tools','models'],secret:'mock-only-secret'};
  let r=await request('/api/v1/provider-connections','POST',input); const created=await r.text(); assert.equal(r.status,201,created);const connection=JSON.parse(created);assert.ok(connection.id); assert.ok(!created.includes(input.secret));passed('connection creation and secret redaction');
  // The connection row accepts any http(s) base URL; the SSRF policy is applied
  // when a call is made, so the metadata endpoint must fail at call time.
  r=await request('/api/v1/provider-connections','POST',{...input,provider_id:'integration-metadata',display_name:'Metadata probe',base_url:'http://169.254.169.254/v1'});
  assert.equal(r.status,201,await r.clone().text());
  const metadataConnection=await r.json();
  r=await request('/api/v1/chat/completions','POST',{model:`demo-chat@${metadataConnection.id}`,messages:[{role:'user',content:'metadata'}],stream:false});
  assert.ok(r.status>=400,`metadata endpoint must never answer: ${r.status}`);passed('metadata endpoint rejected even with private access');
  r=await request('/api/v1/provider-connections','PUT',{...input});assert.equal(r.status,405);passed('unsupported method does not mutate connection collection');
  const journalBeforeSync=(await (await request('/api/v1/requests')).json()).length;
  r=await request(`/api/v1/provider-connections/${connection.id}/sync`,'POST',{});assert.equal(r.status,200,await r.clone().text());
  const synced=await r.json();assert.ok(Array.isArray(synced)&&synced.some((model)=>model.model==='demo-chat'),'sync lists the advertised model');
  const journalAfterSync=(await (await request('/api/v1/requests')).json()).length;
  assert.equal(journalAfterSync,journalBeforeSync,'catalogue sync must not call the model');passed('model sync lists models without a chat attempt');
  const chat={model:`demo-chat@${connection.id}`,messages:[{role:'user',content:'integration-private-prompt'}],stream:false};
  r=await request('/api/v1/chat/completions','POST',chat);assert.equal(r.status,200,await r.clone().text());const response=await r.json();assert.ok(response.choices[0].message.content.includes('integration-private-prompt'));assert.ok(r.headers.get('x-gateway-request-id'));passed('stored upstream credential works');
  r=await request('/v1/chat/completions','POST',chat);assert.equal(r.status,401);passed('public data endpoint requires an access key');
  r=await request('/api/v1/keys','POST',{label:'client-test'});assert.equal(r.status,201);const key=await r.json();assert.ok(key.token);passed('one-time client key created');
  r=await request('/v1/chat/completions','POST',chat,key.token);assert.equal(r.status,200,await r.clone().text());passed('client key is not forwarded as upstream credential');
  r=await request('/v1/chat/completions','POST',{...chat,stream:true},key.token);const stream=await r.text();assert.equal(r.status,200);assert.match(stream,/data: \[DONE\]/);assert.match(stream,/chat.completion.chunk/);passed('SSE streamed to client with terminal frame');
  const toolDefinition={type:'function',function:{name:'lookup',description:'Local demo lookup; never executed',parameters:{type:'object',properties:{city:{type:'string'}},required:['city'],additionalProperties:false},strict:true}};
  const expectedCall={id:'call_mock_lookup',type:'function',function:{name:'lookup',arguments:'{ "city": "北京" }'}};
  const toolRequest=(prompt,stream=false)=>({...chat,messages:[{role:'user',content:prompt}],stream,tools:[toolDefinition],tool_choice:{type:'function',function:{name:'lookup'}}});
  async function journalIds() {
    const result=await request('/api/v1/requests');assert.equal(result.status,200);
    return new Set((await result.json()).map((record)=>record.id));
  }
  async function singleSuccess(before,id) {
    assert.ok(id,'tool response must have a gateway request id');
    const result=await request('/api/v1/requests');assert.equal(result.status,200);
    const added=(await result.json()).filter((record)=>!before.has(record.id));
    assert.equal(added.length,1,'tool transport must not trigger automatic follow-up');
    assert.equal(added[0].id,id);assert.equal(added[0].status,'success');
  }
  let toolMessage;
  for(const prompt of ['/tool-json','/tool-mixed']) {
    const before=await journalIds();
    r=await request('/api/v1/chat/completions','POST',toolRequest(prompt));
    assert.equal(r.status,200,await r.clone().text());assert.match(r.headers.get('content-type'),/^application\/json/);
    const value=await r.json();assert.equal(value.object,'chat.completion');assert.equal(value.model,'demo-chat');assert.equal(value.choices.length,1);
    const choice=value.choices[0];assert.equal(choice.finish_reason,'tool_calls');assert.equal(choice.message.role,'assistant');assert.deepEqual(choice.message.tool_calls,[expectedCall]);
    if(prompt==='/tool-json') { assert.equal(choice.message.content,null);toolMessage=choice.message; }
    else { assert.equal(choice.message.content,'Checking 北京 with a local demo tool.'); }
    await singleSuccess(before,r.headers.get('x-gateway-request-id'));
    passed(`admin chat ${prompt}: JSON tool call preserved without follow-up`);
  }
  {
    const before=await journalIds();
    r=await request('/api/v1/chat/completions','POST',toolRequest('/tool-stream',true));
    assert.equal(r.status,200,await r.clone().text());assert.match(r.headers.get('content-type'),/^text\/event-stream/);
    const frames=sseFrames(await r.text());assert.equal(frames.at(-1),'[DONE]');assert.equal(frames.filter((frame)=>frame==='[DONE]').length,1);
    const chunks=frames.slice(0,-1);assert.ok(chunks.length>=4);assert.ok(chunks.every((chunk)=>chunk.object==='chat.completion.chunk'&&!chunk.error));
    assert.equal(chunks[0].choices[0].delta.role,'assistant');assert.equal(chunks[0].choices[0].delta.content,null);
    const fragments=chunks.flatMap((chunk)=>chunk.choices.flatMap((choice)=>choice.delta.tool_calls??[]));
    assert.ok(fragments.length>=3);assert.ok(fragments.every((call)=>call.index===0));assert.equal(fragments[0].id,expectedCall.id);assert.equal(fragments[0].type,'function');
    assert.ok(fragments.filter((call)=>call.function?.name).length>=2,'function name must span chunks');
    assert.ok(fragments.filter((call)=>call.function?.arguments).length>=2,'arguments must span chunks');
    assert.equal(fragments.map((call)=>call.function?.name??'').join(''),expectedCall.function.name);
    assert.equal(fragments.map((call)=>call.function?.arguments??'').join(''),expectedCall.function.arguments);
    assert.ok(chunks.slice(0,-1).every((chunk)=>chunk.choices[0].finish_reason===null));
    assert.deepEqual(chunks.at(-1).choices[0],{index:0,delta:{},finish_reason:'tool_calls'});
    await singleSuccess(before,r.headers.get('x-gateway-request-id'));
    passed('admin chat /tool-stream: fragmented name and arguments, tool finish and actual DONE');
  }
  {
    // This is a second, explicitly submitted request with a fixture result,
    // not execution of the advertised function or an automatic continuation.
    const manualResult='manually-supplied-tool-result';
    const body={...toolRequest('/tool-json'),messages:[{role:'user',content:'/tool-json'},toolMessage,{role:'tool',tool_call_id:expectedCall.id,content:manualResult}],tool_choice:'none'};
    const before=await journalIds();
    r=await request('/api/v1/chat/completions','POST',body);assert.equal(r.status,200,await r.clone().text());
    const choice=(await r.json()).choices[0];assert.equal(choice.finish_reason,'stop');assert.ok(choice.message.content.includes(manualResult));assert.equal(choice.message.tool_calls,undefined);
    await singleSuccess(before,r.headers.get('x-gateway-request-id'));
    passed('admin chat accepts manually submitted assistant call and matching tool result body');
  }
  for(const prompt of ['/error429','/error500','/business-error','/invalid-json','/tool-error']) { r=await request('/api/v1/chat/completions','POST',{...chat,messages:[{role:'user',content:prompt}]});assert.ok(r.status>=400,`${prompt}: ${r.status}`);const value=await r.json();assert.ok(value.error.code);passed(`sanitized error ${prompt}`); }
  for(const prompt of ['/stream-error','/truncated','/tool-error','/tool-truncated']) {
    r=await request('/api/v1/chat/completions','POST',{...chat,stream:true,messages:[{role:'user',content:prompt}]});assert.equal(r.status,200);
    const text=await r.text();const frames=sseFrames(text);assert.ok(!frames.includes('[DONE]'),'failed streams must not synthesize DONE');
    const error=frames.at(-1).error;assert.ok(error);assert.equal(error.code,prompt.includes('truncated')?'STREAM_TRUNCATED':'upstream_error');
    if(prompt.startsWith('/tool-'))assert.ok(frames.some((frame)=>frame.choices?.[0]?.delta?.tool_calls?.length),'tool failure follows partial tool deltas');
    const result=await request('/api/v1/requests');assert.equal(result.status,200);const record=(await result.json()).find((row)=>row.id===r.headers.get('x-gateway-request-id'));assert.ok(record);assert.equal(record.status,'error');assert.equal(record.error_code,error.code);
    passed(`in-stream error ${prompt} without synthetic DONE`);
  }
  const cancelResponse=await cancelStream({...chat,messages:[{role:'user',content:'/cancel-slow'}],stream:true}); assert.equal(cancelResponse.status,200); const cancelId=cancelResponse.id;
  let records=[];for(let n=0;n<150;n++){records=await (await request('/api/v1/requests')).json();if(records.some(row=>row.id===cancelId&&row.status==='cancelled'))break;await new Promise(r=>setTimeout(r,50));}const cancelRecord=records.find(row=>row.id===cancelId);assert.ok(cancelRecord?.status==='cancelled',`cancel record=${JSON.stringify(cancelRecord)} id=${cancelId}`);passed('cancelled stream recorded and released');
  assert.ok(!JSON.stringify(records).includes('integration-private-prompt'));assert.ok(!JSON.stringify(records).includes(input.secret));passed('request journal excludes prompt and credentials');
  r=await request(`/api/v1/keys/${key.key.id}`,'PATCH',{enabled:false});assert.equal(r.status,200);r=await request('/v1/models','GET',undefined,key.token);assert.equal(r.status,401);passed('disabled key rejected');
  await request(`/api/v1/keys/${key.key.id}`,'PATCH',{enabled:true});r=await request(`/api/v1/keys/${key.key.id}/rotate`,'POST',{});const rotated=await r.json();assert.ok(rotated.token!==key.token);assert.equal((await request('/v1/models','GET',undefined,key.token)).status,401);assert.equal((await request('/v1/models','GET',undefined,rotated.token)).status,200);passed('key rotation revokes old secret');
  r=await request(`/api/v1/provider-connections/${connection.id}`,'PATCH',{base_url:mockBase+'/v1',unknown_field:true});assert.equal(r.status,422);passed('connection patch rejects unknown fields instead of ignoring them');
  r=await fetch(base+'/api/v1/provider-connections',{headers:{Origin:'https://evil.example'}});assert.equal(r.status,403);passed('foreign browser origin rejected');
  r=await request('/api/v1/chat/completions','POST',{...chat,tools:[{}]});assert.equal(r.status,400);passed('malformed tool definition rejected rather than dropped');
  await stop(gateway);gateway=start(args);await ready(base+'/healthz',gateway);r=await request('/v1/chat/completions','POST',chat,rotated.token);assert.equal(r.status,200,await r.clone().text());passed('SQLite and encrypted credentials survive restart');
  await stop(gateway);const db=await readFile(join(data,'data','gateway.sqlite'));assert.ok(!db.includes(Buffer.from(input.secret)));assert.ok(!db.includes(Buffer.from(rotated.token)));assert.ok(!db.includes(Buffer.from('integration-private-prompt')));passed('database stores neither raw credentials nor prompt');
  gateway=start(args);await ready(base+'/healthz',gateway);assert.equal((await fetch(base+'/api/v1/health')).status,401);r=await fetch(base+'/api/v1/health',{headers:{'x-gateway-admin':adminToken}});assert.equal(r.status,200);passed('management authentication is separate');
  console.log(`RESULT ${checks} integration checks passed`);
} finally {for(const child of children)await stop(child);await rm(data,{recursive:true,force:true});}
