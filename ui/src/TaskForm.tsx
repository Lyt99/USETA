import { useState, type FormEvent } from 'react';
import { Icon } from './Icon';
import { Button } from './components/ui/button';
import { Input } from './components/ui/input';
import type { FieldDefinition } from './evolution';
import type { Task, TaskInput, TaskList } from './types';

function localDate(value: string | null): string {
  if (!value) return '';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

interface Props {
  task: Task | null;
  fields: FieldDefinition[];
  lists: TaskList[];
  defaultListId: string | null;
  busy: boolean;
  onCancel: () => void;
  onSave: (input: TaskInput) => Promise<void>;
}

export function TaskForm({ task, fields, lists, defaultListId, busy, onCancel, onSave }: Props) {
  const [title, setTitle] = useState(task?.title ?? '');
  const [description, setDescription] = useState(task?.description ?? '');
  const [project, setProject] = useState(task?.project ?? '');
  const [listId, setListId] = useState((task ? task.listId : defaultListId) ?? '');
  const [dueAt, setDueAt] = useState(localDate(task?.dueAt ?? null));
  const [customFields, setCustomFields] = useState<Record<string, unknown>>({ ...task?.customFields });
  const [error, setError] = useState('');

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!title.trim()) { setError('请输入任务名称。'); return; }
    const date = dueAt ? new Date(dueAt) : null;
    if (date && Number.isNaN(date.getTime())) { setError('请输入有效的截止时间。'); return; }
    setError('');
    await onSave({ title: title.trim(), description, project: project.trim(), listId: listId || null, dueAt: date ? date.toISOString() : null, customFields });
  }

  return <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget && !busy) onCancel(); }}>
    <section className="dialog" role="dialog" aria-modal="true" aria-labelledby="form-title" onKeyDown={event => { if (event.key === 'Escape' && !busy) onCancel(); }}>
      <div className="dialog-heading"><div><span className="eyebrow">任务详情</span><h2 id="form-title">{task ? '编辑任务' : '新建任务'}</h2></div><button type="button" className="icon-button" aria-label="关闭" onClick={onCancel} disabled={busy}><Icon name="close" size={20} /></button></div>
      <form onSubmit={submit}>
        <label>任务名称 <span className="required">*</span><Input autoFocus required maxLength={500} value={title} onChange={event => setTitle(event.target.value)} placeholder="接下来要做什么？" /></label>
        <label>描述 <span className="optional">可选</span><textarea rows={3} value={description} onChange={event => setDescription(event.target.value)} placeholder="添加一些细节…" /></label>
        <div className="form-grid"><label>清单<select value={listId} onChange={event => setListId(event.target.value)}><option value="">收集箱</option>{listId && !lists.some(list => list.id === listId) && <option value={listId}>当前清单（暂不可用）</option>}{lists.map(list => <option key={list.id} value={list.id}>{list.name}</option>)}</select></label><label>截止时间 <span className="optional">本地时间</span><Input type="datetime-local" value={dueAt} onChange={event => setDueAt(event.target.value)} /></label></div>
        <label>项目 <span className="optional">可选，供已有规则使用</span><Input value={project} onChange={event => setProject(event.target.value)} placeholder="例如：工作" /></label>
        {fields.map(field => {
          const value = customFields[field.key] ?? field.default;
          if (field.type === 'boolean') return <label className="field-checkbox" key={field.key}><input type="checkbox" checked={Boolean(value)} onChange={event => setCustomFields(current => ({ ...current, [field.key]: event.target.checked }))} /> {field.label}</label>;
          return <label key={field.key}>{field.label}<Input type={field.type === 'number' ? 'number' : 'text'} value={value === undefined || value === null ? '' : String(value)} onChange={event => {
            const text = event.target.value;
            setCustomFields(current => {
              const next = { ...current };
              if (text === '') delete next[field.key];
              else next[field.key] = field.type === 'number' ? Number(text) : text;
              return next;
            });
          }} /></label>;
        })}
        {error && <p className="form-error" role="alert">{error}</p>}
        <div className="dialog-actions"><Button type="button" variant="outline" onClick={onCancel} disabled={busy}>取消</Button><Button type="submit" disabled={busy}>{busy ? '保存中…' : '保存任务'}</Button></div>
      </form>
    </section>
  </div>;
}
