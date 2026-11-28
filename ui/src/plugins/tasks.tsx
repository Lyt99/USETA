import { useMemo, useState, type FormEvent } from 'react';
import { Icon } from '../Icon';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import type { BuiltinPlugin, PluginContext } from '../pluginHost';
import './tasks.css';

type ListDialog = { kind: 'create' } | { kind: 'rename' | 'delete'; id: string; name: string };

function TasksPage({ tasks, loading, haveTasks, busy, error, activeVersion, clock, editor, setEditor, reloadTasks, renderTask, lists, listsLoading, listsError, selectedList, setSelectedList, reloadLists, createList, renameList, deleteList }: PluginContext) {
  const [dialog, setDialog] = useState<ListDialog | null>(null);
  const [name, setName] = useState('');
  const [dialogError, setDialogError] = useState('');
  const [saving, setSaving] = useState(false);
  const [retryError, setRetryError] = useState('');

  const counts = useMemo(() => {
    const result = new Map<string, number>();
    for (const task of tasks) {
      const key = task.listId ?? 'inbox';
      result.set(key, (result.get(key) ?? 0) + 1);
    }
    return result;
  }, [tasks]);
  const visible = useMemo(() => {
    const result = tasks.filter(task => selectedList === 'all' || (selectedList === 'inbox' ? task.listId == null : task.listId === selectedList));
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
  }, [tasks, selectedList, activeVersion, clock]);
  const selectedName = selectedList === 'all' ? '全部任务' : selectedList === 'inbox' ? '收集箱' : lists.find(list => list.id === selectedList)?.name ?? '清单';
  const remaining = visible.filter(task => !task.completed).length;

  function openDialog(next: ListDialog) {
    setName(next.kind === 'rename' ? next.name : '');
    setDialogError('');
    setDialog(next);
  }
  function closeDialog() {
    if (!saving) setDialog(null);
  }
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!dialog || saving) return;
    const trimmed = name.trim();
    if (dialog.kind !== 'delete' && !trimmed) {
      setDialogError('请输入清单名称。');
      return;
    }
    setSaving(true);
    setDialogError('');
    try {
      if (dialog.kind === 'create') {
        const list = await createList(trimmed);
        setSelectedList(list.id);
      } else if (dialog.kind === 'rename') {
        await renameList(dialog.id, trimmed);
      } else {
        await deleteList(dialog.id);
        if (selectedList === dialog.id) setSelectedList('inbox');
      }
      setDialog(null);
    } catch (reason) {
      setDialogError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setSaving(false);
    }
  }
  async function retryLists() {
    setRetryError('');
    try { await reloadLists(); }
    catch (reason) { setRetryError(reason instanceof Error ? reason.message : String(reason)); }
  }

  return <div className="tasks-workspace">
    <aside className="tasks-lists" aria-label="任务清单">
      <div className="tasks-lists-heading"><span className="eyebrow">清单</span><button className="icon-button" aria-label="新建清单" onClick={() => openDialog({ kind: 'create' })} disabled={listsLoading}><Icon name="plus" size={18} /></button></div>
      <nav aria-label="选择清单">
        <button className={`tasks-nav ${selectedList === 'all' ? 'active' : ''}`} aria-current={selectedList === 'all' ? 'page' : undefined} onClick={() => setSelectedList('all')}><Icon name="list" size={17} /><span>全部任务</span><span className="tasks-count">{loading || !haveTasks ? '—' : tasks.length}</span></button>
        <button className={`tasks-nav ${selectedList === 'inbox' ? 'active' : ''}`} aria-current={selectedList === 'inbox' ? 'page' : undefined} onClick={() => setSelectedList('inbox')}><Icon name="inbox" size={17} /><span>收集箱</span><span className="tasks-count">{loading || !haveTasks ? '—' : counts.get('inbox') ?? 0}</span></button>
        {lists.map(list => <div className="tasks-list-row" key={list.id}>
          <button className={`tasks-nav ${selectedList === list.id ? 'active' : ''}`} aria-current={selectedList === list.id ? 'page' : undefined} onClick={() => setSelectedList(list.id)}><Icon name="folder" size={17} /><span className="tasks-list-name">{list.name}</span><span className="tasks-count">{loading || !haveTasks ? '—' : counts.get(list.id) ?? 0}</span></button>
          <button className="icon-button tasks-list-action" aria-label={`重命名 ${list.name}`} onClick={() => openDialog({ kind: 'rename', id: list.id, name: list.name })}><Icon name="edit" size={15} /></button>
          <button className="icon-button tasks-list-action" aria-label={`删除 ${list.name}`} onClick={() => openDialog({ kind: 'delete', id: list.id, name: list.name })}><Icon name="trash" size={15} /></button>
        </div>)}
      </nav>
      {listsLoading && <p className="tasks-lists-status" role="status">正在加载清单…</p>}
      {(listsError || retryError) && <div className="tasks-lists-error" role="alert"><span>{retryError || listsError}</span><button onClick={retryLists} disabled={listsLoading}>重试</button></div>}
    </aside>
    <main className="tasks-main">
      <div className="tasks-heading"><div><span className="eyebrow">{new Intl.DateTimeFormat('zh-CN', { month: 'long', day: 'numeric', weekday: 'long' }).format(new Date(clock))}</span><h1>{selectedName}</h1><p>{loading || !haveTasks ? '任务暂不可用' : `${remaining} 项待完成 · ${visible.length - remaining} 项已完成`}</p></div><Button type="button" className="tasks-new-button" onClick={() => setEditor('new')} disabled={busy || !haveTasks}><Icon name="plus" size={17} strokeWidth={2.2} /> 新建任务</Button></div>
      <section className="tasks-section" aria-label="任务列表">
        {error && <div className="error-banner" role="alert"><span>{error}</span>{!editor && <button onClick={reloadTasks} disabled={loading || busy}>重新加载</button>}</div>}
        {loading ? <div className="empty-state" role="status"><span className="loading-dot" />正在加载任务…</div> : !haveTasks ? <div className="empty-state">任务暂不可用，请检查错误后重新加载。</div> : visible.length === 0 ? <div className="empty-state"><div className="empty-icon" aria-hidden="true"><Icon name="check" size={25} /></div><h2>{tasks.length === 0 ? '从一件小事开始' : '这里还没有任务'}</h2><p>{tasks.length === 0 ? '创建你的第一个任务，让计划有处安放。' : '选择其他清单，或新建一个任务。'}</p><Button type="button" variant="outline" onClick={() => setEditor('new')} disabled={busy}>新建任务</Button></div> : <div className="task-list">{visible.map(renderTask)}</div>}
      </section>
    </main>
    {dialog && <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) closeDialog(); }}>
      <section className="dialog" role="dialog" aria-modal="true" aria-labelledby="list-dialog-title" onKeyDown={event => { if (event.key === 'Escape') closeDialog(); }}>
        <div className="dialog-heading"><div><span className="eyebrow">清单管理</span><h2 id="list-dialog-title">{dialog.kind === 'create' ? '新建清单' : dialog.kind === 'rename' ? '重命名清单' : '删除清单'}</h2></div><button type="button" className="icon-button" aria-label="关闭" onClick={closeDialog} disabled={saving} autoFocus={dialog.kind === 'delete'}><Icon name="close" size={20} /></button></div>
        <form onSubmit={submit}>
          {dialog.kind === 'delete' ? <p>确定删除清单“{dialog.name}”吗？清单中的任务将移入收集箱，不会被删除。</p> : <label>清单名称<Input autoFocus required maxLength={100} value={name} onChange={event => setName(event.target.value)} disabled={saving} placeholder="输入清单名称" /></label>}
          {dialogError && <p className="form-error" role="alert">{dialogError}</p>}
          <div className="dialog-actions"><Button type="button" variant="outline" onClick={closeDialog} disabled={saving}>取消</Button><Button type="submit" disabled={saving}>{saving ? '处理中…' : dialog.kind === 'delete' ? '删除清单' : '保存'}</Button></div>
        </form>
      </section>
    </div>}
  </div>;
}

export const tasksPlugin: BuiltinPlugin = {
  id: 'tasks',
  label: '我的任务',
  icon: 'inbox',
  description: '管理清单和任务列表。',
  Component: TasksPage,
  badge: ({ tasks, haveTasks }) => haveTasks ? tasks.filter(task => !task.completed).length : null,
};
