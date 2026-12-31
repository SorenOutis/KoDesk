import { describe, expect, it } from 'vitest';
import { AppSettingsSchema, DEFAULT_SETTINGS } from '@/types/kodesk';
import { getWidgetDefinition, WIDGET_DEFINITIONS } from '@/widgets/registry';

describe('KoDesk frontend schemas and widget registry', () => {
  it('validates default app settings with Zod', () => {
    const parsed = AppSettingsSchema.parse(DEFAULT_SETTINGS);
    expect(parsed.defaultPipEngine).toBe('auto');
    expect(parsed.defaultPipWidth).toBe(420);
  });

  it('rejects out-of-range PiP opacity and width', () => {
    expect(() =>
      AppSettingsSchema.parse({ ...DEFAULT_SETTINGS, defaultPipOpacity: 0.1 }),
    ).toThrow();
    expect(() =>
      AppSettingsSchema.parse({ ...DEFAULT_SETTINGS, defaultPipWidth: 50 }),
    ).toThrow();
  });

  it('exposes exactly the 4 distinct v0.1 MVP widgets', () => {
    expect(WIDGET_DEFINITIONS).toHaveLength(4);
    expect(getWidgetDefinition('quick-notes')?.name).toBe('Quick Notes');
    expect(getWidgetDefinition('system-monitor')?.category).toBe('System');
    expect(getWidgetDefinition('focus-timer')?.category).toBe('Productivity');
    expect(getWidgetDefinition('agent-activity')?.category).toBe('Developer');
    expect(getWidgetDefinition('non-existent')).toBeUndefined();
  });
});
