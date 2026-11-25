export interface FieldDefinition {
  key: string;
  label: string;
  type: 'text' | 'number' | 'boolean';
  default?: string | number | boolean;
}

export interface AppConfig {
  view: { kind: 'list' | 'board'; groupBy: string; sortField?: string; sortAscending?: boolean; sortAfterHour?: number };
  fields: FieldDefinition[];
  workflows: Array<{ id: string; event: string; titleContains?: string; project?: string; createTitle: string }>;
  plugins: Array<{ id: string; source: string; permissions: string[] }>;
  reminders: Array<{ id: string; label: string; hour: number; minute: number; daysOfWeek: number[]; timezone: string; enabled: boolean }>;
}

export interface Version { id: number; config: AppConfig; createdAt: string }
export interface Draft {
  id: string;
  request: string;
  expectedActiveVersion: number;
  changes: Array<Record<string, unknown>>;
  config: AppConfig;
  error: string | null;
  status: string;
  createdAt: string;
}
export interface ModelSettings { endpoint: string; model: string; hasApiKey: boolean }
export interface ReminderAttempt {
  reminderId: string;
  date: string;
  label: string;
  scheduledAt: string;
  attemptedAt: string;
  overdueCount: number;
  status: 'unknown' | 'sent' | 'failed';
  reason: string | null;
}
