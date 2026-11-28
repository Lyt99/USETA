import type { ReactNode } from 'react';
import { Icon } from './Icon';
import { Button } from './components/ui/button';
import { Message, MessageContent, Tool, Confirmation } from './components/ui/ai-elements';
import type { ChatSnapshot, Draft } from './evolution';

interface Props {
  chat: ChatSnapshot | null;
  drafts: Draft[];
  pendingMessage: string | null;
  streamText: string;
  busy: boolean;
  onSuggestion: (text: string) => void;
  onResolveTool: (id: string, approved: boolean) => void;
  renderDraft: (draft: Draft) => ReactNode;
}

function toolLabel(name: string): string {
  return ({ inspect_app: '查看应用配置', propose_changes: '生成变更候选', fetch: '访问网页' } as Record<string, string>)[name] ?? name;
}

function toolResult(content: string | null): Record<string, unknown> | null {
  if (!content) return null;
  try {
    const value: unknown = JSON.parse(content);
    return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : null;
  } catch { return null; }
}

export function AgentTranscript({ chat, drafts, pendingMessage, streamText, busy, onSuggestion, onResolveTool, renderDraft }: Props) {
  const calls = new Map(chat?.messages.flatMap(record => (record.message.tool_calls ?? []).map(call => [call.id, call] as const)) ?? []);
  const pending = chat?.pending;
  const isEmpty = !chat?.messages.length && !pendingMessage && !streamText && !pending;

  return <div className={`evolution-thread${isEmpty ? ' is-empty' : ''}`}>
    {isEmpty && <div className="evolution-welcome">
      <span className="evolution-welcome-icon"><Icon name="sparkles" size={27} /></span>
      <h2>想让待办变得更好用？</h2>
      <p>直接告诉我你想修改哪个功能以及具体需求。我可以追问并生成候选方案，确认后才会应用。</p>
      <div className="evolution-suggestions">
        <Button type="button" variant="outline" onClick={() => onSuggestion('为任务增加优先级字段')}>添加优先级字段</Button>
        <Button type="button" variant="outline" onClick={() => onSuggestion('增加精力字段，晚上优先显示低精力任务')}>按精力安排任务</Button>
      </div>
    </div>}
    {chat?.messages.map(({ id, message }) => {
      if (message.role === 'user') return <Message from="user" key={id}><MessageContent from="user" className="agent-chat-text">{message.content}</MessageContent></Message>;
      if (message.role === 'assistant') return <Message from="assistant" key={id}>
        {(message.content || message.tool_calls?.length) && <div className="evolution-assistant-message"><span className="evolution-assistant-icon"><Icon name="sparkles" size={16} /></span><MessageContent from="assistant">
          <div className="evolution-answer-heading"><strong>改造助手</strong></div>
          {message.content && <p className="agent-chat-text">{message.content}</p>}
          {message.tool_calls?.map(call => <Tool key={call.id} title={toolLabel(call.function.name)} state={pending?.id === call.id ? pending.state === 'running' ? '执行中或已中断' : '等待你的决定' : chat.messages.some(record => record.message.role === 'tool' && record.message.tool_call_id === call.id) ? '已返回结果' : '等待结果'} input={call.function.arguments} />)}
        </MessageContent></div>}
      </Message>;
      if (message.role === 'tool') {
        const call = calls.get(message.tool_call_id ?? '');
        const result = toolResult(message.content);
        const draftId = result?.ok === true && typeof result.draftId === 'string' ? result.draftId : null;
        const draft = draftId ? drafts.find(item => item.id === draftId) : undefined;
        return <Message from="assistant" key={id}><div className="evolution-assistant-message"><span className="evolution-assistant-icon"><Icon name="sparkles" size={16} /></span><MessageContent from="assistant">
          <div className="evolution-answer-heading"><strong>{toolLabel(call?.function.name ?? '工具')}结果</strong></div>
          {draft ? renderDraft(draft) : draftId ? <p>候选 {draftId} 暂时无法从候选列表找到。</p> : <details><summary>查看工具返回内容</summary><pre>{message.content ?? ''}</pre></details>}
        </MessageContent></div></Message>;
      }
      return null;
    })}
    {pendingMessage && <Message from="user"><MessageContent from="user" className="agent-chat-text">{pendingMessage}</MessageContent></Message>}
    {streamText && <Message from="assistant"><div className="evolution-assistant-message"><span className="evolution-assistant-icon"><Icon name="sparkles" size={16} /></span><MessageContent from="assistant">
      <div className="evolution-answer-heading"><strong>改造助手</strong></div>
      <p className="agent-chat-text">{streamText}</p>
    </MessageContent></div></Message>}
    {pending && <Confirmation title={`${toolLabel(pending.name)} · ${pending.state === 'pending' ? '等待批准' : '执行中或已中断'}`}>
      {pending.name === 'fetch' && <><p>网址：<span className="agent-url">{String(pending.arguments.url ?? '')}</span></p><p>允许后将访问网站，且网页内容会发送给模型服务。</p></>}
      {pending.state === 'pending' ? <div className="agent-actions"><Button type="button" disabled={busy} onClick={() => onResolveTool(pending.id, true)}>允许此次访问</Button><Button type="button" variant="outline" disabled={busy} onClick={() => onResolveTool(pending.id, false)}>拒绝</Button></div> : <><p>请求可能仍在执行；若已中断，不会自动重发。</p><Button type="button" variant="outline" disabled={busy} onClick={() => onResolveTool(pending.id, false)}>放弃此请求</Button></>}
      <p>处理此请求后，才能开始新对话。</p>
    </Confirmation>}
    {busy && <p className="evolution-thinking" role="status"><span className="loading-dot" />{pendingMessage ? '正在等待模型回复…' : '正在处理…'}</p>}
  </div>;
}

export function CandidateHistory({ drafts, recordsLoaded, renderDraft }: Pick<Props, 'drafts' | 'renderDraft'> & { recordsLoaded: boolean }) {
  if (!recordsLoaded) return <p className="muted">记录尚未加载。</p>;
  if (drafts.length === 0) return <p className="muted">还没有候选方案。</p>;
  return <div className="record-list">{[...drafts].reverse().map(draft => <article className="record" key={draft.id}><p className="muted agent-chat-text">{draft.request}</p>{renderDraft(draft)}</article>)}</div>;
}
