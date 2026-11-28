export function describePluginPermission(permission: string): string {
  switch (permission) {
    case 'tasks.read': return 'tasks.read（读取任务内容）';
    case 'tasks.create': return 'tasks.create（你提交插件表单时创建任务）';
    default: return `${permission}（当前不支持）`;
  }
}

export function describePluginPermissions(permissions: readonly string[]): string {
  return permissions.length ? permissions.map(describePluginPermission).join('、') : '无';
}
