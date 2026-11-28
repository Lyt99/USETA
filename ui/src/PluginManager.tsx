import { describePluginPermissions } from './pluginPermissions';
import { Button } from './components/ui/button';
import { Card } from './components/ui/card';
import type { AppConfig } from './evolution';
import type { BuiltinPlugin, BuiltinPluginState } from './pluginHost';

interface Props {
  plugins: readonly BuiltinPlugin[];
  states: BuiltinPluginState[] | null;
  loading: boolean;
  busy: string | null;
  error: string;
  generated: AppConfig['plugins'] | null;
  onRetry: () => void;
  onToggle: (id: BuiltinPlugin['id'], enabled: boolean) => Promise<void>;
  onOpenEvolution: () => void;
}

export function PluginManager({ plugins, states, loading, busy, error, generated, onRetry, onToggle, onOpenEvolution }: Props) {
  const evolutionEnabled = states?.some(state => state.id === 'evolution' && state.enabled) ?? false;

  return <section className="panel-page">
    <div className="panel-heading"><span className="eyebrow">PLUGINS</span><h1>插件管理</h1><p>按需启用或停用应用自带的功能。</p></div>
    <Card className="surface">
      <h2>内置插件</h2>
      <p className="muted">内置插件随应用一起安装，在受信任的应用界面中运行，不属于可通过对话更新的代码插件。停用不会删除已保存的数据。</p>
      {error && <div className="error-banner" role="alert"><span>{error}</span>{!states && <button onClick={onRetry} disabled={loading}>重新加载</button>}</div>}
      <div className="record-list">
        {plugins.map(plugin => {
          const state = states?.find(item => item.id === plugin.id);
          return <div className="record" key={plugin.id}>
            <div className="record-title"><strong>{plugin.label}</strong><span>{!state ? (loading ? '读取中…' : '状态未知') : state.enabled ? '已启用' : '已停用'}</span></div>
            <p className="muted">{plugin.description}</p>
            <Button type="button" variant="outline" aria-label={`${state?.enabled ? '停用' : '启用'}${plugin.label}`} disabled={!state || loading || busy !== null} onClick={() => state && void onToggle(plugin.id, !state.enabled)}>{busy === plugin.id ? '正在保存…' : state?.enabled ? '停用' : '启用'}</Button>
          </div>;
        })}
      </div>
    </Card>
    <Card className="surface">
      <h2>代码插件</h2>
      <p className="muted">由改造应用创建的代码插件在受限进程中运行，随应用版本管理，不与内置插件使用相同的权限。</p>
      {generated === null ? <p className="muted">应用版本暂不可用。</p> : generated.length === 0 ? <p className="muted">当前版本没有代码插件。</p> : <div className="record-list">{generated.map(plugin => <div className="record" key={plugin.id}>
        <div className="record-title"><strong>{plugin.id}</strong><span>当前版本</span></div>
        <p className="muted">申请的权限：{describePluginPermissions(plugin.permissions)}</p>
        <details><summary>查看源代码</summary><pre>{plugin.source}</pre></details>
      </div>)}</div>}
      <p className="muted">{evolutionEnabled ? '请在改造应用中审阅、更改或移除代码插件。' : '启用“改造应用”后，可以审阅、更改或移除代码插件。'}</p>
      <Button type="button" variant="outline" onClick={onOpenEvolution} disabled={!evolutionEnabled}>前往改造应用</Button>
    </Card>
  </section>;
}
