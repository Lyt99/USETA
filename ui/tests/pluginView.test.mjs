import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { build } from 'esbuild';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const source = fileURLToPath(new URL('../src/PluginView.tsx', import.meta.url));
const bundle = await build({ entryPoints: [source], bundle: true, write: false, platform: 'node', format: 'cjs', jsx: 'automatic', packages: 'external', logLevel: 'silent' });
const module = { exports: {} };
new Function('module', 'exports', 'require', bundle.outputFiles[0].text)(module, module.exports, createRequire(source));
const { PluginView } = module.exports;
const unexpectedAction = () => { throw new Error('unexpected action during render'); };
function render(root) {
  return renderToStaticMarkup(React.createElement(PluginView, {
    view: { pluginId: 'daily', label: '今日计划', root }, versionId: 3, tasks: [],
    renderTask: unexpectedAction, createTask: unexpectedAction
  }));
}

test('nested plugin form displays task input, submit control and today default', () => {
  const html = render({ type: 'group', title: '临时计划', children: [{
    type: 'taskForm', id: 'quick_add', placeholder: '添加临时事项', submitLabel: '添加',
    defaults: { description: '', project: '', listId: null, dueAt: 'today', customFields: {} }
  }] });
  assert.match(html, /临时计划/);
  assert.match(html, /任务标题/);
  assert.match(html, /添加临时事项/);
  assert.match(html, /今天结束时/);
  assert.match(html, /<button[^>]*disabled[^>]*>添加<\/button>/);
});

test('untrusted plugin labels are rendered as text rather than HTML', () => {
  const html = render({ type: 'taskForm', id: 'quick_add', placeholder: '<script>alert(1)</script>', submitLabel: '添加',
    defaults: { description: '', project: '', listId: null, dueAt: null, customFields: {} } });
  assert.doesNotMatch(html, /<script>/);
  assert.match(html, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
});
