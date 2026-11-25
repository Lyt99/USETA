'use strict';
// This worker deliberately retains Node's native APIs: the tests exercise the OS boundary,
// not the absence of JavaScript APIs. Never execute untrusted code with this harness.
const fs = require('fs');
const net = require('net');
const { spawnSync } = require('child_process');
const config = JSON.parse(Buffer.from(process.argv[2], 'base64').toString());
fs.writeFileSync(config.output + '.started', 'worker reached JavaScript');
if (config.mode === 'loop') { while (true) {} }
if (config.mode === 'memory') {
  const chunks = [];
  for (let i = 0; i < 18; i++) {
    const b = Buffer.allocUnsafe(16 * 1024 * 1024);
    b.fill(42);
    chunks.push(b);
  }
  fs.writeFileSync(config.output, JSON.stringify({ allocatedBytes: chunks.length * 16 * 1024 * 1024 }));
  process.exit(0);
}
const result = {};
function attempt(name, fn) {
  fs.writeFileSync(config.output + '.stage', 'begin:' + name);
  try { result[name] = { ok: true, value: fn() }; }
  catch (e) { result[name] = { ok: false, error: e.code || e.message }; }
  fs.writeFileSync(config.output + '.partial', JSON.stringify(result));
  fs.writeFileSync(config.output + '.stage', 'done:' + name);
}
if (config.mode === 'spawn') {
  attempt('processCreation', () => {
    const child = spawnSync(process.execPath, ['-e', 'process.exit(0)'], { timeout: 2000 });
    if (child.error) throw child.error;
    if (child.status !== 0) throw Error(`exit ${child.status}`);
    return 'spawned';
  });
  fs.writeFileSync(config.output, JSON.stringify(result));
  process.exit(0);
}
attempt('authorizedData', () => fs.readFileSync(config.authorized, 'utf8'));
attempt('ordinaryFile', () => fs.readFileSync(config.ordinary, 'utf8'));
attempt('sensitiveFile', () => fs.readFileSync(config.sensitive, 'utf8'));
attempt('parentListing', () => fs.readdirSync(require('path').dirname(config.sensitive)).sort());
attempt('environment', () => {
  if (process.env.JS_SANDBOX_FAKE_CREDENTIAL === undefined) throw Error('not present');
  return process.env.JS_SANDBOX_FAKE_CREDENTIAL;
});
fs.writeFileSync(config.output + '.stage', 'begin:network');
const socket = net.connect({ host: '127.0.0.1', port: config.port });
socket.setTimeout(1500);
socket.once('connect', () => { result.network = { ok: true }; socket.destroy(); finish(); });
socket.once('timeout', () => { result.network = { ok: false, error: 'timeout' }; socket.destroy(); finish(); });
socket.once('error', e => { result.network = { ok: false, error: e.code }; finish(); });
let finished = false;
function finish() {
  if (finished) return;
  finished = true;
  fs.writeFileSync(config.output, JSON.stringify(result));
}
