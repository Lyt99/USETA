export interface Task {
  id: string;
  title: string;
  description: string;
  project: string;
  listId: string | null;
  dueAt: string | null;
  completed: boolean;
  createdAt: string;
  updatedAt: string;
  customFields: Record<string, unknown>;
}

export interface TaskList {
  id: string;
  name: string;
}

export type TaskInput = Pick<Task, 'title' | 'description' | 'project' | 'listId' | 'dueAt' | 'customFields'>;
