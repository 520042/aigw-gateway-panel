import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtemp, mkdir, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';

const exe = process.argv[2];
assert.ok(exe, 'Pass freshly built gatewayd path');
const dir = await mkdtemp(join(tmpdir(), 'gateway-ui-review-'));
const catalog = join(dir, 'plugins');
await mkdir(catalog);
const template = await readFile(new URL('../crates/gateway-plugin-registry/manifests/openai-compatible.toml', import.meta.url), 'utf8');
async function plugin(id, transform = text => text) {
  const folder = join(catalog, id);
  await mkdir(folder);
  await writeFile(join(folder, 'plugin.toml'), transform(template.replace('id = "openai-compatible"', `id = "${id}"`)));
}
await plugin('schema-vendor-demo', text => text
  .replace('default = "OpenAI compatible"', 'default = "Schema vendor demo"')
  .replace('"zh-CN" = "OpenAI 兼容"', '"zh-CN" = "动态字段演示插件"')
  .replace('id = "api_key"', 'id = "vendor_key"\nbinding = "secret"')
  .replace('default = "API key"', 'default = "Vendor credential"')
  .replace('"zh-CN" = "API 密钥"', '"zh-CN" = "演示供应商凭据"')
  .replace('required = false\nsensitive = true', 'required = true\nsensitive = true')
  .replace('default = "Base URL"', 'default = "Vendor endpoint"')
  .replace('"zh-CN" = "接口地址"', '"zh-CN" = "供应商接口地址"'));
await plugin('unsupported-sidecar', text => text.replace('adapter_kind = "openai_compatible"', 'adapter_kind = "sidecar"'));
await plugin('bad-schema', text => text.replace('id = "base_url"', 'id = "unbound_region"'));
await plugin('protected-header', text => text.replace('auth_placement = "bearer"', 'auth_placement = "header"\nauth_header = "Host"'));
const token = randomBytes(32).toString('hex');
const child = spawn(exe, ['--port', '8840', '--data-dir', join(dir, 'data'), '--key-file', join(dir, 'key'), '--plugin-dir', catalog, '--demo'], {
  env: { ...process.env, GATEWAY_ADMIN_TOKEN: token }, stdio: ['ignore', 'pipe', 'pipe'],
});
child.stdout.pipe(process.stdout);
child.stderr.pipe(process.stderr);
child.on('error', error => { console.error(error.message); process.exitCode = 1; });
console.log(`Review URL http://127.0.0.1:8840/app/\nTemporary fixture directory ${dir}\nOne-time review token ${token}`);
process.on('SIGTERM', () => child.kill());
process.on('SIGINT', () => child.kill());
child.on('exit', code => { process.exitCode = code ?? 0; });
