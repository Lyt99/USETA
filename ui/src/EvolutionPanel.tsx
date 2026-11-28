import { Channel, invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState, type FormEvent } from 'react';
import { AgentTranscript, CandidateHistory } from './AgentTranscript';
import { confirmAction } from './confirm';
import { findFeatureMentions } from './featureMentions';
import { describePluginPermission, describePluginPermissions } from './pluginPermissions';
import { Icon } from './Icon';
import { Button } from './components/ui/button';
import { Input } from './components/ui/input';
import { Card, CardContent, CardHeader, CardTitle } from './components/ui/card';
import { applyAgentStreamEvent, createAgentStreamHandler } from './evolution';
import type { AgentStreamEvent, ChatSnapshot, Draft, ModelSettings, ReminderAttempt, Version } from './evolution';
import type { BuiltinPlugin, PluginContext } from './pluginHost';

interface Props {
  active: Version | null;
  onActivated: (version: Version) => Promise<void>;
  features: PluginContext['features'];
}

function describe(change: Record<string, unknown>): string {
  const labels: Record<string, string> = {
    setView: '调整视图', upsertField: '添加或修改字段', removeField: '移除字段',
    upsertWorkflow: '添加或修改工作流', removeWorkflow: '移除工作流',
    upsertReminder: '设置提醒', removeReminder: '移除提醒',
    upsertPlugin: '新增或修改代码扩展', removePlugin: '移除代码扩展'
  };
  return labels[String(change.type)] ?? `变更：${String(change.type)}`;
}

function failureText(error: unknown): string { return error instanceof Error ? error.message : String(error); }


function EvolutionPanel({ active, onActivated, features }: Props) {
  const [settings, setSettings] = useState<ModelSettings>({ endpoint: '', model: '', hasApiKey: false });
  const [settingsForm, setSettingsForm] = useState<ModelSettings>(settings);
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [recordsLoaded, setRecordsLoaded] = useState(false);
  const [apiKey, setApiKey] = useState('');
  const [request, setRequest] = useState('');
  const [view, setView] = useState({ chat: null as ChatSnapshot | null, pendingMessage: null as string | null, streamText: '' });
  const { chat, pendingMessage, streamText } = view;
  const setChat = (next: ChatSnapshot) => setView(current => ({ ...current, chat: next }));
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [versions, setVersions] = useState<Version[]>([]);
  const [attempts, setAttempts] = useState<ReminderAttempt[]>([]);
  const [dialog, setDialog] = useState<'settings' | 'history' | 'newChat' | null>(null);
  const [historyTab, setHistoryTab] = useState<'versions' | 'drafts' | 'reminders'>('versions');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [settingsError, setSettingsError] = useState('');
  const [settingsNotice, setSettingsNotice] = useState('');
  const threadRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  async function refresh() {
    const [nextDrafts, nextVersions, nextAttempts] = await Promise.all([
      invoke<Draft[]>('list_drafts'), invoke<Version[]>('list_versions'), invoke<ReminderAttempt[]>('reminder_attempts')
    ]);
    setDrafts(nextDrafts); setVersions(nextVersions.reverse()); setAttempts(nextAttempts.reverse()); setRecordsLoaded(true);
  }
  async function refreshChat() {
    setChat(await invoke<ChatSnapshot>('get_agent_chat'));
  }
  useEffect(() => {
    void invoke<ModelSettings>('load_model_settings').then(value => { setSettings(value); setSettingsLoaded(true); }).catch(e => setError(`模型设置：${failureText(e)}`));
    void refreshChat().catch(e => setError(`加载对话失败：${failureText(e)}`));
    void refresh().catch(e => setError(`加载版本失败：${failureText(e)}`));
  }, []);
  useEffect(() => {
    const thread = threadRef.current;
    if (thread) thread.scrollTop = thread.scrollHeight;
  }, [chat?.messages.length, chat?.pending, pendingMessage, streamText, busy]);
  useEffect(() => {
    if (!dialog) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const modal = document.querySelector<HTMLElement>('.evolution-chat [aria-modal="true"]');
    const focusable = () => Array.from(modal?.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), textarea:not(:disabled), [href], [tabindex]:not([tabindex="-1"])') ?? []);
    (modal?.querySelector<HTMLElement>('[data-initial-focus]') ?? focusable()[0])?.focus();
    const handleKey = (event: KeyboardEvent) => {
      if (event.key !== 'Tab') return;
      const elements = focusable();
      if (!elements.length) { event.preventDefault(); return; }
      const first = elements[0], last = elements[elements.length - 1];
      if (event.shiftKey && (document.activeElement === first || !modal?.contains(document.activeElement))) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && (document.activeElement === last || !modal?.contains(document.activeElement))) { event.preventDefault(); first.focus(); }
    };
    document.addEventListener('keydown', handleKey);
    return () => { document.removeEventListener('keydown', handleKey); previous?.focus(); };
  }, [dialog]);

  function openSettings() {
    setSettingsForm(settings); setApiKey(''); setSettingsError(''); setSettingsNotice(''); setDialog('settings');
  }
  function closeDialog() {
    if (!busy) { setDialog(null); setApiKey(''); }
  }
  async function confirmChange(message: string, forSettings = false): Promise<boolean> {
    try { return await confirmAction(message); }
    catch (failure) {
      const detail = `无法显示确认窗口：${failureText(failure)}`;
      if (forSettings) setSettingsError(detail); else setError(detail);
      return false;
    }
  }
  async function saveSettings(event: FormEvent<HTMLFormElement>) {
    event.preventDefault(); setBusy(true); setSettingsError(''); setSettingsNotice('');
    try {
      const saved = await invoke<ModelSettings>('save_model_settings', { endpoint: settingsForm.endpoint, model: settingsForm.model, apiKey: apiKey || null });
      setSettings(saved); setApiKey(''); setDialog(null); setError(''); setNotice('模型设置已保存。');
    } catch (e) { setSettingsError(`保存模型设置失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }
  async function clearKey() {
    if (!await confirmChange('确定移除保存的模型密钥？', true)) return;
    setBusy(true); setSettingsError(''); setSettingsNotice('');
    try {
      await invoke('clear_model_key');
      setSettings(current => ({ ...current, hasApiKey: false }));
      setSettingsForm(current => ({ ...current, hasApiKey: false }));
      setSettingsNotice('模型密钥已移除。');
    } catch (e) { setSettingsError(`移除密钥失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }
  async function runChat(command: string, args?: Record<string, unknown>, submitted?: string) {
    setBusy(true); setError(''); setNotice('');
    const stream = command === 'clear_agent_chat' ? null : createAgentStreamHandler(
      event => setView(current => applyAgentStreamEvent(current, event)),
      () => setView(current => ({ ...current, streamText: '' }))
    );
    const onEvent = stream ? new Channel<AgentStreamEvent>() : null;
    if (onEvent && stream) onEvent.onmessage = stream.onEvent;
    try {
      let snapshot: ChatSnapshot;
      try {
        snapshot = await invoke<ChatSnapshot>(command, onEvent ? { ...args, onEvent } : args);
      } finally {
        stream?.close();
        if (!stream) setView(current => ({ ...current, streamText: '' }));
      }
      setChat(snapshot);
      if (submitted) setView(current => ({ ...current, pendingMessage: null }));
      if (command === 'clear_agent_chat') setRequest('');
      try { await refresh(); }
      catch (refreshError) { setError(`对话已更新，但刷新候选记录失败：${failureText(refreshError)}`); }
    } catch (e) {
      let detail = `对话操作失败：${failureText(e)}`;
      try {
        const saved = await invoke<ChatSnapshot>('get_agent_chat');
        setChat(saved);
        if (submitted && !saved.messages.slice(chat?.messages.length ?? 0).some(record => record.message.role === 'user' && record.message.content === submitted)) setRequest(current => current ? `${submitted}\n\n${current}` : submitted);
      } catch (refreshError) {
        if (submitted) setRequest(current => current ? `${submitted}\n\n${current}` : submitted);
        detail += `；刷新对话失败，已保留输入，请先刷新确认是否发送：${failureText(refreshError)}`;
      }
      try { await refresh(); } catch (refreshError) { detail += `；刷新候选失败：${failureText(refreshError)}`; }
      setError(detail);
    } finally { if (submitted) setView(current => ({ ...current, pendingMessage: null })); setBusy(false); }
  }
  async function send(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !settingsLoaded || !recordsLoaded || !chat || chat.pending || canRetry || !request.trim()) return;
    const text = request.trim();
    setRequest(''); setView(current => ({ ...current, pendingMessage: text }));
    const featureHints = findFeatureMentions(text, features);
    await runChat('send_agent_message', { text, featureHints }, text);
  }
  function newChat() {
    setDialog('newChat');
  }
  async function activate(draft: Draft) {
    const permissionText = draft.config.plugins.flatMap(plugin => plugin.permissions.map(permission => `${plugin.id}: ${describePluginPermission(permission)}`));
    const message = permissionText.length
      ? `应用此版本并授权以下能力？\n${permissionText.join('\n')}\n创建任务仅在你提交插件页面表单时执行。`
      : '应用此版本？任务数据会保留。';
    if (!await confirmChange(message)) return;
    setBusy(true); setError(''); setNotice('');
    try {
      const version = await invoke<Version>('activate_draft', { draftId: draft.id, expectedVersion: draft.expectedActiveVersion });
      await onActivated(version); await refresh(); setNotice(`版本 ${version.id} 已生效。`);
    } catch (e) {
      let detail = `应用失败：${failureText(e)}`;
      try { await refresh(); } catch (refreshError) { detail += `；刷新记录失败：${failureText(refreshError)}`; }
      setError(detail);
    }
    finally { setBusy(false); }
  }
  async function rollback(version: Version) {
    if (!active) return;
    const permissionText = version.config.plugins.flatMap(plugin => plugin.permissions.map(permission => `${plugin.id}: ${describePluginPermission(permission)}`));
    const message = permissionText.length
      ? `恢复版本 ${version.id} 的行为？任务数据不会自动回退。\n恢复后插件获得以下能力：\n${permissionText.join('\n')}\n创建任务仅在你提交插件页面表单时执行。`
      : `恢复版本 ${version.id} 的行为？任务数据不会自动回退。`;
    if (!await confirmChange(message)) return;
    setBusy(true); setError(''); setNotice('');
    try {
      const next = await invoke<Version>('rollback_version', { versionId: version.id, expectedVersion: active.id });
      await onActivated(next); await refresh(); setNotice(`已恢复为新版本 ${next.id}。`);
    } catch (e) { setError(`恢复失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }

  const configured = settingsLoaded && Boolean(settings.endpoint && settings.model && settings.hasApiKey);
  const lastMessage = chat?.messages[chat.messages.length - 1]?.message;
  const canRetry = Boolean(chat && !chat.pending && (lastMessage?.role === 'user' || lastMessage?.role === 'tool'));

  function draftCard(draft: Draft) {
    const baseline = versions.find(version => version.id === draft.expectedActiveVersion);
    const before = baseline?.config.plugins;
    const after = draft.config.plugins;
    const ids = Array.from(new Set([...(before ?? []).map(plugin => plugin.id), ...after.map(plugin => plugin.id)]));
    const changedIds = before ? ids.filter(id => {
      const oldPlugin = before.find(plugin => plugin.id === id);
      const newPlugin = after.find(plugin => plugin.id === id);
      return !oldPlugin || !newPlugin || oldPlugin.source !== newPlugin.source || JSON.stringify(oldPlugin.permissions) !== JSON.stringify(newPlugin.permissions);
    }) : ids;
    return <Card className="agent-candidate">
      <CardHeader className="agent-candidate-header"><CardTitle className="evolution-answer-heading"><strong>候选方案</strong><span>{draft.status === 'activated' ? '已应用' : draft.error ? '验证失败' : draft.status === 'pending' ? '待确认' : draft.status}</span></CardTitle></CardHeader>
      <CardContent className="evolution-answer agent-candidate-content">
      {draft.error ? <p className="form-error">{draft.error}</p> : <p>{draft.status === 'activated' ? '这个候选已应用。' : '请审阅候选方案后决定是否应用。'}</p>}
      {draft.changes.length > 0 && <ul>{draft.changes.map((change, index) => <li key={index}>{describe(change)}</li>)}</ul>}
      <details className="evolution-details"><summary>查看具体配置和权限</summary><pre>{JSON.stringify(draft.changes, null, 2)}</pre><pre>{JSON.stringify(draft.config.plugins.map(plugin => ({ id: plugin.id, permissions: plugin.permissions })), null, 2)}</pre></details>
      {!baseline && <p>无法读取旧版本（版本 {draft.expectedActiveVersion}），无法判断变更或新增权限。</p>}
      <details className="evolution-details"><summary>审阅代码插件源码与权限</summary>
        {!baseline && <p>以下仅显示候选内容。</p>}
        {baseline && changedIds.length === 0 && <p>代码插件源码和权限没有变化。</p>}
        {changedIds.map(id => {
          const oldPlugin = before?.find(plugin => plugin.id === id);
          const newPlugin = after.find(plugin => plugin.id === id);
          const addedPermissions = oldPlugin && newPlugin ? newPlugin.permissions.filter(permission => !oldPlugin.permissions.includes(permission)) : newPlugin?.permissions ?? [];
          return <section className="agent-plugin-review" key={id}>
            <h3>插件 ID：{id}</h3>
            {baseline && <><strong>修改前</strong>{oldPlugin ? <><p>权限：{describePluginPermissions(oldPlugin.permissions)}</p><pre>{oldPlugin.source}</pre></> : <p>此 ID 在旧版本中不存在。</p>}</>}
            <strong>修改后</strong>{newPlugin ? <><p>权限：{describePluginPermissions(newPlugin.permissions)}</p>{baseline && <p>新增权限：{describePluginPermissions(addedPermissions)}</p>}<pre>{newPlugin.source}</pre></> : <p>此 ID 在候选中不存在。</p>}
          </section>;
        })}
      </details>
      {draft.status === 'pending' && !draft.error && <Button type="button" variant="outline" onClick={() => void activate(draft)} disabled={busy}>应用此候选</Button>}
      </CardContent>
    </Card>;
  }

  return <section className="evolution-chat" aria-label="改造应用">
    <header className="evolution-header">
      <div className="evolution-header-title"><span className="evolution-header-icon"><Icon name="sparkles" size={18} /></span><div><h1>改造应用</h1><p>{configured ? settings.model : settingsLoaded ? '尚未配置模型' : '正在加载模型设置'}</p></div></div>
      <div className="evolution-header-actions">
        <Button type="button" variant="ghost" size="sm" className="evolution-header-button" aria-label="版本历史" onClick={() => { setHistoryTab('versions'); setDialog('history'); }} disabled={busy}><Icon name="clock" size={16} /><span>版本历史</span></Button>
        <Button type="button" variant="outline" size="sm" className="evolution-header-button evolution-new-chat" onClick={newChat} disabled={busy || !chat || Boolean(chat.pending)} title={busy ? '当前操作进行中，请稍候' : chat?.pending ? '请先处理待批准的请求' : undefined}>新对话</Button>
        <Button type="button" variant="ghost" size="sm" className="evolution-header-button" aria-label="模型设置" onClick={openSettings} disabled={busy}><Icon name="settings" size={16} /><span>模型设置</span></Button>
      </div>
    </header>

    <div className="evolution-messages" ref={threadRef} tabIndex={0} aria-label="对话记录">
      <AgentTranscript chat={chat} drafts={drafts} pendingMessage={pendingMessage} streamText={streamText} busy={busy && !dialog} onSuggestion={text => { setRequest(text); inputRef.current?.focus(); }} onResolveTool={(id, approved) => { void runChat('resolve_agent_tool', { id, approved }); }} renderDraft={draftCard} />
    </div>

    <div className="evolution-composer-area">
      {!dialog && error && <div className="error-banner" role="alert">{error}</div>}
      {!dialog && notice && <div className="notice-banner" role="status">{notice}</div>}
      {!dialog && (error || canRetry) && <div className="agent-actions">{error && <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => { void refreshChat().then(refresh).catch(e => setError(`刷新失败：${failureText(e)}`)); }}>刷新状态</Button>}{canRetry && <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void runChat('retry_agent_chat')}>重试对话</Button>}</div>}
      {!dialog && canRetry && <p className="evolution-disclaimer">上一条消息尚未获得回复，请先重试，或开始新对话。</p>}
      <form className="evolution-composer" onSubmit={send}>
        <textarea ref={inputRef} aria-label="描述你想改变什么" required rows={3} maxLength={8000} value={request} disabled={busy || Boolean(chat?.pending)} onChange={event => setRequest(event.target.value)} onKeyDown={event => {
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault(); event.currentTarget.form?.requestSubmit();
          }
        }} placeholder="说说想修改哪个功能，以及你的需求…" />
        <div className="evolution-composer-footer"><span>Enter 发送 · Shift + Enter 换行</span><Button type="submit" size="icon" className="evolution-send" aria-label="发送消息" disabled={busy || !settingsLoaded || !recordsLoaded || !chat || Boolean(chat.pending) || canRetry || !request.trim()}><Icon name="arrowUp" size={19} /></Button></div>
      </form>
      <p className="evolution-disclaimer">完整对话、应用配置（含插件源码）和已批准的网页内容会发送给模型服务；不会自动发送任务明细。模型需兼容 OpenAI Chat Completions 工具调用，候选需确认后应用。</p>
    </div>

    {dialog === 'newChat' && <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) closeDialog(); }}>
      <section className="dialog" role="alertdialog" aria-modal="true" aria-labelledby="new-chat-title" aria-describedby="new-chat-description" onKeyDown={event => { if (event.key === 'Escape') closeDialog(); }}>
        <div className="dialog-heading"><h2 id="new-chat-title">开始新对话？</h2><button type="button" className="icon-button" aria-label="关闭" onClick={closeDialog}><Icon name="close" size={20} /></button></div>
        <p id="new-chat-description">当前对话消息和输入框内容将清空，候选方案和版本记录仍会保留。</p>
        <div className="dialog-actions"><button type="button" className="button secondary" data-initial-focus onClick={closeDialog}>取消</button><button type="button" className="button primary" onClick={() => { setDialog(null); void runChat('clear_agent_chat'); }}>开始新对话</button></div>
      </section>
    </div>}

    {dialog === 'settings' && <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) closeDialog(); }}>
      <section className="dialog evolution-dialog" role="dialog" aria-modal="true" aria-labelledby="model-settings-title" onKeyDown={event => { if (event.key === 'Escape') closeDialog(); }}>
        <div className="dialog-heading"><div><span className="eyebrow">MODEL SETTINGS</span><h2 id="model-settings-title">模型设置</h2></div><button type="button" className="icon-button" aria-label="关闭模型设置" onClick={closeDialog} disabled={busy}><Icon name="close" size={20} /></button></div>
        <p className="evolution-dialog-intro">填写兼容 OpenAI Chat Completions 的服务地址。密钥保存在 Windows 凭据管理器，使用远端服务可能产生费用。</p>
        {(settingsError || error) && <div className="error-banner" role="alert">{settingsError || error}</div>}
        {settingsNotice && <div className="notice-banner" role="status">{settingsNotice}</div>}
        <form onSubmit={saveSettings} className="settings-form">
          <label>Chat Completions 地址<Input data-initial-focus required type="url" value={settingsForm.endpoint} onChange={event => setSettingsForm({ ...settingsForm, endpoint: event.target.value })} placeholder="https://服务商地址/v1/chat/completions" /></label>
          <label>模型名称<Input required value={settingsForm.model} onChange={event => setSettingsForm({ ...settingsForm, model: event.target.value })} placeholder="例如 deepseek-chat" /></label>
          <label>API 密钥<Input type="password" autoComplete="new-password" value={apiKey} onChange={event => setApiKey(event.target.value)} placeholder={settingsForm.hasApiKey ? '已保存；留空保持不变' : '输入服务商密钥'} /></label>
          <div className="evolution-settings-actions">{settingsForm.hasApiKey && <Button type="button" variant="outline" onClick={clearKey} disabled={busy}>移除密钥</Button>}<span /><Button type="button" variant="outline" onClick={closeDialog} disabled={busy}>取消</Button><Button type="submit" disabled={busy || !settingsLoaded}>{busy ? '保存中…' : '保存连接'}</Button></div>
        </form>
      </section>
    </div>}

    {dialog === 'history' && <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) closeDialog(); }}>
      <section className="dialog evolution-dialog" role="dialog" aria-modal="true" aria-labelledby="history-title" onKeyDown={event => { if (event.key === 'Escape') closeDialog(); }}>
        <div className="dialog-heading"><div><span className="eyebrow">HISTORY</span><h2 id="history-title">版本与记录</h2></div><button type="button" className="icon-button" aria-label="关闭版本与记录" onClick={closeDialog} disabled={busy}><Icon name="close" size={20} /></button></div>
        <div className="evolution-history-tabs"><button type="button" className={historyTab === 'versions' ? 'active' : ''} aria-pressed={historyTab === 'versions'} onClick={() => setHistoryTab('versions')}>版本历史</button><button type="button" className={historyTab === 'drafts' ? 'active' : ''} aria-pressed={historyTab === 'drafts'} onClick={() => setHistoryTab('drafts')}>候选记录</button><button type="button" className={historyTab === 'reminders' ? 'active' : ''} aria-pressed={historyTab === 'reminders'} onClick={() => setHistoryTab('reminders')}>提醒记录</button></div>
        {error && <div className="error-banner" role="alert">{error}</div>}
        {notice && <div className="notice-banner" role="status">{notice}</div>}
        {historyTab === 'versions' ? <><p className="evolution-dialog-intro">恢复旧行为不会撤销之后新增或编辑的任务。</p>{!recordsLoaded ? <p className="muted">记录尚未加载。</p> : <div className="record-list">{versions.map(version => <article className="record inline-record" key={version.id}><div><strong>版本 {version.id}</strong><span className="muted"> {new Date(version.createdAt).toLocaleString('zh-CN')}</span>{version.id === active?.id && <span className="active-tag">当前</span>}</div>{version.id !== active?.id && <button type="button" className="button secondary" onClick={() => void rollback(version)} disabled={busy}>恢复</button>}</article>)}</div>}</> : historyTab === 'drafts' ? <CandidateHistory drafts={drafts} recordsLoaded={recordsLoaded} renderDraft={draftCard} /> : <>{!recordsLoaded ? <p className="muted">记录尚未加载。</p> : attempts.length === 0 ? <p className="muted">还没有投递记录。</p> : <div className="record-list">{attempts.map(attempt => <article className="record" key={`${attempt.reminderId}:${attempt.date}`}><div className="record-title"><strong>{attempt.label}</strong><span>{attempt.status === 'sent' ? '已发起投递' : attempt.status === 'failed' ? '投递失败' : '结果未知'}</span></div><p className="muted">{attempt.date} · {attempt.overdueCount} 项逾期{attempt.reason ? ` · ${attempt.reason}` : ''}</p></article>)}</div>}</>}
      </section>
    </div>}
  </section>;
}

function EvolutionPlugin({ activeVersion, onActivated, features }: PluginContext) {
  return <EvolutionPanel active={activeVersion} onActivated={onActivated} features={features} />;
}

export const evolutionPlugin: BuiltinPlugin = {
  id: 'evolution',
  label: '改造应用',
  icon: 'sparkles',
  description: '停用后关闭改造界面；已应用的配置、工作流和提醒继续生效。',
  Component: EvolutionPlugin
};
