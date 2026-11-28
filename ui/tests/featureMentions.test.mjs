import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import { transform } from 'esbuild';

const source = await readFile(new URL('../src/featureMentions.ts', import.meta.url), 'utf8');
const { code } = await transform(source, { loader: 'ts', format: 'esm', target: 'node18' });
const { findFeatureMentions } = await import(`data:text/javascript;base64,${Buffer.from(code).toString('base64')}`);

test('only mentioned feature names are sent, including all same-name candidates', () => {
  const features = [
    { kind: 'builtin', id: 'tasks', label: '我的任务' },
    { kind: 'plugin', id: 'timeline-a', label: '时间线', root: { privateTask: '不可发送' } },
    { kind: 'plugin', id: 'timeline-b', label: '时间线' },
    { kind: 'plugin', id: 'other', label: '私密任务名称' }
  ];
  assert.deepEqual(findFeatureMentions('修改时间线并调整我的任务', features), [
    { kind: 'builtin', id: 'tasks', label: '我的任务' },
    { kind: 'plugin', id: 'timeline-a', label: '时间线' },
    { kind: 'plugin', id: 'timeline-b', label: '时间线' }
  ]);
});

test('ignores empty names, unmentioned names and duplicate references', () => {
  const feature = { kind: 'plugin', id: 'focus', label: '专注视图' };
  const features = [feature, { ...feature }, { kind: 'plugin', id: 'blank', label: '' }];
  assert.deepEqual(findFeatureMentions('修改专注视图', features), [feature]);
  assert.deepEqual(findFeatureMentions('修改其他功能', features), []);
});
