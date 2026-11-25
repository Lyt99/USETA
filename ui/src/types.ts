export interface Task {
  id: string;
  title: string;
  description: string;
  project: string;
  dueAt: string | null;
  completed: boolean;
  createdAt: string;
  updatedAt: string;
  customFields: Record<string, unknown>;
}

export type TaskInput = Pick<Task, 'title' | 'description' | 'project' | 'dueAt' | 'customFields'>;
