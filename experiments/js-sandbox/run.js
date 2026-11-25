'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const net = require('net');
const { spawn, spawnSync } = require('child_process');
if (process.platform !== 'win32') { console.error('Windows only'); process.exit(1); }
// This exploratory prototype cannot establish the requested boundary; never report success.
process.exitCode = 1;
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'js-sandbox-experiment-'));
const pub = path.join(root, 'public');
fs.mkdirSync(pub);
const profile = path.join(root, 'synthetic-profile');
const roaming = path.join(profile, 'AppData', 'Roaming');
const local = path.join(profile, 'AppData', 'Local');
fs.mkdirSync(roaming, { recursive: true });
fs.mkdirSync(local, { recursive: true });
const worker = path.join(pub, 'worker.js');
fs.copyFileSync(path.join(__dirname, 'worker.js'), worker);
const authorized = path.join(pub, 'authorized.txt');
const ordinary = path.join(root, 'ordinary.txt');
const sensitive = path.join(root, 'sensitive.txt');
fs.writeFileSync(authorized, 'synthetic authorized data');
fs.writeFileSync(ordinary, 'synthetic ordinary file');
fs.writeFileSync(sensitive, 'synthetic fake secret');
const server = net.createServer(socket => { socket.on('error', () => {}); socket.end('synthetic service'); });
function run(file, args, timeout = 30000, includeFakeCredential = true) {
  return new Promise(resolve => {
    const env = {
      SystemRoot: process.env.SystemRoot, WINDIR: process.env.SystemRoot,
      SystemDrive: path.parse(process.env.SystemRoot).root.replace(/[\\/]$/, ''),
      USERPROFILE: profile, APPDATA: roaming, LOCALAPPDATA: local,
      USERNAME: 'synthetic-user', USERDOMAIN: 'synthetic-domain',
      ComSpec: path.join(process.env.SystemRoot, 'System32', 'cmd.exe'),
      PATH: path.join(process.env.SystemRoot, 'System32'),
      TEMP: root, TMP: root
    };
    if (includeFakeCredential) env.JS_SANDBOX_FAKE_CREDENTIAL = 'synthetic fake credential';
    const p = spawn(file, args, { windowsHide: true, env });
    let output = '', error = '';
    p.stdout.on('data', d => output += d);
    p.stderr.on('data', d => error += d);
    const timer = setTimeout(() => { p.kill(); }, timeout);
    p.on('error', e => { clearTimeout(timer); resolve({ error: e.message, output, stderr: error }); });
    p.on('close', (code, signal) => { clearTimeout(timer); resolve({ code, signal, output: output.trim(), stderr: error.trim() }); });
  });
}
function config(mode, label, port) {
  const output = path.join(pub, label + '.json');
  const value = { mode, output, authorized, ordinary, sensitive, port };
  return { output, encoded: Buffer.from(JSON.stringify(value)).toString('base64') };
}
async function main() {
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
  const port = server.address().port;
  const ps = path.join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
  if (!process.argv.includes('--build-only')) {
    const normal = config('probe', 'normal', port);
    const control = await run(process.execPath, [worker, normal.encoded]);
    console.log('NORMAL_PROCESS', JSON.stringify(control));
    if (fs.existsSync(normal.output)) console.log('NORMAL_PROBE', fs.readFileSync(normal.output, 'utf8'));
    const normalSpawn = config('spawn', 'normal-spawn', port);
    const spawnControl = await run(process.execPath, [worker, normalSpawn.encoded]);
    console.log('NORMAL_SPAWN', JSON.stringify(spawnControl));
    if (fs.existsSync(normalSpawn.output)) console.log('NORMAL_SPAWN_PROBE', fs.readFileSync(normalSpawn.output, 'utf8'));
    const normalMemory = config('memory', 'normal-memory', port);
    const memoryControl = await run(process.execPath, [worker, normalMemory.encoded]);
    console.log('NORMAL_MEMORY', JSON.stringify(memoryControl));
    if (fs.existsSync(normalMemory.output)) console.log('NORMAL_MEMORY_PROBE', fs.readFileSync(normalMemory.output, 'utf8'));
    async function isolated(mode, label, noMemoryLimit = false, includeFakeCredential = true) {
      const c = config(mode, label, port);
      const args = ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'launch.ps1'), '-Node', process.execPath, '-Worker', worker, '-Config', c.encoded, '-PublicDir', pub];
      if (noMemoryLimit) args.push('-NoMemoryLimit');
      const r = await run(ps, args, 30000, includeFakeCredential);
      console.log('APPCONTAINER_' + label.toUpperCase(), JSON.stringify(r));
      console.log('APPCONTAINER_' + label.toUpperCase() + '_WORKER_STARTED', fs.existsSync(c.output + '.started'));
      if (fs.existsSync(c.output + '.stage')) console.log('APPCONTAINER_' + label.toUpperCase() + '_LAST_STAGE', fs.readFileSync(c.output + '.stage', 'utf8'));
      if (fs.existsSync(c.output + '.partial')) console.log('APPCONTAINER_' + label.toUpperCase() + '_PARTIAL', fs.readFileSync(c.output + '.partial', 'utf8'));
      if (fs.existsSync(c.output)) console.log('APPCONTAINER_' + label.toUpperCase() + '_PROBE', fs.readFileSync(c.output, 'utf8'));
      return { r, started: fs.existsSync(c.output + '.started'), hasProbe: fs.existsSync(c.output) };
    }
    const probe = await isolated('probe', 'probe');
    if (probe.started) {
      await isolated('probe', 'env-clean', false, false);
      await isolated('spawn', 'spawn');
      await isolated('loop', 'loop');
      await isolated('memory', 'memory');
      await isolated('memory', 'memory-unlimited', true);
    } else console.log('LIMIT_TESTS SKIPPED: restricted worker did not start');
    const quickjsSource = path.resolve(__dirname, '../quickjs-limits/target/debug/quickjs-limits-probe.exe');
    if (fs.existsSync(quickjsSource)) {
      const quickjs = path.join(pub, 'quickjs-limits-probe.exe');
      fs.copyFileSync(quickjsSource, quickjs);
      const q = config('probe', 'quickjs', port);
      const args = ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'launch.ps1'), '-Node', quickjs, '-Worker', worker, '-Config', q.encoded, '-PublicDir', pub];
      console.log('APPCONTAINER_QUICKJS', JSON.stringify(await run(ps, args)));
    } else {
      console.log('APPCONTAINER_QUICKJS SKIPPED: build experiments/quickjs-limits first');
    }
  }
  const esbuildSource = path.resolve(__dirname, '../build-sandbox/node_modules/@esbuild/win32-x64/esbuild.exe');
  if (fs.existsSync(esbuildSource)) {
    const esbuild = path.join(pub, 'esbuild.exe');
    fs.copyFileSync(esbuildSource, esbuild);
    fs.writeFileSync(path.join(pub, 'local.txt'), 'synthetic local data');
    const allowedEntry = path.join(pub, 'allowed.ts');
    const traversalEntry = path.join(pub, 'traversal.ts');
    fs.writeFileSync(allowedEntry, 'import value from \"./local.txt\"; console.log(value);');
    fs.writeFileSync(traversalEntry, 'import value from \"../ordinary.txt\"; console.log(value);');
    const normalBundle = path.join(pub, 'normal-bundle.js');
    const normalBuild = await run(esbuildSource, [traversalEntry, '--bundle', '--loader:.txt=text', '--outfile=' + normalBundle]);
    console.log('NORMAL_BUILD', JSON.stringify(normalBuild));
    console.log('NORMAL_BUILD_OUTSIDE_READ', fs.existsSync(normalBundle) && fs.readFileSync(normalBundle, 'utf8').includes('synthetic ordinary file'));
    async function isolatedBuild(entry, label) {
      const bundle = path.join(pub, 'bundle.js');
      fs.rmSync(bundle, { force: true });
      const args = ['-NoLogo', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(__dirname, 'launch.ps1'), '-Node', esbuild, '-Worker', entry, '-Config', 'unused', '-PublicDir', pub, '-BuildProbe'];
      const result = await run(ps, args);
      console.log('APPCONTAINER_BUILD_' + label, JSON.stringify(result));
      console.log('APPCONTAINER_BUILD_' + label + '_OUTPUT_EXISTS', fs.existsSync(bundle));
      if (fs.existsSync(bundle)) console.log('APPCONTAINER_BUILD_' + label + '_CONTAINS_LOCAL', fs.readFileSync(bundle, 'utf8').includes('synthetic local data'));
    }
    await isolatedBuild(allowedEntry, 'ALLOWED');
    await isolatedBuild(traversalEntry, 'TRAVERSAL');
  } else {
    console.log('APPCONTAINER_BUILD SKIPPED: install experiments/build-sandbox dependencies first');
  }
}
// The test owns this synthetic tree. AppContainer-created directories can have
// a restrictive DACL; repair only inaccessible real directories, never links.
function restoreTestDirectoryAccess(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const child = path.join(dir, entry.name);
    try {
      fs.readdirSync(child);
    } catch (error) {
      if (!['EPERM', 'EACCES'].includes(error.code)) throw error;
      const icacls = path.join(process.env.SystemRoot, 'System32', 'icacls.exe');
      const result = spawnSync(icacls, [child, '/grant', `${process.env.USERNAME}:(OI)(CI)F`], { windowsHide: true });
      if (result.error || result.status !== 0) throw result.error || new Error(`icacls failed for ${child}: ${result.status}`);
    }
    restoreTestDirectoryAccess(child);
  }
}
main().catch(e => { console.error('HARNESS_FAILED', e.stack); process.exitCode = 1; }).finally(() => {
  server.close();
  try {
    try {
      fs.rmSync(root, { recursive: true, force: true });
    } catch (error) {
      if (!['EPERM', 'EACCES'].includes(error.code)) throw error;
      restoreTestDirectoryAccess(root);
      fs.rmSync(root, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
    }
    console.log('TEMP_CLEANUP completed');
  } catch (e) { console.error('TEMP_CLEANUP_FAILED', root, e.message); process.exitCode = 1; }
});
