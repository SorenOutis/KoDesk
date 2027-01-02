import { z } from 'zod';

export const AppSettingsSchema = z.object({
  theme: z.enum(['light', 'dark', 'system']),
  reducedMotion: z.boolean(),
  closeToTray: z.boolean(),
  launchOnStartup: z.boolean(),
  defaultPipEngine: z.enum(['auto', 'dwm', 'wgc']),
  defaultPipOpacity: z.number().min(0.3).max(1),
  defaultPipWidth: z.number().int().min(200).max(1280),
  notificationsEnabled: z.boolean(),
});

export type AppSettings = z.infer<typeof AppSettingsSchema>;

export interface WindowInfo {
  hwnd: number;
  pid: number;
  processName: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
  isMinimized: boolean;
  isElevated: boolean;
  monitorId: string;
}

export interface PipCapabilities {
  platform: string;
  primaryEngine: string;
  dwmAvailable: boolean;
  wgcSupported: boolean;
  wgcBorderlessSupported: boolean;
  notes: string;
}

export interface PipSessionInfo {
  id: string;
  sourceHwnd: number;
  processName: string;
  title: string;
  engine: string;
  width: number;
  height: number;
  opacity: number;
  locked: boolean;
  interactive: boolean;
  visible: boolean;
  isMinimized: boolean;
  hiddenMode: boolean;
  lifecycleState: string;
  hiddenFallbackReason?: string | null;
  inputCapability: string;
  isElevated: boolean;
  fallbackReason?: string | null;
}

export interface RecentTargetRecord {
  id: string;
  processName: string;
  titleHint: string;
  lastUsedAt: string;
}

export interface ShortcutStatus {
  accelerator: string;
  registered: boolean;
  conflict: boolean;
  message: string;
}

export interface WidgetInstanceRecord {
  id: string;
  widgetId: string;
  title: string;
  configJson: string;
  monitorId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  opacity: number;
  pinned: boolean;
  compact: boolean;
  visible: boolean;
  updatedAt: string;
}

export interface SystemMetrics {
  cpuPercent: number;
  memoryUsedGb: number;
  memoryTotalGb: number;
  memoryPercent: number;
  diskUsedPercent: number;
  netRxKbps: number;
  netTxKbps: number;
}

export interface AdapterInfo {
  id: string;
  name: string;
  tier: number;
  enabled: boolean;
  status: string;
  description: string;
  configJson: string;
}

export interface IntegrationEvent {
  id: string;
  adapterId: string;
  sourceName: string;
  tier: number;
  status: 'idle' | 'active' | 'waiting' | 'error' | 'exited' | 'unknown';
  summary: string;
  changedFiles: string[];
  hwnd: number | null;
  timestamp: string;
}

export interface WorkspaceRecord {
  id: string;
  name: string;
  isPreset: boolean;
  isActive: boolean;
  itemCount: number;
  createdAt: string;
  updatedAt: string;
}

export const DEFAULT_SETTINGS: AppSettings = {
  theme: 'dark',
  reducedMotion: false,
  closeToTray: true,
  launchOnStartup: false,
  defaultPipEngine: 'auto',
  defaultPipOpacity: 1,
  defaultPipWidth: 420,
  notificationsEnabled: true,
};
