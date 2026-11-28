import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { transform } from 'esbuild';

const source = await readFile(new URL('../src/pluginPermissions.ts', import.meta.url), 'utf8');
const { code } = await transform(source, { loader: 'ts', format: 'esm', target: 'node18' });
const { describePluginPermissions } = await import(`data:text/javascript;base64,${Buffer.from(code).toString('base64')}`);

test('create permission is described as user-submitted task creation', () => {
  const text = describePluginPermissions(['tasks.read', 'tasks.create']);
  assert.match(text, /tasks\.read.*读取任务内容/);
  assert.match(text, /tasks\.create.*提交插件表单时创建任务/);
});

test('unsupported capabilities are not presented as authorized', () => {
  assert.match(describePluginPermissions(['network']), /network.*当前不支持/);
  assert.equal(describePluginPermissions([]), '无');
});
