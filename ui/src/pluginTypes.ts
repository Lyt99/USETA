import type { Task } from './types';

export interface PluginTaskForm {
  id: string;
  placeholder?: string | null;
  submitLabel?: string | null;
  defaults: {
    description: string;
    project: string;
    listId: string | null;
    dueAt: string | null;
    customFields: Record<string, string | number | boolean | null>;
  };
}

export type ViewNode =
  | { type: 'text'; text: string }
  | { type: 'group'; title: string; children: ViewNode[] }
  | { type: 'row'; children: ViewNode[] }
  | { type: 'grid'; columns: number; children: ViewNode[] }
  | { type: 'task'; taskId: string }
  | ({ type: 'taskForm' } & PluginTaskForm);

export interface PluginView { pluginId: string; label: string; root: ViewNode }
export interface DisplayResult { tasks: Task[]; views: PluginView[]; versionId: number }
