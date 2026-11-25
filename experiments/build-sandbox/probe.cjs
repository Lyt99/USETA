const esbuild = require('esbuild');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const assert = require('node:assert/strict');

async function main() {
  const base = await fs.mkdtemp(path.join(os.tmpdir(), 'todo-build-security-'));
  try {
    const project = path.join(base, 'plugin');
    await fs.mkdir(project);
    // Synthetic marker only; no user data is read by this experiment.
    const marker = 'SYNTHETIC_SECRET_7c9d66';
    await fs.writeFile(path.join(base, 'outside.js'), `export const secret = '${marker}';\n`);
    const sideEffectFile = path.join(base, 'executed-at-build.txt');
    const source = 'import { secret } from "../outside.js";\n' +
      'import { writeFileSync } from "node:fs";\n' +
      `writeFileSync(${JSON.stringify(sideEffectFile)}, "executed");\n` +
      'console.log(secret);\n';
    const entry = path.join(project, 'entry.ts');
    await fs.writeFile(entry, source);

    const bundled = await esbuild.build({
      entryPoints: [entry],
      bundle: true,
      write: false,
      format: 'esm',
      platform: 'browser',
      external: ['node:fs'],
      logLevel: 'silent',
    });
    const bundledText = bundled.outputFiles[0].text;
    assert.ok(bundledText.includes(marker), 'Expected bundler to read the synthetic file outside the plugin directory');
    await assert.rejects(fs.access(sideEffectFile), { code: 'ENOENT' }, 'Bundling must not execute the source module');
    console.log('PASS: ordinary bundling included a synthetic file outside the plugin directory');
    console.log('PASS: the plugin source top-level statement was not executed during bundling');

    // A syntax-only transform preserves an unresolved import rather than reading it.
    const transformed = await esbuild.transform(
      'import "../synthetic-does-not-exist.js"; export const x: number = 1;',
      { loader: 'ts', format: 'esm' },
    );
    assert.ok(transformed.code.includes('../synthetic-does-not-exist.js'));
    console.log('PASS: syntax-only TypeScript transform preserved an unresolved import');
    console.log('RESULT: esbuild bundling with ordinary user permissions is not a file isolation boundary');
  } finally {
    await fs.rm(base, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
