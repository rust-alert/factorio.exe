// F6 同宿主失败重试探针：在同一个宿主实例上先让一次 emulate 失败，再重试真实安装。
// 由 scripts/desktop-acceptance.ps1 启动并在真实窗口首帧后发送关闭消息。
import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';

function arg(name, fallback = null) {
  const idx = process.argv.indexOf(`--${name}`);
  return idx >= 0 && process.argv[idx + 1] ? process.argv[idx + 1] : fallback;
}

const pkg = arg('package');
const install = arg('install');
const bad = arg('bad');
const resultPath = arg('result');
if (!pkg || !install || !bad || !resultPath) {
  console.error('usage: node scripts/desktop-retry.mjs --package <dist/index.js> --install <path> --bad <missing-path> --result <json>');
  process.exit(2);
}

const require = createRequire(import.meta.url);
const { loadFactorio } = require(path.resolve(pkg));
const host = loadFactorio();
const initial = host.sessionState();

let badError = null;
try {
  host.emulate(bad);
} catch (error) {
  badError = String(error && error.message ? error.message : error);
}
const afterFailure = host.sessionState();

let retryError = null;
try {
  host.emulate(install);
} catch (error) {
  retryError = String(error && error.message ? error.message : error);
}
const afterRetry = host.sessionState();

const report = {
  schema: 'factorio.desktop.retry/v1',
  badPath: bad,
  badError,
  initial,
  afterFailure,
  retryError,
  afterRetry,
};
fs.mkdirSync(path.dirname(path.resolve(resultPath)), { recursive: true });
fs.writeFileSync(resultPath, JSON.stringify(report, null, 2));
console.log(JSON.stringify(report));
process.exit(0);