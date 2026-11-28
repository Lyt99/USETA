import { useRef, useState } from 'react';
import type { FormEvent, ReactNode } from 'react';
import { Button } from './components/ui/button';
import { Card } from './components/ui/card';
import { Input } from './components/ui/input';
import type { PluginTaskForm, PluginView as PluginViewData, ViewNode } from './pluginTypes';
import type { Task } from './types';

interface Props {
  view: PluginViewData;
  versionId: number;
  tasks: Task[];
  renderTask: (task: Task) => ReactNode;
  createTask: (pluginId: string, expectedForm: PluginTaskForm, title: string, expectedVersion: number) => Promise<void>;
}

function TaskCreationForm({ pluginId, versionId, form, createTask }: { pluginId: string; versionId: number; form: PluginTaskForm; createTask: Props['createTask'] }) {
  const [title, setTitle] = useState('');
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const pendingRef = useRef(false);
  const defaults = form.defaults;

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pendingRef.current || !title.trim() || title.length > 500) return;
    pendingRef.current = true;
    setPending(true);
    setError('');
    try {
      await createTask(pluginId, form, title.trim(), versionId);
      setTitle('');
    } catch (failure) {
      setError(`创建失败或结果未确认：${failure instanceof Error ? failure.message : String(failure)}。请先检查任务列表，避免重复创建。`);
    } finally {
      pendingRef.current = false;
      setPending(false);
    }
  }

  return <Card className="plugin-task-card">
    <form className="plugin-task-form settings-form" onSubmit={submit}>
      <label>任务标题<Input value={title} onChange={event => setTitle(event.target.value)} placeholder={form.placeholder ?? '输入任务标题'} maxLength={500} required disabled={pending} /></label>
      <details className="plugin-form-defaults"><summary>查看任务默认值</summary>
        <p>描述：{defaults.description || '无'}</p>
        <p>项目：{defaults.project || '无'}</p>
        <p>清单 ID：{defaults.listId ?? '收集箱'}</p>
        <p>截止时间：{defaults.dueAt === 'today' ? '今天结束时' : defaults.dueAt ?? '无'}</p>
        <p>自定义字段：{JSON.stringify(defaults.customFields)}</p>
      </details>
      {error && <p className="form-error" role="alert">{error}</p>}
      <Button className="plugin-submit" type="submit" disabled={pending || !title.trim() || title.length > 500}>{pending ? '正在创建…' : form.submitLabel ?? '添加任务'}</Button>
    </form>
  </Card>;
}

export function PluginView({ view, versionId, tasks, renderTask, createTask }: Props) {
  const byId = new Map(tasks.map(task => [task.id, task]));
  function render(node: ViewNode): ReactNode {
    switch (node.type) {
      case 'text': return <p className="plugin-text">{node.text}</p>;
      case 'task': {
        const task = byId.get(node.taskId);
        return task ? renderTask(task) : <p className="form-error">此任务已不可用，请重新加载。</p>;
      }
      case 'taskForm': {
        const { type: _type, ...form } = node;
        return <TaskCreationForm key={node.id} pluginId={view.pluginId} versionId={versionId} form={form} createTask={createTask} />;
      }
      case 'group': return <section aria-label={node.title}><Card className="plugin-group"><h2>{node.title}</h2>{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</Card></section>;
      case 'row': return <div className="plugin-row">{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</div>;
      case 'grid': return <div className={`plugin-grid plugin-grid-${node.columns}`}>{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</div>;
    }
  }
  return <section className="panel-page"><div className="panel-heading"><span className="eyebrow">CUSTOM VIEW</span><h1>{view.label}</h1><p>由插件 {view.pluginId} 生成；任务操作仍由应用处理。</p></div><div className="plugin-view-content">{render(view.root)}</div></section>;
}
