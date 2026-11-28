import { calendarPlugin } from '../CalendarPanel';
import { evolutionPlugin } from '../EvolutionPanel';
import type { BuiltinPlugin } from '../pluginHost';
import { tasksPlugin } from './tasks';

export const builtinPlugins: readonly BuiltinPlugin[] = [tasksPlugin, evolutionPlugin, calendarPlugin];
