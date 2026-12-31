export type WidgetId = 'quick-notes' | 'system-monitor' | 'focus-timer' | 'agent-activity';

export interface WidgetDefinition {
  id: WidgetId;
  name: string;
  category: 'Essentials' | 'System' | 'Productivity' | 'Developer';
  description: string;
  defaultWidth: number;
  defaultHeight: number;
  defaultConfig: Record<string, unknown>;
}

export const WIDGET_DEFINITIONS: WidgetDefinition[] = [
  {
    id: 'quick-notes',
    name: 'Quick Notes',
    category: 'Essentials',
    description: 'Minimal floating scratchpad with debounced local SQLite autosave.',
    defaultWidth: 280,
    defaultHeight: 220,
    defaultConfig: { text: '' },
  },
  {
    id: 'system-monitor',
    name: 'System Monitor',
    category: 'System',
    description: 'Live CPU, RAM, Disk, and Network throughput. Pauses automatically when hidden.',
    defaultWidth: 260,
    defaultHeight: 190,
    defaultConfig: {},
  },
  {
    id: 'focus-timer',
    name: 'Focus / Pomodoro Timer',
    category: 'Productivity',
    description: 'Countdown, Pomodoro (25/5), and Deep Focus (50/10) presets in one widget.',
    defaultWidth: 250,
    defaultHeight: 190,
    defaultConfig: { presetMinutes: 25 },
  },
  {
    id: 'agent-activity',
    name: 'AI Agent Activity',
    category: 'Developer',
    description: 'Real-time observable Tier 1 & Tier 2 signals from developer apps and Git repos.',
    defaultWidth: 300,
    defaultHeight: 240,
    defaultConfig: {},
  },
];

export function getWidgetDefinition(id: string): WidgetDefinition | undefined {
  return WIDGET_DEFINITIONS.find((d) => d.id === id);
}
