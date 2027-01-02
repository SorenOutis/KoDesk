import { invoke } from '@tauri-apps/api/core';
import type {
  AdapterInfo,
  AppSettings,
  IntegrationEvent,
  PipCapabilities,
  PipSessionInfo,
  RecentTargetRecord,
  ShortcutStatus,
  SystemMetrics,
  WidgetInstanceRecord,
  WindowInfo,
  WorkspaceRecord,
} from '@/types/kodesk';
import { AppSettingsSchema } from '@/types/kodesk';

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauriRuntime()) {
    throw new Error(`Tauri runtime unavailable for command: ${cmd}`);
  }
  return invoke<T>(cmd, args);
}

export const ipc = {
  // Settings & system
  getSettings: async (): Promise<AppSettings> => {
    const raw = await call<unknown>('get_settings');
    return AppSettingsSchema.parse(raw);
  },
  saveSettings: async (settings: AppSettings): Promise<void> => {
    const validated = AppSettingsSchema.parse(settings);
    await call('save_settings', { settings: validated });
  },
  getBackgroundPaused: () => call<boolean>('get_background_paused'),
  setBackgroundPaused: (paused: boolean) => call<boolean>('set_background_paused', { paused }),
  openMainWindow: () => call<void>('open_main_window'),

  // Window PiP
  listCapturableWindows: () => call<WindowInfo[]>('list_capturable_windows'),
  getPipCapabilities: () => call<PipCapabilities>('get_pip_capabilities'),
  listPipSessions: () => call<PipSessionInfo[]>('list_pip_sessions'),
  startPip: (args: {
    sourceHwnd: number;
    processName: string;
    title: string;
    width?: number;
    opacity?: number;
    locked?: boolean;
    engine?: 'auto' | 'dwm' | 'wgc';
  }) => call<PipSessionInfo>('start_pip', args),
  updatePipSession: (args: {
    id: string;
    width?: number;
    opacity?: number;
    locked?: boolean;
    interactive?: boolean;
    visible?: boolean;
  }) => call<PipSessionInfo>('update_pip_session', args),
  focusPipSource: (id: string) => call<void>('focus_pip_source', { id }),
  restorePipBehind: (id: string) => call<void>('restore_pip_behind', { id }),
  setPipHiddenMode: (id: string, hidden: boolean) =>
    call<PipSessionInfo>('set_pip_hidden_mode', { id, hidden }),
  focusWindow: (hwnd: number) => call<void>('focus_window', { hwnd }),
  relaunchBrowserPipReady: (processName: string) =>
    call<string>('relaunch_browser_pip_ready', { processName }),
  stopPip: (id: string) => call<void>('stop_pip', { id }),
  stopAllPip: () => call<void>('stop_all_pip'),
  toggleAllPipVisibility: () => call<boolean>('toggle_all_pip_visibility'),
  listRecentTargets: () => call<RecentTargetRecord[]>('list_recent_targets'),

  // Shortcuts & launcher
  getLauncherShortcutStatus: () => call<ShortcutStatus>('get_launcher_shortcut_status'),
  updateLauncherShortcut: (accelerator: string) =>
    call<ShortcutStatus>('update_launcher_shortcut', { accelerator }),
  showLauncher: () => call<void>('show_launcher'),
  closeLauncher: () => call<void>('close_launcher'),
  setLauncherLayout: (layout: 'radial' | 'cards') => call<void>('set_launcher_layout', { layout }),

  // Widgets
  listWidgetInstances: () => call<WidgetInstanceRecord[]>('list_widget_instances'),
  getWidgetInstance: (id: string) => call<WidgetInstanceRecord | null>('get_widget_instance', { id }),
  createWidgetInstance: (args: {
    widgetId: string;
    title: string;
    width: number;
    height: number;
    configJson: string;
  }) => call<WidgetInstanceRecord>('create_widget_instance', args),
  updateWidgetInstance: (instance: WidgetInstanceRecord) =>
    call<WidgetInstanceRecord>('update_widget_instance', { instance }),
  deleteWidgetInstance: (id: string) => call<void>('delete_widget_instance', { id }),
  toggleAllWidgets: () => call<boolean>('toggle_all_widgets'),
  getSystemMetrics: () => call<SystemMetrics>('get_system_metrics'),

  // Integrations
  listIntegrations: () => call<AdapterInfo[]>('list_integrations'),
  listIntegrationEvents: () => call<IntegrationEvent[]>('list_integration_events'),
  updateIntegrationConfig: (args: { adapterId: string; enabled: boolean; configJson: string }) =>
    call<void>('update_integration_config', args),

  // Workspaces
  listWorkspaces: () => call<WorkspaceRecord[]>('list_workspaces'),
  createWorkspace: (name: string) => call<WorkspaceRecord>('create_workspace', { name }),
  renameWorkspace: (id: string, name: string) => call<void>('rename_workspace', { id, name }),
  deleteWorkspace: (id: string) => call<void>('delete_workspace', { id }),
  snapshotWorkspace: (id: string) => call<number>('snapshot_workspace', { id }),
  switchWorkspace: (id: string) => call<void>('switch_workspace', { id }),
};
