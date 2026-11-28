import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useEffect, useRef, useState } from 'react';
import { confirmAction } from './confirm';
import { Icon } from './Icon';
import { PluginManager } from './PluginManager';
import { PluginView } from './PluginView';
import { TaskCard } from './TaskCard';
import { TaskForm } from './TaskForm';
import { builtinPlugins } from './plugins';
import type { Version } from './evolution';
import type { BuiltinPlugin, BuiltinPluginState, PluginContext } from './pluginHost';
import type { DisplayResult, PluginTaskForm, PluginView as PluginViewData } from './pluginTypes';
import type { Task, TaskInput, TaskList } from './types';

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}


export default function App() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [loading, setLoading] = useState(true);
  const [haveTasks, setHaveTasks] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [lists, setLists] = useState<TaskList[]>([]);
  const [listsLoading, setListsLoading] = useState(true);
  const [listsError, setListsError] = useState('');
  const [selectedList, setSelectedList] = useState('all');
  const [editor, setEditor] = useState<Task | 'new' | null>(null);
  const [section, setSection] = useState<string>('builtin:tasks');
  const [activeVersion, setActiveVersion] = useState<Version | null>(null);
  const [clock, setClock] = useState(Date.now());
  const [pluginDisplay, setPluginDisplay] = useState<{ views: PluginViewData[]; versionId: number } | null>(null);
  const [builtinStates, setBuiltinStates] = useState<BuiltinPluginState[] | null>(null);
  const [pluginSettingsLoading, setPluginSettingsLoading] = useState(true);
  const [pluginSettingsBusy, setPluginSettingsBusy] = useState<string | null>(null);
  const [pluginSettingsError, setPluginSettingsError] = useState('');
  const pluginSettingsSequence = useRef(0);
  const pluginChangePending = useRef(false);
  const loadSequence = useRef(0);
  const listLoadSequence = useRef(0);

  function updateViews(display: { views: PluginViewData[]; versionId: number } | null) {
    setPluginDisplay(display);
    setSection(current => current.startsWith('plugin:') && !display?.views.some(view => `plugin:${view.pluginId}` === current) ? 'builtin:tasks' : current);
  }

  async function loadBuiltinStates() {
    const sequence = ++pluginSettingsSequence.current;
    setPluginSettingsLoading(true);
    setPluginSettingsError('');
    try {
      const states = await invoke<BuiltinPluginState[]>('list_builtin_plugins');
      if (sequence === pluginSettingsSequence.current) setBuiltinStates(states);
    } catch (failure) {
      if (sequence === pluginSettingsSequence.current) setPluginSettingsError(`无法加载插件状态：${errorText(failure)}`);
    } finally {
      if (sequence === pluginSettingsSequence.current) setPluginSettingsLoading(false);
    }
  }

  async function setBuiltinEnabled(id: BuiltinPlugin['id'], enabled: boolean) {
    if (pluginChangePending.current) return;
    setSection('manager');
    pluginChangePending.current = true;
    ++pluginSettingsSequence.current;
    setPluginSettingsBusy(id);
    setPluginSettingsError('');
    try {
      const state = await invoke<BuiltinPluginState>('set_builtin_plugin_enabled', { id, enabled });
      setBuiltinStates(current => current?.map(item => item.id === state.id ? state : item) ?? null);
    } catch (failure) {
      try {
        setBuiltinStates(await invoke<BuiltinPluginState[]>('list_builtin_plugins'));
      } catch {
        setBuiltinStates(null);
      }
      setPluginSettingsError(`插件状态保存未确认，请检查显示结果：${errorText(failure)}`);
    } finally {
      pluginChangePending.current = false;
      setPluginSettingsBusy(null);
    }
  }

  async function loadLists() {
    const sequence = ++listLoadSequence.current;
    setListsLoading(true); setListsError('');
    try {
      const result = await invoke<TaskList[]>('list_task_lists');
      if (sequence === listLoadSequence.current) setLists(result);
    } catch (failure) {
      if (sequence === listLoadSequence.current) setListsError(`无法加载清单：${errorText(failure)}`);
    } finally {
      if (sequence === listLoadSequence.current) setListsLoading(false);
    }
  }

  async function createList(name: string) {
    const created = await invoke<TaskList>('create_task_list', { name });
    ++listLoadSequence.current; setListsLoading(false); setListsError('');
    setLists(current => [...current.filter(list => list.id !== created.id), created]);
    return created;
  }

  async function renameList(id: string, name: string) {
    const renamed = await invoke<TaskList>('rename_task_list', { id, name });
    ++listLoadSequence.current; setListsLoading(false); setListsError('');
    setLists(current => current.map(list => list.id === id ? renamed : list));
    return renamed;
  }

  async function deleteList(id: string) {
    await invoke<void>('delete_task_list', { id });
    ++listLoadSequence.current; setListsLoading(false); setListsError('');
    setLists(current => current.filter(list => list.id !== id));
    setSelectedList(current => current === id ? 'inbox' : current);
    await loadTasks();
  }

  async function loadTasks() {
    const sequence = ++loadSequence.current;
    setLoading(true);
    setError('');
    try {
      const result = await invoke<DisplayResult>('display_tasks');
      if (sequence !== loadSequence.current) return;
      setTasks(result.tasks); updateViews({ views: result.views, versionId: result.versionId }); setHaveTasks(true);
    } catch (failure) {
      try {
        const fallback = await invoke<Task[]>('list_tasks');
        if (sequence !== loadSequence.current) return;
        setTasks(fallback); updateViews(null); setHaveTasks(true);
        setError(`显示扩展未执行，当前显示原始任务：${errorText(failure)}`);
      } catch (fallback) {
        if (sequence !== loadSequence.current) return;
        setHaveTasks(false); updateViews(null); setError(`无法加载任务：${errorText(fallback)}`);
      }
    } finally {
      if (sequence === loadSequence.current) setLoading(false);
    }
  }
  useEffect(() => {
    void loadTasks();
    void loadLists();
    void loadBuiltinStates();
    void invoke<Version>('get_evolution').then(setActiveVersion)
      .catch(failure => setError(`无法加载应用版本：${errorText(failure)}`));
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen('tasks-changed', () => { void loadTasks(); }).then(stop => { if (disposed) stop(); else unlisten = stop; })
      .catch(failure => setError(`无法接收任务更新：${errorText(failure)}`));
    const timer = window.setInterval(() => setClock(Date.now()), 60000);
    return () => { disposed = true; unlisten?.(); window.clearInterval(timer); };
  }, []);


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
  async function createPluginTask(pluginId: string, expectedForm: PluginTaskForm, title: string, expectedVersion: number) {
    await invoke<Task>('create_plugin_task', { pluginId, expectedForm, title, expectedVersion });
    await loadTasks();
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
    try {
      if (!await confirmAction(`确定删除“${task.title}”吗？此操作无法撤销。`)) return;
    } catch (failure) { setError(`无法显示确认窗口：${errorText(failure)}`); return; }
    setBusy(true); setError('');
    try { await invoke<void>('delete_task', { id: task.id }); await loadTasks(); }
    catch (failure) { setError(`删除失败：${errorText(failure)}`); }
    finally { setBusy(false); }
  }
  const listNames = new Map(lists.map(list => [list.id, list.name]));
  const card = (task: Task) => <TaskCard key={task.id} task={task} fields={activeVersion?.config.fields ?? []} listName={task.listId ? listNames.get(task.listId) : '收集箱'} busy={busy} onToggle={toggle} onEdit={setEditor} onDelete={remove} />;
  const context: PluginContext = {
    tasks, loading, haveTasks, busy, error, activeVersion, clock, editor, setEditor, lists, listsLoading, listsError,
    selectedList, setSelectedList, reloadLists: loadLists, createList, renameList, deleteList,
    features: [
      ...builtinPlugins.map(plugin => ({ kind: 'builtin' as const, id: plugin.id, label: plugin.label })),
      ...(pluginDisplay?.views ?? []).map(view => ({ kind: 'plugin' as const, id: view.pluginId, label: view.label }))
    ],
    reloadTasks: loadTasks,
    onActivated: async version => { setActiveVersion(version); await loadTasks(); },
    renderTask: card
  };
  const tabs = [
    ...builtinPlugins.filter(plugin => builtinStates?.some(state => state.id === plugin.id && state.enabled)).map(plugin => ({
      id: `builtin:${plugin.id}`, label: plugin.label, icon: plugin.icon, badge: plugin.badge?.(context) ?? null,
      content: <plugin.Component {...context} />
    })),
    ...(pluginDisplay?.views ?? []).map(item => ({
      id: `plugin:${item.pluginId}`, label: item.label, icon: 'blocks' as const, badge: null,
      content: <PluginView view={item} versionId={pluginDisplay!.versionId} tasks={tasks} renderTask={card} createTask={createPluginTask} />
    }))
  ];
  const currentSection = section === 'manager' ? 'manager' : tabs.some(tab => tab.id === section) ? section : builtinStates ? tabs[0]?.id ?? 'manager' : 'manager';
  const selectedTab = tabs.find(tab => tab.id === currentSection);

  return <div className="app-shell">
    <aside className="sidebar">
      <nav className="sidebar-section" aria-label="主要功能">
        {tabs.map(tab => <button type="button" key={tab.id} className={`sidebar-nav${currentSection === tab.id ? ' active' : ''}`} aria-current={currentSection === tab.id ? 'page' : undefined} onClick={() => setSection(tab.id)}><Icon name={tab.icon} /><span>{tab.label}</span>{tab.badge !== null && <span className="nav-count">{tab.badge}</span>}</button>)}
        <button type="button" className={`sidebar-nav${currentSection === 'manager' ? ' active' : ''}`} aria-current={currentSection === 'manager' ? 'page' : undefined} onClick={() => setSection('manager')}><Icon name="blocks" /><span>插件管理</span></button>
      </nav>
    </aside>
    <main className="workspace">
      {currentSection === 'manager' ? <PluginManager plugins={builtinPlugins} states={builtinStates} loading={pluginSettingsLoading} busy={pluginSettingsBusy} error={pluginSettingsError} generated={activeVersion?.config.plugins ?? null} onRetry={() => { void loadBuiltinStates(); }} onToggle={setBuiltinEnabled} onOpenEvolution={() => setSection('builtin:evolution')} /> : currentSection !== 'builtin:evolution' ? selectedTab?.content : null}
      {builtinStates?.some(state => state.id === 'evolution' && state.enabled) && <div hidden={currentSection !== 'builtin:evolution'}>{tabs.find(tab => tab.id === 'builtin:evolution')?.content}</div>}
    </main>
    {editor && <TaskForm key={editor === 'new' ? 'new' : editor.id} task={editor === 'new' ? null : editor} fields={activeVersion?.config.fields ?? []} lists={lists} defaultListId={lists.some(list => list.id === selectedList) ? selectedList : null} busy={busy} onCancel={() => setEditor(null)} onSave={save} />}
    {editor && error && <div className="modal-error" role="alert">{error}</div>}
  </div>;
}
