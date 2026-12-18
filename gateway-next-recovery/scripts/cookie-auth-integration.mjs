// Cookie authentication: an operator's own browser session, sent as the Cookie
// header.
//
// Several upstreams expose no API key at all — they authenticate a browser
// session. Such a transcript contains spaces and semicolons, which the header
// placement refuses on purpose because a *token* must not contain them. This
// suite proves the separate placement accepts a real-shaped cookie, that the
// upstream receives it verbatim, and that a transcript carrying a line break is
// still refused (it would split the header and smuggle new ones).
import assert from 'node:assert/strict';
let checks = 0;
const pass = name => { checks++; console.log(`PASS ${name}`); };
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtemp, rm, mkdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
const dir = await mkdtemp(join(tmpdir(), 'cookie-'));
const pluginDir = join(dir, 'plugins');
await mkdir(join(pluginDir, 'cookiep'), { recursive: true });
await writeFile(join(pluginDir, 'cookiep', 'plugin.toml'), `
id = "cookie-app"
version = "1.0.0"
api_version = 1
adapter_kind = "openai_compatible"
name = { default = "Cookie app", translations = { "zh-CN" = "Cookie 应用" } }
[capabilities]
chat = true
streaming = true
tool_calling = false
embeddings = false
vision = false
reranking = false
logs_sensitive_data = false
[[auth_schema.fields]]
id = "api_key"
label = { default = "Session cookie", translations = { "zh-CN" = "会话 Cookie" } }
kind = "secret"
required = true
sensitive = true
[model_policy]
allow_custom = true
models = []
[protocol_profile]
chat_path = "chat"
models_path = "models"
auth_placement = "cookie"
`);

let sawCookie = null;
const up = createServer((req, res) => {
  sawCookie = req.headers.cookie ?? null;
  res.setHeader('content-type','application/json');
  if (req.url.endsWith('/models')) return res.end(JSON.stringify({object:'list',data:[{id:'m1'}]}));
  res.end(JSON.stringify({id:'c1',object:'chat.completion',created:1,model:'m1',choices:[{index:0,finish_reason:'stop',message:{role:'assistant',content:'ok'}}]}));
});
const listen = s => new Promise(r => s.listen(0,'127.0.0.1',()=>r(s.address().port)));
const upPort = await listen(up);
const reserve = createServer();
const port = await listen(reserve);
await new Promise(r => reserve.close(r));
const base = `http://127.0.0.1:${port}`;
const admin = randomBytes(32).toString('hex');
const child = spawn(exe, ['--port',String(port),'--data-dir',join(dir,'data'),'--key-file',join(dir,'key'),'--plugin-dir',pluginDir],
  { env: { ...process.env, GATEWAY_ADMIN_TOKEN: admin }, stdio:['ignore','pipe','pipe'] });
let out=''; child.stdout.on('data',b=>out+=b); child.stderr.on('data',b=>out+=b);
for (let i=0;i<200;i++){ try{ if((await fetch(base+'/healthz')).ok) break }catch{} await new Promise(r=>setTimeout(r,80)); }
const api = async (p,m='GET',b)=>{ const r=await fetch(base+'/api/v1'+p,{method:m,headers:{'x-gateway-admin':admin,'content-type':'application/json'},body:b===undefined?undefined:JSON.stringify(b)}); const t=await r.text(); let v=null; try{v=t?JSON.parse(t):null}catch{v=t} return {status:r.status,value:v}; };

// 一段真实形状的 Cookie：含空格、分号、等号 —— Header 认证会拒绝它
const cookie = 'hy_user=abc123; hy_token=xyz789; _ga=GA1.2.3.4';
const src = await api('/provider-connections','POST',{
  implementation_kind:'first_party', capabilities:['chat','stream','models','tools'],
  display_name:'cookie source', provider_id:'cookie-app', implementation_id:'cookie-app',
  base_url:`http://127.0.0.1:${upPort}/v1`,
  auth_kind:'api_key', enabled:true, allow_private:true, models:['m1'], secret: cookie });
const skipped = (await api('/plugins')).value?.skipped ?? [];
assert.deepEqual(skipped, [], 'the test manifest must load');
assert.equal(src.status, 201, `a cookie transcript must be accepted: ${JSON.stringify(src.value)}`);
pass('a cookie transcript is accepted as a credential');

const synced = await api(`/provider-connections/${src.value.id}/sync`,'POST',{});
assert.equal(synced.status, 200, JSON.stringify(synced.value));
assert.equal(sawCookie, cookie, 'the upstream must receive the cookie verbatim');
pass('the upstream receives the cookie verbatim on sync');

const key = await api('/keys','POST',{label:'k'});
const chat = await fetch(base+'/v1/chat/completions',{method:'POST',headers:{authorization:'Bearer '+key.value.token,'content-type':'application/json'},
  body: JSON.stringify({model:'m1', messages:[{role:'user',content:'hi'}]})});
const body = await chat.text();
assert.equal(chat.status, 200, body);
assert.equal(sawCookie, cookie, 'the upstream must receive the cookie on the chat call');
pass('a chat request is authenticated with the same cookie');

// 带换行的 Cookie 必须被拒绝（否则会注入额外请求头）
const bad = await api('/provider-connections','POST',{
  implementation_kind:'first_party', capabilities:['chat','stream','models'],
  display_name:'inject', provider_id:'cookie-app', implementation_id:'cookie-app',
  base_url:`http://127.0.0.1:${upPort}/v1`, auth_kind:'api_key', enabled:true, allow_private:true,
  models:['m1'], secret: 'a=1\r\nX-Injected: yes' });
assert.equal(bad.status, 201, JSON.stringify(bad));
const badSync = await api(`/provider-connections/${bad.value.id}/sync`,'POST',{});
assert.equal(badSync.status, 400, JSON.stringify(badSync));
assert.equal(badSync.value.error.code, 'source_secret_invalid');
pass('a cookie containing a line break is refused at use, not smuggled into headers');

console.log(`RESULT ${checks} cookie auth checks passed`);
child.kill(); await new Promise(r=>child.once('exit',r)); up.close();
await rm(dir,{recursive:true,force:true});
