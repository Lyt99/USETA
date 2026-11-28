import { invoke } from '@tauri-apps/api/core';
import { useState, type FormEvent } from 'react';
import { Button } from './components/ui/button';
import { Card } from './components/ui/card';
import { Input } from './components/ui/input';
import type { BuiltinPlugin, PluginContext } from './pluginHost';

interface ImportSummary { added: number; updated: number; unchanged: number; prepared: number; warnings: string[] }
interface Props { onImported: () => Promise<void> }

function CalendarPanel({ onImported }: Props) {
  const [file, setFile] = useState<File | null>(null);
  const [source, setSource] = useState('');
  const [timezone, setTimezone] = useState(Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [result, setResult] = useState<ImportSummary | null>(null);

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!file || !source.trim()) { setError('请选择日历文件并填写来源名称。'); return; }
    if (file.size > 10 * 1024 * 1024) { setError('日历文件不能超过 10 MiB。'); return; }
    setBusy(true); setError(''); setResult(null);
    try {
      const now = Date.now();
      const windowStart = new Date(now - 30 * 86400000).toISOString();
      const windowEnd = new Date(now + 365 * 86400000).toISOString();
      const imported = await invoke<ImportSummary>('import_calendar', {
        source: source.trim(), content: await file.text(), timezone: timezone.trim(), windowStart, windowEnd
      });
      setResult(imported); await onImported();
    } catch (failure) { setError(`导入失败：${failure instanceof Error ? failure.message : String(failure)}`); }
    finally { setBusy(false); }
  }

  return <section className="panel-page">
    <div className="panel-heading"><span className="eyebrow">CALENDAR</span><h1>导入日历</h1><p>从 iCalendar 文件创建会议准备任务。</p></div>
    <Card className="surface"><h2>选择 .ics 文件</h2>
      <p className="muted">使用相同的来源名称重复导入会更新已识别的会议；不同日历请使用不同名称。文件只在本机处理。</p>
      <form onSubmit={submit} className="settings-form">
        <label>日历文件<Input required type="file" accept=".ics,text/calendar" onChange={event => { const selected = event.target.files?.[0] ?? null; setFile(selected); if (selected) setSource(selected.name); }} /></label>
        <label>来源名称<Input required value={source} onChange={event => setSource(event.target.value)} placeholder="例如：工作日历" /></label>
        <label>浮动时间使用的 IANA 时区<Input required value={timezone} onChange={event => setTimezone(event.target.value)} placeholder="例如：Asia/Shanghai" /></label>
        <Button type="submit" className="justify-self-start" disabled={busy}>{busy ? '导入中…' : '导入日历'}</Button>
      </form>
      <p className="muted small">导入过去 30 天至未来一年的事件；准备任务在会议前一日的同一时间创建。应用关闭或休眠时，会在下次运行时补查尚未开始的会议。</p>
      {error && <div className="error-banner" role="alert">{error}</div>}
      {result && <div className="notice-banner" role="status">新增 {result.added} 项、更新 {result.updated} 项、未变化 {result.unchanged} 项，创建 {result.prepared} 个准备任务。</div>}
      {result && result.warnings.length > 0 && <div className="warning-list"><strong>部分内容需要注意</strong><ul>{result.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul></div>}
    </Card>
  </section>;
}

function CalendarPlugin({ reloadTasks }: PluginContext) {
  return <CalendarPanel onImported={reloadTasks} />;
}

export const calendarPlugin: BuiltinPlugin = {
  id: 'calendar',
  label: '导入日历',
  icon: 'calendar',
  description: '停用后暂停日历导入和准备任务；重新启用后会补查尚未开始的会议。',
  Component: CalendarPlugin
};
