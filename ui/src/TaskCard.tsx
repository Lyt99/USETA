import { Icon } from './Icon';
import type { FieldDefinition } from './evolution';
import type { Task } from './types';

interface Props {
  task: Task;
  fields: FieldDefinition[];
  listName?: string;
  busy: boolean;
  onToggle: (task: Task) => void;
  onEdit: (task: Task) => void;
  onDelete: (task: Task) => void;
}

export function TaskCard({ task, fields, listName, busy, onToggle, onEdit, onDelete }: Props) {
  const date = task.dueAt ? new Date(task.dueAt) : null;
  const validDate = date && !Number.isNaN(date.getTime());
  const overdue = validDate && !task.completed && date.getTime() < Date.now();
  return <article className={`task-card${task.completed ? ' is-complete' : ''}`}>
    <div className="task-main"><input className="check" type="checkbox" checked={task.completed} disabled={busy} onChange={() => onToggle(task)} aria-label={`${task.completed ? '取消完成' : '完成'}：${task.title}`} />
      <div className="task-content"><h3>{task.title}</h3>{task.description && <p className="description">{task.description}</p>}
        <div className="task-meta">{listName && <span className="project-label"><Icon name="folder" size={12} />{listName}</span>}{task.project && task.project !== listName && <span className="project-label">项目：{task.project}</span>}
          {validDate && <span className={overdue ? 'due overdue' : 'due'}><Icon name="clock" size={13} /><time dateTime={task.dueAt ?? undefined}>{new Intl.DateTimeFormat('zh-CN', { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }).format(date)}</time></span>}
          {fields.map(field => {
            const value = task.customFields[field.key] ?? field.default;
            return value === undefined || value === null ? null : <span className="field-label" key={field.key}>{field.label}：{typeof value === 'boolean' ? (value ? '是' : '否') : String(value)}</span>;
          })}
        </div>
      </div>
    </div>
    <div className="task-actions"><button className="text-button" onClick={() => onEdit(task)} disabled={busy} aria-label={`编辑：${task.title}`} title="编辑任务"><Icon name="edit" size={16} /></button><button className="text-button danger" onClick={() => onDelete(task)} disabled={busy} aria-label={`删除：${task.title}`} title="删除任务"><Icon name="trash" size={16} /></button></div>
  </article>;
}
