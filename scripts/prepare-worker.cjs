const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const profile = process.argv[2];
if (!['debug', 'release'].includes(profile)) throw new Error('Expected debug or release profile');
const root = path.resolve(__dirname, '..');
const version = execFileSync('rustc', ['-vV'], { encoding: 'utf8' });
const target = version.match(/^host: (.+)$/m)?.[1];
if (!target) throw new Error('Cannot determine Rust host target');
const suffix = process.platform === 'win32' ? '.exe' : '';
const source = path.join(root, 'target', profile, `plugin-sandbox-worker${suffix}`);
const directory = path.join(root, 'src-tauri', 'binaries');
fs.mkdirSync(directory, { recursive: true });
fs.copyFileSync(source, path.join(directory, `plugin-sandbox-worker-${target}${suffix}`));
