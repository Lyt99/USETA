import type { Task } from './types';

export type ViewNode =
  | { type: 'text'; text: string }
  | { type: 'group'; title: string; children: ViewNode[] }
  | { type: 'row'; children: ViewNode[] }
  | { type: 'grid'; columns: number; children: ViewNode[] }
  | { type: 'task'; taskId: string };

export interface PluginView { pluginId: string; label: string; root: ViewNode }
export interface DisplayResult { tasks: Task[]; views: PluginView[] }
