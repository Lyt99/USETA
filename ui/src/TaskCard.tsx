import type { FieldDefinition } from './evolution';
import type { Task } from './types';

interface Props {
  task: Task;
  fields: FieldDefinition[];
  busy: boolean;
  onToggle: (task: Task) => void;
  onEdit: (task: Task) => void;
  onDelete: (task: Task) => void;
}

export function TaskCard({ task, fields, busy, onToggle, onEdit, onDelete }: Props) {
  const date = task.dueAt ? new Date(task.dueAt) : null;
  const validDate = date && !Number.isNaN(date.getTime());
  const overdue = validDate && !task.completed && date.getTime() < Date.now();
  return <article className={`task-card${task.completed ? ' is-complete' : ''}`}>
    <div className="task-main"><input className="check" type="checkbox" checked={task.completed} disabled={busy} onChange={() => onToggle(task)} aria-label={`${task.completed ? '取消完成' : '完成'}：${task.title}`} />
      <div className="task-content"><h3>{task.title}</h3>{task.description && <p className="description">{task.description}</p>}
        <div className="task-meta">{task.project && <span className="project-label">{task.project}</span>}
          {validDate && <span className={overdue ? 'due overdue' : 'due'}>◷ {new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }).format(date)}</span>}
          {fields.map(field => {
            const value = task.customFields[field.key] ?? field.default;
            return value === undefined || value === null ? null : <span className="field-label" key={field.key}>{field.label}：{typeof value === 'boolean' ? (value ? '是' : '否') : String(value)}</span>;
          })}
        </div>
      </div>
    </div>
    <div className="task-actions"><button className="text-button" onClick={() => onEdit(task)} disabled={busy} aria-label={`编辑：${task.title}`}>编辑</button><button className="text-button danger" onClick={() => onDelete(task)} disabled={busy} aria-label={`删除：${task.title}`}>删除</button></div>
  </article>;
}
