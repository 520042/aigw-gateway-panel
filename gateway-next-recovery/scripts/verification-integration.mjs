import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer } from 'node:net';

const exe=process.argv[2]; assert.ok(exe,'Pass gatewayd executable');
const dir=await mkdtemp(join(tmpdir(),'gateway-model-verification-'));
// The gateway has no unauthenticated management mode, so this suite mints its
// own throwaway token for the lifetime of the temporary instance.
const adminToken='verification-integration-token-'+Math.random().toString(16).slice(2).padEnd(16,'0');
const children=new Set();let checks=0;
async function port(){const s=createServer();await new Promise(r=>s.listen(0,'127.0.0.1',r));const p=s.address().port;await new Promise(r=>s.close(r));return p;}
function start(args){const c=spawn(exe,args,{stdio:['ignore','pipe','pipe']});children.add(c);let output='';c.stdout.on('data',b=>output+=b);c.stderr.on('data',b=>output+=b);c.output=()=>output;return c;}
async function stop(c){if(c.exitCode===null){const p=new Promise(r=>c.once('exit',r));c.kill();await p;}children.delete(c);}
async function ready(url,c){for(let i=0;i<100;i++){if(c.exitCode!==null)throw Error(c.output());try{if((await fetch(url)).ok)return;}catch{}await new Promise(r=>setTimeout(r,50));}throw Error(c.output());}
function pass(s){checks++;console.log('PASS '+s);}
try{
 const p=await port(),m=await port(),base=`http://127.0.0.1:${p}`,mock=`http://127.0.0.1:${m}`;
 const mockProcess=start(['--mock-only','--port',String(m)]);await ready(mock+'/v1/models',mockProcess);
 const args=['--port',String(p),'--data-dir',join(dir,'data'),'--key-file',join(dir,'secrets/key'),'--admin-token',adminToken];
 let server=start(args);await ready(base+'/healthz',server);
 async function api(path,method='GET',value){const r=await fetch(base+path,{method,headers:{'x-gateway-admin':adminToken,...(value===undefined?{}:{'content-type':'application/json'})},body:value===undefined?undefined:JSON.stringify(value),signal:AbortSignal.timeout(45000)});const text=await r.text();return {status:r.status,value:text?JSON.parse(text):null};}
 const payload={name:'auto-verification-test',base_url:mock+'/v1',auth_kind:'none',enabled:true,allow_private:true,models:['demo-chat','probe-empty','probe-missing','probe-rate'],verification:{enabled:true,models:['demo-chat','probe-empty','probe-missing','probe-rate']}};
 let result=await api('/api/v1/sources','POST',payload);assert.equal(result.status,201,JSON.stringify(result));const id=result.value.id;const path=`/api/v1/sources/${id}`;
 async function state(){const r=await api(path+'/verification');assert.equal(r.status,200,JSON.stringify(r));return r.value;}
 async function finish(){for(let i=0;i<200;i++){const s=await state();if(s.batches.length&&!s.batches.some(b=>b.queued||b.running))return s;await new Promise(r=>setTimeout(r,50));}throw Error('jobs failed to finish');}
 let s=await finish();assert.equal(s.checks.find(c=>c.model==='demo-chat').status,'available');assert.equal(s.checks.find(c=>c.model==='probe-empty').status,'inconclusive');assert.equal(s.checks.find(c=>c.model==='probe-missing').status,'unavailable');assert.equal(s.checks.find(c=>c.model==='probe-rate').status,'inconclusive');assert.equal(s.automatic_attempts_today,4);pass('source creation triggers selected model checks with independent outcomes');
 const initialBatches=s.batches.length;
 for(let i=0;i<5;i++)await state();s=await state();assert.equal(s.batches.length,initialBatches);assert.equal(s.automatic_attempts_today,4);pass('GET reads do not schedule or charge probes');
 result=await api(path,'PUT',payload);assert.equal(result.status,200);s=await state();assert.equal(s.automatic_attempts_today,4);assert.equal(s.batches.length,initialBatches);pass('identical source saves do not trigger another automatic batch');
 result=await api(path+'/verification','POST',{models:['demo-chat','probe-slow']});assert.equal(result.status,400);pass('manual verification rejects models outside selected source');
 const next={...payload,models:['demo-chat'],verification:{enabled:true,models:['demo-chat']}};assert.equal((await api(path,'PUT',next)).status,200);
 s=await state();assert.equal(s.checks.find(c=>c.model==='demo-chat').status,'stale');const count=s.automatic_attempts_today;
 assert.equal((await api(path+'/sync','POST',{})).status,200);s=await finish();assert.equal(s.checks.find(c=>c.model==='demo-chat').status,'available');assert.equal(s.automatic_attempts_today,count+1);pass('explicit sync validates a stale selected model');
 const after=s.automatic_attempts_today;const batches=s.batches.length;assert.equal((await api(path+'/sync','POST',{})).status,200);s=await state();assert.equal(s.automatic_attempts_today,after);assert.equal(s.batches.length,batches);pass('same model sync does not repeat an existing current check');
 const edited={...next,name:'renamed source'};assert.equal((await api(path,'PUT',edited)).status,200);s=await state();assert.equal(s.checks.find(c=>c.model==='demo-chat').status,'available');pass('rename does not invalidate model identity');
 const slow={...edited,models:['demo-chat','probe-slow'],verification:{enabled:true,models:['probe-slow']}};assert.equal((await api(path,'PUT',slow)).status,200);let active;
 for(let i=0;i<100;i++){s=await state();active=s.batches.find(b=>b.jobs.some(j=>j.model==='probe-slow'&&j.status==='running'));if(active)break;await new Promise(r=>setTimeout(r,30));}assert.ok(active);assert.equal((await api(path+'/verification/stop','POST',{batch_id:active.id})).status,200);s=await finish();assert.equal(s.batches.find(b=>b.id===active.id).running,0);assert.ok(!s.checks.some(c=>c.model==='probe-slow'&&c.status==='available'));pass('stop cancels queued and in-flight verification without false success');
 const disabled={...slow,verification:{enabled:false,models:['probe-slow']}};assert.equal((await api(path,'PUT',disabled)).status,200);s=await state();const frozen=s.automatic_attempts_today;await stop(server);server=start(args);await ready(base+'/healthz',server);s=await state();assert.equal(s.automatic_attempts_today,frozen);assert.ok(!s.batches.some(b=>b.queued||b.running));pass('restart preserves results and never replays completed or stopped work');
 const manual=await api(path+'/test','POST',{model:'demo-chat'});assert.equal(manual.status,200,JSON.stringify(manual));assert.equal(manual.value.status,'available');assert.equal(manual.value.applied,true);assert.ok(manual.value.request_id);pass('single model test returns actual persisted outcome not unconditional verified');
 const many={...payload,name:'too-many',models:Array.from({length:21},(_,i)=>'m'+i),verification:{enabled:true,models:Array.from({length:21},(_,i)=>'m'+i)}};assert.equal((await api('/api/v1/sources','POST',many)).status,400);pass('automatic verification requires at most twenty selected models');
 assert.equal((await api(path,'DELETE')).status,204);assert.equal((await api(path+'/verification')).status,404);pass('source deletion removes verification state');
 console.log(`RESULT ${checks} model verification integration checks passed`);
}finally{for(const child of children)await stop(child);await rm(dir,{recursive:true,force:true});}
