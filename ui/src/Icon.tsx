import type { ReactNode, SVGProps } from 'react';

export type IconName = 'inbox' | 'sparkles' | 'calendar' | 'blocks' | 'check' | 'plus' | 'list' | 'clock' | 'folder' | 'edit' | 'trash' | 'close' | 'settings' | 'arrowUp';

const icons: Record<IconName, ReactNode> = {
  inbox: <><path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z" /><path d="M3 14h4l2 3h6l2-3h4" /></>,
  sparkles: <><path d="m12 3 1.3 3.7L17 8l-3.7 1.3L12 13l-1.3-3.7L7 8l3.7-1.3L12 3Z" /><path d="m5 14 .9 2.1L8 17l-2.1.9L5 20l-.9-2.1L2 17l2.1-.9L5 14ZM19 13l.7 1.3L21 15l-1.3.7L19 17l-.7-1.3L17 15l1.3-.7L19 13Z" /></>,
  calendar: <><rect x="3" y="5" width="18" height="16" rx="2" /><path d="M16 3v4M8 3v4M3 10h18M8 15l2 2 5-5" /></>,
  blocks: <><rect x="3" y="3" width="7" height="7" rx="1.5" /><rect x="14" y="3" width="7" height="7" rx="1.5" /><rect x="3" y="14" width="7" height="7" rx="1.5" /><rect x="14" y="14" width="7" height="7" rx="1.5" /></>,
  check: <path d="m5 12 4 4L19 6" />,
  plus: <path d="M12 5v14M5 12h14" />,
  list: <><path d="M9 6h12M9 12h12M9 18h12" /><path d="m3 6 1 1 2-2M3 12l1 1 2-2M3 18l1 1 2-2" /></>,
  clock: <><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" /></>,
  folder: <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />,
  edit: <><path d="M12 20h9" /><path d="m16.5 3.5 4 4M4 20l4.5-1L20 7.5a1.4 1.4 0 0 0 0-2l-1.5-1.5a1.4 1.4 0 0 0-2 0L5 15.5 4 20Z" /></>,
  trash: <><path d="M4 7h16M9 7V4h6v3M6 7l1 14h10l1-14M10 11v6M14 11v6" /></>,
  settings: <><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.7 1.7 0 0 0 .34 1.88l.06.06-1.72 2.98-.08-.02a1.7 1.7 0 0 0-1.8.65l-.05.07h-3.44l-.05-.07a1.7 1.7 0 0 0-1.8-.65l-.08.02-1.72-2.98.06-.06A1.7 1.7 0 0 0 7.46 15l-.08-.03v-3.44l.08-.03a1.7 1.7 0 0 0 .34-1.88l-.06-.06L9.46 6.6l.08.02a1.7 1.7 0 0 0 1.8-.65l.05-.07h3.44l.05.07a1.7 1.7 0 0 0 1.8.65l.08-.02 1.72 2.98-.06.06a1.7 1.7 0 0 0 .34 1.88l.08.03v3.44l-.08.03Z" transform="translate(-1.2 -1.2)" /></>,
  arrowUp: <path d="M12 19V5m-6 6 6-6 6 6" />,
  close: <path d="m6 6 12 12M18 6 6 18" />
};

interface IconProps extends Omit<SVGProps<SVGSVGElement>, 'name'> {
  name: IconName;
  size?: number;
}

export function Icon({ name, size = 18, ...props }: IconProps) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" {...props}>{icons[name]}</svg>;
}
