import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useEffect, useMemo, useRef, useState } from 'react';
import { CalendarPanel } from './CalendarPanel';
import { EvolutionPanel } from './EvolutionPanel';
import { PluginView } from './PluginView';
import { TaskCard } from './TaskCard';
import { TaskForm } from './TaskForm';
import type { Version } from './evolution';
import type { DisplayResult, PluginView as PluginViewData } from './pluginTypes';
import type { Task, TaskInput } from './types';

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}


export default function App() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [haveTasks, setHaveTasks] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [view, setView] = useState<'list' | 'board'>('list');
  const [project, setProject] = useState('all');
  const [editor, setEditor] = useState<Task | 'new' | null>(null);
  const [section, setSection] = useState<string>('tasks');
  const [activeVersion, setActiveVersion] = useState<Version | null>(null);
  const [clock, setClock] = useState(Date.now());
  const [pluginViews, setPluginViews] = useState<PluginViewData[]>([]);
  const loadSequence = useRef(0);

  function updateViews(views: PluginViewData[]) {
    setPluginViews(views);
    setSection(current => current.startsWith('plugin:') && !views.some(view => `plugin:${view.pluginId}` === current) ? 'tasks' : current);
  }

  async function loadTasks() {
    const sequence = ++loadSequence.current;
    setLoading(true);
    setError('');
    try {
      const result = await invoke<DisplayResult>('display_tasks');
      if (sequence !== loadSequence.current) return;
      setTasks(result.tasks); updateViews(result.views); setHaveTasks(true);
    } catch (failure) {
      try {
        const fallback = await invoke<Task[]>('list_tasks');
        if (sequence !== loadSequence.current) return;
        setTasks(fallback); updateViews([]); setHaveTasks(true);
        setError(`显示扩展未执行，当前显示原始任务：${errorText(failure)}`);
      } catch (fallback) {
        if (sequence !== loadSequence.current) return;
        setHaveTasks(false); updateViews([]); setError(`无法加载任务：${errorText(fallback)}`);
      }
    } finally {
      if (sequence === loadSequence.current) setLoading(false);
    }
  }
  useEffect(() => {
    void loadTasks();
    void invoke<Version>('get_evolution').then(version => { setActiveVersion(version); setView(version.config.view.kind); })
      .catch(failure => setError(`无法加载应用版本：${errorText(failure)}`));
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen('tasks-changed', () => { void loadTasks(); }).then(stop => { if (disposed) stop(); else unlisten = stop; })
      .catch(failure => setError(`无法接收任务更新：${errorText(failure)}`));
    const timer = window.setInterval(() => setClock(Date.now()), 60000);
    return () => { disposed = true; unlisten?.(); window.clearInterval(timer); };
  }, []);

  const projects = useMemo(() => [...new Set(tasks.map(task => task.project).filter(Boolean))].sort((a, b) => a.localeCompare(b, 'zh-CN')), [tasks]);
  const visible = useMemo(() => {
    const result = tasks.filter(task => project === 'all' || (project === 'unassigned' ? !task.project : task.project === project.slice(8)));
    const config = activeVersion?.config.view;
    if (config?.sortField && (config.sortAfterHour === undefined || new Date(clock).getHours() >= config.sortAfterHour)) {
      const field = activeVersion?.config.fields.find(item => item.key === config.sortField);
      const key = config.sortField;
      result.sort((a, b) => {
        const left = a.customFields[key] ?? field?.default;
        const right = b.customFields[key] ?? field?.default;
        if (left === undefined || left === null) return right === undefined || right === null ? 0 : 1;
        if (right === undefined || right === null) return -1;
        const comparison = typeof left === 'number' && typeof right === 'number' ? left - right : String(left).localeCompare(String(right), 'zh-CN');
        return config.sortAscending === false ? -comparison : comparison;
      });
    }
    return result;
  }, [tasks, project, activeVersion, clock]);
  const groups = useMemo(() => {
    const result = new Map<string, Task[]>();
    for (const task of visible) {
      const key = activeVersion?.config.view.groupBy || 'project';
      const value = key === 'project' ? task.project : task.customFields[key] ?? activeVersion?.config.fields.find(field => field.key === key)?.default;
      const name = value === undefined || value === null ? '' : String(value);
      const group = result.get(name) ?? [];
      group.push(task);
      result.set(name, group);
    }
    return [...result.entries()].sort(([a], [b]) => a.localeCompare(b, 'zh-CN'));
  }, [visible, activeVersion]);
  const remaining = tasks.filter(task => !task.completed).length;

  async function save(input: TaskInput) {
    setBusy(true); setError('');
    try {
      if (editor === 'new') await invoke<Task>('create_task', { input });
      else await invoke<Task>('update_task', { id: (editor as Task).id, input });
      await loadTasks();
      setEditor(null);
    } catch (failure) { setError(`保存失败：${errorText(failure)}`); }
    finally { setBusy(false); }
  }
  async function toggle(task: Task) {
    setBusy(true); setError('');
    try {
      await invoke<Task>('set_task_completed', { id: task.id, completed: !task.completed });
      await loadTasks();
    } catch (failure) {
      await loadTasks();
      setError(`更新状态未完全成功：${errorText(failure)}。如状态仍不正确，请重新加载。`);
    }
    finally { setBusy(false); }
  }
  async function remove(task: Task) {
    if (!window.confirm(`确定删除“${task.title}”吗？此操作无法撤销。`)) return;
    setBusy(true); setError('');
    try { await invoke<void>('delete_task', { id: task.id }); await loadTasks(); }
    catch (failure) { setError(`删除失败：${errorText(failure)}`); }
    finally { setBusy(false); }
  }
  const card = (task: Task) => <TaskCard key={task.id} task={task} fields={activeVersion?.config.fields ?? []} busy={busy} onToggle={toggle} onEdit={setEditor} onDelete={remove} />;
  const selectedPluginView = pluginViews.find(item => `plugin:${item.pluginId}` === section);

  return <div className="app-shell">
    <aside className="sidebar"><div className="brand"><span className="brand-mark">✓</span><div><strong>待办</strong><small>YOUR WORKSPACE</small></div></div><div className="sidebar-section"><span className="sidebar-caption">工作空间</span>
      <button className={`sidebar-nav${section === 'tasks' ? ' active' : ''}`} onClick={() => setSection('tasks')}>我的任务</button>
      <button className={`sidebar-nav${section === 'evolution' ? ' active' : ''}`} onClick={() => setSection('evolution')}>改造应用</button>
      <button className={`sidebar-nav${section === 'calendar' ? ' active' : ''}`} onClick={() => setSection('calendar')}>导入日历</button>
      {pluginViews.map(item => <button key={item.pluginId} className={`sidebar-nav${section === `plugin:${item.pluginId}` ? ' active' : ''}`} onClick={() => setSection(`plugin:${item.pluginId}`)}>{item.label}</button>)}
    </div><div className="sidebar-footer"><span className="status-dot" /> 本地工作空间</div></aside>
    <main className="workspace"><header className="topbar"><div className="breadcrumb">工作空间 <span>/</span> <strong>{section === 'tasks' ? '我的任务' : section === 'evolution' ? '改造应用' : section === 'calendar' ? '导入日历' : selectedPluginView?.label}</strong></div><span className="local-badge"><span className="status-dot" /> 本地保存</span></header>
      {section === 'tasks' ? <div className="content"><div className="page-heading"><div><span className="eyebrow">YOUR TASKS</span><h1>我的任务</h1><p>把想做的事，变成完成的事。</p></div><button className="button primary new-button" onClick={() => setEditor('new')} disabled={busy || !haveTasks}><span aria-hidden="true">＋</span> 新建任务</button></div>
        <div className="summary"><div><span className="summary-label">全部任务</span><strong>{loading || !haveTasks ? '—' : tasks.length}</strong></div><div className="summary-divider" /><div><span className="summary-label">待完成</span><strong>{loading || !haveTasks ? '—' : remaining}</strong></div><div className="summary-divider" /><div><span className="summary-label">已完成</span><strong>{loading || !haveTasks ? '—' : tasks.length - remaining}</strong></div></div>
        <section className="task-section" aria-label="任务"><div className="toolbar"><div className="view-switch" aria-label="视图切换"><button className={view === 'list' ? 'active' : ''} aria-pressed={view === 'list'} onClick={() => setView('list')}>☰ <span>列表</span></button><button className={view === 'board' ? 'active' : ''} aria-pressed={view === 'board'} onClick={() => setView('board')}>▥ <span>看板</span></button></div><label className="filter-label">项目 <select value={project} onChange={event => setProject(event.target.value)}><option value="all">全部项目</option><option value="unassigned">未分类</option>{projects.map(name => <option key={name} value={`project:${name}`}>{name}</option>)}</select></label></div>
          {error && <div className="error-banner" role="alert"><span>{error}</span>{!editor && <button onClick={loadTasks} disabled={loading || busy}>重新加载</button>}</div>}
          {loading ? <div className="empty-state" role="status">正在加载任务…</div> : !haveTasks ? <div className="empty-state">任务暂不可用，请检查错误后重新加载。</div> : visible.length === 0 ? <div className="empty-state"><div className="empty-icon" aria-hidden="true">✓</div><h2>{tasks.length === 0 ? '从一件小事开始' : '这里还没有任务'}</h2><p>{tasks.length === 0 ? '创建你的第一个任务，让计划有处安放。' : '试试选择其他项目，或新建一个任务。'}</p>{tasks.length === 0 && <button className="button secondary" onClick={() => setEditor('new')}>新建任务</button>}</div> : view === 'list' ? <div className="task-list">{visible.map(card)}</div> : <div className="board">{groups.map(([name, items]) => <section className="board-column" key={name}><div className="column-heading"><h2>{name || '未分类'}</h2><span>{items.length}</span></div><div className="column-tasks">{items.map(card)}</div></section>)}</div>}
        </section>
      </div> : section === 'evolution' ? <EvolutionPanel active={activeVersion} onActivated={async version => { setActiveVersion(version); setView(version.config.view.kind); await loadTasks(); }} /> : section === 'calendar' ? <CalendarPanel onImported={loadTasks} /> : selectedPluginView && <PluginView view={selectedPluginView} tasks={tasks} renderTask={card} />}
    </main>
    {editor && <TaskForm key={editor === 'new' ? 'new' : editor.id} task={editor === 'new' ? null : editor} fields={activeVersion?.config.fields ?? []} busy={busy} onCancel={() => setEditor(null)} onSave={save} />}
    {editor && error && <div className="modal-error" role="alert">{error}</div>}
  </div>;
}
