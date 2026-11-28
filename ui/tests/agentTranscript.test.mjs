import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { build } from 'esbuild';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const source = fileURLToPath(new URL('../src/AgentTranscript.tsx', import.meta.url));
const bundle = await build({ entryPoints: [source], bundle: true, write: false, platform: 'node', format: 'cjs', jsx: 'automatic', packages: 'external', logLevel: 'silent' });
const module = { exports: {} };
new Function('module', 'exports', 'require', bundle.outputFiles[0].text)(module, module.exports, createRequire(source));
const { AgentTranscript, CandidateHistory } = module.exports;
const evolutionSource = fileURLToPath(new URL('../src/evolution.ts', import.meta.url));
const evolutionBundle = await build({ entryPoints: [evolutionSource], bundle: true, write: false, platform: 'node', format: 'cjs', logLevel: 'silent' });
const evolutionModule = { exports: {} };
new Function('module', 'exports', 'require', evolutionBundle.outputFiles[0].text)(evolutionModule, evolutionModule.exports, createRequire(evolutionSource));
const { applyAgentStreamEvent, createAgentStreamHandler } = evolutionModule.exports;
const oldDraft = { id: 'old', request: '历史候选请求', status: 'pending', changes: [], config: { plugins: [] } };
const unexpectedAction = () => { throw new Error('unexpected action during render'); };
function render(props) {
  return renderToStaticMarkup(React.createElement(AgentTranscript, {
    chat: { messages: [], pending: null }, drafts: [oldDraft], pendingMessage: null, streamText: '', busy: false,
    onSuggestion: unexpectedAction, onResolveTool: unexpectedAction,
    renderDraft: draft => React.createElement('span', null, `候选内容:${draft.id}`), ...props
  }));
}

test('new conversation is empty even when older drafts exist', () => {
  const html = render({});
  assert.match(html, /想让待办变得更好用/);
  assert.doesNotMatch(html, /历史候选请求|候选内容:old/);
});

test('submitted message and waiting status are visible before model response', () => {
  const html = render({ pendingMessage: '请修改今日计划', busy: true });
  assert.match(html, /请修改今日计划/);
  assert.match(html, /正在等待模型回复/);
  assert.doesNotMatch(html, /历史候选请求|候选内容:old/);
});

test('a candidate linked to this conversation remains reviewable', () => {
  const chat = { pending: null, messages: [
    { id: 1, message: { role: 'user', content: '修改功能' } },
    { id: 2, message: { role: 'assistant', content: null, tool_calls: [{ id: 'call', type: 'function', function: { name: 'propose_changes', arguments: '{}' } }] } },
    { id: 3, message: { role: 'tool', tool_call_id: 'call', content: JSON.stringify({ ok: true, draftId: 'old' }) } }
  ] };
  const html = render({ chat });
  assert.match(html, /修改功能/);
  assert.match(html, /候选内容:old/);
});

test('older candidates stay accessible in candidate history', () => {
  const html = renderToStaticMarkup(React.createElement(CandidateHistory, {
    drafts: [oldDraft], recordsLoaded: true,
    renderDraft: draft => React.createElement('span', null, `候选内容:${draft.id}`)
  }));
  assert.match(html, /历史候选请求/);
  assert.match(html, /候选内容:old/);
});

test('completed messages do not leave a duplicate pending bubble', () => {
  const html = render({ chat: { pending: null, messages: [{ id: 1, message: { role: 'user', content: '已发送消息' } }] } });
  assert.equal(html.split('已发送消息').length - 1, 1);
  assert.doesNotMatch(html, /正在等待模型回复/);
});

test('pending fetch still shows the exact address and explicit approval choices', () => {
  const html = render({ chat: { messages: [], pending: { id: 'fetch-1', name: 'fetch', arguments: { url: 'https://example.com/page' }, state: 'pending' } } });
  assert.match(html, /https:\/\/example\.com\/page/);
  assert.match(html, /允许此次访问/);
  assert.match(html, /拒绝/);
  assert.match(html, /网页内容会发送给模型服务/);
});

test('stream fragments render immediately and persisted snapshots replace both optimistic bubbles', () => {
  let state = { chat: { messages: [], pending: null }, pendingMessage: '我的请求', streamText: '' };
  const stream = createAgentStreamHandler(
    event => { state = applyAgentStreamEvent(state, event); },
    () => { state = { ...state, streamText: '' }; }
  );
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '正在' });
  stream.onEvent({ type: 'delta', text: '回答' });
  let html = render({ ...state, busy: true });
  assert.match(html, /我的请求/);
  assert.match(html, /正在回答/);
  const snapshot = { messages: [
    { id: 1, message: { role: 'user', content: '我的请求' } },
    { id: 2, message: { role: 'assistant', content: '正在回答' } }
  ], pending: null };
  stream.onEvent({ type: 'snapshot', snapshot });
  html = render({ ...state, busy: true });
  assert.equal(html.split('我的请求').length - 1, 1);
  assert.equal(html.split('正在回答').length - 1, 1);
  assert.equal(state.streamText, '');
  assert.equal(state.pendingMessage, null);
});

test('tool snapshots preserve approval and a later model request shows its own continuation', () => {
  let state = { chat: { messages: [], pending: null }, pendingMessage: null, streamText: '' };
  const stream = createAgentStreamHandler(
    event => { state = applyAgentStreamEvent(state, event); },
    () => { state = { ...state, streamText: '' }; }
  );
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '准备访问' });
  const snapshot = { messages: [{ id: 1, message: { role: 'assistant', content: '准备访问', tool_calls: [{ id: 'f', type: 'function', function: { name: 'fetch', arguments: '{}' } }] } }], pending: { id: 'f', name: 'fetch', arguments: { url: 'https://example.com' }, state: 'pending' } };
  stream.onEvent({ type: 'snapshot', snapshot });
  let html = render(state);
  assert.match(html, /允许此次访问/);
  assert.equal(html.split('准备访问').length - 1, 1);
  stream.onEvent({ type: 'snapshot', snapshot: { ...snapshot, pending: null } });
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '访问结果' });
  html = render({ ...state, busy: true });
  assert.match(html, /准备访问/);
  assert.match(html, /访问结果/);
  assert.doesNotMatch(html, /允许此次访问/);
});

test('a user-only snapshot removes the optimistic bubble before streamed output, and started resets prior uncommitted text', () => {
  let state = { chat: { messages: [], pending: null }, pendingMessage: '新消息', streamText: '' };
  const stream = createAgentStreamHandler(
    event => { state = applyAgentStreamEvent(state, event); },
    () => { state = { ...state, streamText: '' }; }
  );
  stream.onEvent({ type: 'snapshot', snapshot: { messages: [{ id: 1, message: { role: 'user', content: '新消息' } }], pending: null } });
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '旧步骤' });
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '新步骤' });
  const html = render({ ...state, busy: true });
  assert.equal(html.split('新消息').length - 1, 1);
  assert.match(html, /新步骤/);
  assert.doesNotMatch(html, /旧步骤/);
});

test('closing a failed stream discards partial text and ignores late events', () => {
  const saved = { messages: [{ id: 1, message: { role: 'user', content: '原请求' } }], pending: null };
  let state = { chat: saved, pendingMessage: null, streamText: '' };
  const stream = createAgentStreamHandler(
    event => { state = applyAgentStreamEvent(state, event); },
    () => { state = { ...state, streamText: '' }; }
  );
  stream.onEvent({ type: 'started' });
  stream.onEvent({ type: 'delta', text: '未完成' });
  assert.match(render(state), /未完成/);
  stream.close();
  stream.onEvent({ type: 'delta', text: '迟到内容' });
  stream.onEvent({ type: 'snapshot', snapshot: { messages: [], pending: null } });
  const html = render(state);
  assert.match(html, /原请求/);
  assert.doesNotMatch(html, /未完成|迟到内容/);
  assert.equal(state.chat, saved);
});
