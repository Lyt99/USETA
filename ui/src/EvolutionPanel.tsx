import { invoke } from '@tauri-apps/api/core';
import { useEffect, useState, type FormEvent } from 'react';
import type { Draft, ModelSettings, ReminderAttempt, Version } from './evolution';

interface Props {
  active: Version | null;
  onActivated: (version: Version) => Promise<void>;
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

export function EvolutionPanel({ active, onActivated }: Props) {
  const [settings, setSettings] = useState<ModelSettings>({ endpoint: '', model: '', hasApiKey: false });
  const [settingsLoaded, setSettingsLoaded] = useState(false);
  const [recordsLoaded, setRecordsLoaded] = useState(false);
  const [apiKey, setApiKey] = useState('');
  const [request, setRequest] = useState('');
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const [versions, setVersions] = useState<Version[]>([]);
  const [attempts, setAttempts] = useState<ReminderAttempt[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');

  async function refresh() {
    const [nextDrafts, nextVersions, nextAttempts] = await Promise.all([
      invoke<Draft[]>('list_drafts'), invoke<Version[]>('list_versions'), invoke<ReminderAttempt[]>('reminder_attempts')
    ]);
    setDrafts(nextDrafts.reverse()); setVersions(nextVersions.reverse()); setAttempts(nextAttempts.reverse()); setRecordsLoaded(true);
  }
  useEffect(() => {
    void invoke<ModelSettings>('load_model_settings').then(value => { setSettings(value); setSettingsLoaded(true); }).catch(e => setError(`模型设置：${failureText(e)}`));
    void refresh().catch(e => setError(`加载版本失败：${failureText(e)}`));
  }, []);

  async function saveSettings(event: FormEvent<HTMLFormElement>) {
    event.preventDefault(); setBusy(true); setError(''); setNotice('');
    try {
      const saved = await invoke<ModelSettings>('save_model_settings', { endpoint: settings.endpoint, model: settings.model, apiKey: apiKey || null });
      setSettings(saved); setApiKey(''); setNotice('模型设置已保存。');
    } catch (e) { setError(`保存模型设置失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }
  async function clearKey() {
    if (!window.confirm('确定移除保存的模型密钥？')) return;
    setBusy(true); setError(''); setNotice('');
    try { await invoke('clear_model_key'); setSettings(current => ({ ...current, hasApiKey: false })); setNotice('模型密钥已移除。'); }
    catch (e) { setError(`移除密钥失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }
  async function propose(event: FormEvent<HTMLFormElement>) {
    event.preventDefault(); setBusy(true); setError(''); setNotice('');
    try {
      const draft = await invoke<Draft>('propose_evolution', { request });
      setDrafts(current => [draft, ...current]);
      setNotice(draft.error ? '候选未通过验证，请查看原因。' : '候选已生成，请确认后应用。');
    } catch (e) { setError(`生成候选失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }
  async function activate(draft: Draft) {
    const permissionText = draft.config.plugins.flatMap(plugin => plugin.permissions.map(permission => `${plugin.id}: ${permission}`));
    const message = permissionText.length
      ? `应用此版本并授权以下能力？\n${permissionText.join('\n')}\n插件可读取任务内容。`
      : '应用此版本？任务数据会保留。';
    if (!window.confirm(message)) return;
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
    if (!active || !window.confirm(`恢复版本 ${version.id} 的行为？任务数据不会自动回退。`)) return;
    setBusy(true); setError(''); setNotice('');
    try {
      const next = await invoke<Version>('rollback_version', { versionId: version.id, expectedVersion: active.id });
      await onActivated(next); await refresh(); setNotice(`已恢复为新版本 ${next.id}。`);
    } catch (e) { setError(`恢复失败：${failureText(e)}`); }
    finally { setBusy(false); }
  }

  return <section className="panel-page">
    <div className="panel-heading"><span className="eyebrow">EVOLVE</span><h1>改造应用</h1><p>描述想要的变化，查看候选后再应用。</p></div>
    {error && <div className="error-banner" role="alert">{error}</div>}
    {notice && <div className="notice-banner" role="status">{notice}</div>}
    <section className="surface"><h2>模型连接</h2><p className="muted">密钥保存在 Windows 凭据管理器。应用会发送你的需求和当前配置，不发送任务明细；调用可能产生服务商费用。</p>
      <form onSubmit={saveSettings} className="settings-form">
        <label>Chat Completions 地址<input required type="url" value={settings.endpoint} onChange={event => setSettings({ ...settings, endpoint: event.target.value })} placeholder="https://服务商地址/v1/chat/completions" /></label>
        <label>模型名称<input required value={settings.model} onChange={event => setSettings({ ...settings, model: event.target.value })} placeholder="例如 deepseek-chat" /></label>
        <label>API 密钥<input type="password" autoComplete="new-password" value={apiKey} onChange={event => setApiKey(event.target.value)} placeholder={settings.hasApiKey ? '已保存；留空保持不变' : '输入服务商密钥'} /></label>
        <div className="panel-actions"><button className="button primary" disabled={busy || !settingsLoaded}>保存连接</button>{settings.hasApiKey && <button type="button" className="button secondary" onClick={clearKey} disabled={busy}>移除密钥</button>}</div>
      </form>
    </section>
    <section className="surface"><h2>描述你想改变什么</h2><p className="muted">这里修改应用行为；新增或编辑具体任务请使用“我的任务”。</p>
      <form onSubmit={propose} className="stack-form"><textarea required rows={4} maxLength={8000} value={request} onChange={event => setRequest(event.target.value)} placeholder="例如：增加精力字段，晚上优先显示低精力任务" /><button className="button primary" disabled={busy || !settingsLoaded || !recordsLoaded || !request.trim()}>{busy ? '处理中…' : '生成候选'}</button></form>
      <p className="muted small">代码扩展在受限进程中计算排序和自定义视图；视图使用宿主提供的文本、布局及任务卡片，不运行自定义页面脚本。</p>
    </section>
    <section className="surface"><h2>候选变更</h2>{!recordsLoaded ? <p className="muted">记录尚未加载。</p> : drafts.length === 0 ? <p className="muted">还没有候选变更。</p> : <div className="record-list">{drafts.map(draft => <article className="record" key={draft.id}>
      <div className="record-title"><strong>{draft.request}</strong><span>{draft.status === 'activated' ? '已应用' : draft.error ? '验证失败' : '待确认'}</span></div>
      {draft.error && <p className="form-error">{draft.error}</p>}
      <ul>{draft.changes.map((change, index) => <li key={index}>{describe(change)}</li>)}</ul>
      <details><summary>查看具体配置和权限</summary><pre>{JSON.stringify(draft.changes, null, 2)}</pre></details>
      {draft.status === 'pending' && !draft.error && <button className="button secondary" onClick={() => void activate(draft)} disabled={busy}>应用此候选</button>}
    </article>)}</div>}</section>
    <section className="surface"><h2>版本历史</h2><p className="muted">恢复旧行为不会撤销之后新增或编辑的任务。</p>{!recordsLoaded ? <p className="muted">记录尚未加载。</p> : <div className="record-list">{versions.map(version => <article className="record inline-record" key={version.id}><div><strong>版本 {version.id}</strong><span className="muted"> {new Date(version.createdAt).toLocaleString('zh-CN')}</span>{version.id === active?.id && <span className="active-tag">当前</span>}</div>{version.id !== active?.id && <button className="button secondary" onClick={() => void rollback(version)} disabled={busy}>恢复</button>}</article>)}</div>}</section>
    <section className="surface"><h2>提醒记录</h2>{!recordsLoaded ? <p className="muted">记录尚未加载。</p> : attempts.length === 0 ? <p className="muted">还没有投递记录。</p> : <div className="record-list">{attempts.map(attempt => <article className="record" key={`${attempt.reminderId}:${attempt.date}`}><div className="record-title"><strong>{attempt.label}</strong><span>{attempt.status === 'sent' ? '已发起投递' : attempt.status === 'failed' ? '投递失败' : '结果未知'}</span></div><p className="muted">{attempt.date} · {attempt.overdueCount} 项逾期{attempt.reason ? ` · ${attempt.reason}` : ''}</p></article>)}</div>}</section>
  </section>;
}
