/* Adapted from Vercel AI Elements (message, tool and confirmation), modified for
   React 18 and this application's persisted tool states. Copyright 2023 Vercel, Inc.
   Licensed under Apache-2.0; see AI-ELEMENTS-LICENSE.txt. */
import type { HTMLAttributes, ReactNode } from 'react';
import { cn } from '../../lib/utils';
import { Card } from './card';

export function Message({ from, className, ...props }: HTMLAttributes<HTMLElement> & { from: 'user' | 'assistant' }) {
  return <article className={cn('evolution-exchange', from === 'user' ? 'is-user' : 'is-assistant', className)} {...props} />;
}

export function MessageContent({ from, className, ...props }: HTMLAttributes<HTMLDivElement> & { from: 'user' | 'assistant' }) {
  return <div className={cn(from === 'user' ? 'evolution-user-message' : 'evolution-answer', className)} {...props} />;
}

export function Tool({ title, state, input }: { title: string; state: string; input: string }) {
  return <details className="agent-tool">
    <summary className="agent-tool-heading"><strong>{title}</strong><span className="agent-tool-state">{state}</span></summary>
    <div className="agent-tool-content"><strong>请求参数</strong><pre>{input}</pre></div>
  </details>;
}

export function Confirmation({ title, children }: { title: string; children: ReactNode }) {
  return <Card className="evolution-answer agent-pending" role="status">
    <strong>{title}</strong>{children}
  </Card>;
}
