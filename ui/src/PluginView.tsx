import type { ReactNode } from 'react';
import type { PluginView as PluginViewData, ViewNode } from './pluginTypes';
import type { Task } from './types';

interface Props {
  view: PluginViewData;
  tasks: Task[];
  renderTask: (task: Task) => ReactNode;
}

export function PluginView({ view, tasks, renderTask }: Props) {
  const byId = new Map(tasks.map(task => [task.id, task]));
  function render(node: ViewNode): ReactNode {
    switch (node.type) {
      case 'text': return <p className="plugin-text">{node.text}</p>;
      case 'task': {
        const task = byId.get(node.taskId);
        return task ? renderTask(task) : <p className="form-error">此任务已不可用，请重新加载。</p>;
      }
      case 'group': return <section className="plugin-group"><h2>{node.title}</h2>{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</section>;
      case 'row': return <div className="plugin-row">{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</div>;
      case 'grid': return <div className={`plugin-grid plugin-grid-${node.columns}`}>{node.children.map((child, index) => <div key={index}>{render(child)}</div>)}</div>;
    }
  }
  return <section className="panel-page"><div className="panel-heading"><span className="eyebrow">CUSTOM VIEW</span><h1>{view.label}</h1><p>由插件 {view.pluginId} 生成；任务操作仍由应用处理。</p></div>{render(view.root)}</section>;
}
