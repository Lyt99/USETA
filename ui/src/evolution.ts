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

export interface AgentToolCall {
  id: string;
  type: string;
  function: { name: string; arguments: string };
}
export interface AgentMessage {
  role: string;
  content: string | null;
  tool_calls?: AgentToolCall[];
  tool_call_id?: string;
}
export interface ChatRecord { id: number; message: AgentMessage }
export interface PendingTool { id: string; name: string; arguments: Record<string, unknown>; state: 'pending' | 'running' }
export interface ChatSnapshot { messages: ChatRecord[]; pending: PendingTool | null }

export type AgentStreamEvent =
  | { type: 'started' }
  | { type: 'delta'; text: string }
  | { type: 'snapshot'; snapshot: ChatSnapshot };

export interface AgentViewState {
  chat: ChatSnapshot | null;
  pendingMessage: string | null;
  streamText: string;
}

export function applyAgentStreamEvent(state: AgentViewState, event: AgentStreamEvent): AgentViewState {
  switch (event.type) {
    case 'started': return { ...state, streamText: '' };
    case 'delta': return { ...state, streamText: state.streamText + event.text };
    case 'snapshot': return { chat: event.snapshot, pendingMessage: null, streamText: '' };
  }
}

export function createAgentStreamHandler(update: (event: AgentStreamEvent) => void, clear: () => void) {
  let active = true;
  return {
    onEvent(event: AgentStreamEvent) { if (active) update(event); },
    close() { if (active) { active = false; clear(); } }
  };
}
