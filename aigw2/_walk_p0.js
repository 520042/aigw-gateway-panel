/* P0 三屏走查 v2：精确定位 manual 平台的向导 + 粘贴识别 */
const { spawn } = require('child_process');
const fs = require('fs');
const proc = spawn('C:/Program Files/Google/Chrome/Application/chrome.exe', [
  '--headless=new', '--remote-debugging-port=9989', '--user-data-dir=C:/Windows/Temp/_aigw_p0c',
  '--no-first-run', '--disable-gpu', '--window-size=1440,1400', 'about:blank',
], { stdio: 'ignore' });

setTimeout(async () => {
  try {
    const t = await (await fetch('http://127.0.0.1:9989/json/list')).json();
    const ws = new WebSocket(t.find((x) => x.type === 'page').webSocketDebuggerUrl);
    let id = 0; const pending = new Map(); const errs = [];
    ws.addEventListener('message', (e) => {
      const m = JSON.parse(e.data);
      if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
      else if (m.method === 'Runtime.exceptionThrown') {
        errs.push((m.params.exceptionDetails?.text || '') + String(m.params.exceptionDetails?.exception?.description || '').slice(0, 140));
      }
    });
    await new Promise((res, rej) => { ws.addEventListener('open', res); ws.addEventListener('error', rej); });
    const send = (mm, pp) => new Promise((res) => { const i = ++id; pending.set(i, res); ws.send(JSON.stringify({ id: i, method: mm, params: pp || {} })); });
    const ev = async (x) => { const r = await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true }); return r.result.result.value; };
    await send('Page.enable'); await send('Runtime.enable'); await send('Network.enable');
    await send('Network.setCacheDisabled', { cacheDisabled: true });
    await send('Page.navigate', { url: 'http://127.0.0.1:8800/' });
    await new Promise((r) => setTimeout(r, 2600));
    await send('Runtime.evaluate', { expression: 'location.hash="#/sources"' });
    await new Promise((r) => setTimeout(r, 2600));
    // 直接进选择器
    await ev("[...document.querySelectorAll('button')].find(b=>b.textContent.includes('接入新源')).click()");
    await new Promise((r) => setTimeout(r, 1400));
    // 找一个「未接入 + 无方式标签(manual)」的行
    const opened = await ev(`(function(){
      const rows=[...document.querySelectorAll('.src-row.static')];
      const row=rows.find(r=>{
        const btn=[...r.querySelectorAll('button')].find(b=>b.textContent.trim()==='接入');
        return btn && !r.querySelector('.ac-tag');
      });
      if(!row) return '';
      const btn=[...row.querySelectorAll('button')].find(b=>b.textContent.trim()==='接入');
      return row.querySelector('.nm')?.textContent + '|' + (btn?btn.className:'');
    })()`);
    console.log('选中 manual 平台:', opened);
    await ev("[...document.querySelectorAll('.src-row.static')].find(r=>{const b=[...r.querySelectorAll('button')].find(x=>x.textContent.trim()==='接入');return b && !r.querySelector('.ac-tag');})?.querySelector('button.btn.pri')?.click()");
    await new Promise((r) => setTimeout(r, 1300));
    console.log('向导步骤条:', await ev("(document.querySelector('.wiz-steps')?.textContent||'(无)').replace(/\\s+/g,' ')"));
    console.log('向导标题:', await ev("[...document.querySelectorAll('.card-t')].map(x=>x.textContent.trim()).join(' | ')"));
    console.log('引导 Note:', await ev("(document.querySelector('.src-split .note')?.textContent||'').slice(0,46)"));
    await ev(`(function(){const ta=document.querySelector('textarea');if(ta){const d=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value');d.set.call(ta,'SESSDATA=aa; bili_jct=bb; DedeUserID=123');ta.dispatchEvent(new Event('input',{bubbles:true}));}})()`);
    await new Promise((r) => setTimeout(r, 1500));
    console.log('边粘边识别:', await ev("[...document.querySelectorAll('.faint.fs-xs')].map(x=>x.textContent).find(t=>t&&t.includes('识别到')) || '(未出现)'"));
    console.log('保存按钮可用:', await ev("(function(){const b=[...document.querySelectorAll('button')].find(x=>x.textContent.trim()==='保存并验活');return b? !b.disabled : '(无按钮)';})()"));
    const s2 = await send('Page.captureScreenshot', { format: 'png' });
    if (s2?.result?.data) fs.writeFileSync('C:/Users/liang.zhao/Downloads/网关项目/_p0_wizard.png', Buffer.from(s2.result.data, 'base64'));
    // 右栏
    console.log('右栏配置:', await ev("[...document.querySelectorAll('.kv')].slice(-1).map(k=>k.textContent.replace(/\\s+/g,' ').slice(0,80)).join('')"));
    console.log('errs:', errs.length, errs.slice(0, 1));
  } catch (e) { console.log('ERR', e.message); }
  proc.kill();
}, 1500);
