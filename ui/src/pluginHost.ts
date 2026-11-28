import type { ComponentType, ReactNode } from 'react';
import type { Version } from './evolution';
import type { IconName } from './Icon';
import type { Task, TaskList } from './types';

export interface FeatureHint {
  kind: 'builtin' | 'plugin';
  id: string;
  label: string;
}

// Bundled plugins run in the trusted application UI, not the generated-code sandbox.
export interface PluginContext {
  tasks: Task[];
  loading: boolean;
  haveTasks: boolean;
  busy: boolean;
  error: string;
  activeVersion: Version | null;
  features: FeatureHint[];
  clock: number;
  lists: TaskList[];
  listsLoading: boolean;
  listsError: string;
  selectedList: string;
  setSelectedList: (value: string) => void;
  reloadLists: () => Promise<void>;
  createList: (name: string) => Promise<TaskList>;
  renameList: (id: string, name: string) => Promise<TaskList>;
  deleteList: (id: string) => Promise<void>;
  editor: Task | 'new' | null;
  setEditor: (value: Task | 'new' | null) => void;
  reloadTasks: () => Promise<void>;
  onActivated: (version: Version) => Promise<void>;
  renderTask: (task: Task) => ReactNode;
}

export interface BuiltinPlugin {
  id: 'tasks' | 'evolution' | 'calendar';
  label: string;
  icon: IconName;
  description: string;
  Component: ComponentType<PluginContext>;
  badge?: (context: PluginContext) => number | null;
}

export interface BuiltinPluginState {
  id: BuiltinPlugin['id'];
  enabled: boolean;
}
