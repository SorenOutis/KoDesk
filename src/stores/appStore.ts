import { defineStore } from 'pinia';
import { ref } from 'vue';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type {
  AdapterInfo,
  AppSettings,
  IntegrationEvent,
  PipCapabilities,
  PipSessionInfo,
  RecentTargetRecord,
  ShortcutStatus,
  WidgetInstanceRecord,
  WindowInfo,
  WorkspaceRecord,
} from '@/types/kodesk';
import { DEFAULT_SETTINGS } from '@/types/kodesk';

export function applyThemeToDocument(theme: AppSettings['theme'], reducedMotion: boolean) {
  if (typeof document === 'undefined') return;
  const resolved =
    theme === 'system'
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
        ? 'dark'
        : 'light'
      : theme;
  document.documentElement.dataset.theme = resolved;
  document.documentElement.classList.toggle('reduced-motion', reducedMotion);
}

export const useAppStore = defineStore('app', () => {
  const settings = ref<AppSettings>({ ...DEFAULT_SETTINGS });
  const paused = ref(false);
  const windows = ref<WindowInfo[]>([]);
  const pipSessions = ref<PipSessionInfo[]>([]);
  const pipCapabilities = ref<PipCapabilities | null>(null);
  const recentTargets = ref<RecentTargetRecord[]>([]);
  const shortcutStatus = ref<ShortcutStatus | null>(null);
  const widgets = ref<WidgetInstanceRecord[]>([]);
  const adapters = ref<AdapterInfo[]>([]);
  const events = ref<IntegrationEvent[]>([]);
  const workspaces = ref<WorkspaceRecord[]>([]);
  const errorMessage = ref<string | null>(null);
  const initialized = ref(false);

  async function init() {
    if (initialized.value) return;
    if (!isTauriRuntime()) {
      applyThemeToDocument(settings.value.theme, settings.value.reducedMotion);
      initialized.value = true;
      return;
    }
    try {
      const [s, p, caps, sess, recent, sc, w, ad, ev, ws] = await Promise.all([
        ipc.getSettings(),
        ipc.getBackgroundPaused(),
        ipc.getPipCapabilities(),
        ipc.listPipSessions(),
        ipc.listRecentTargets(),
        ipc.getLauncherShortcutStatus(),
        ipc.listWidgetInstances(),
        ipc.listIntegrations(),
        ipc.listIntegrationEvents(),
        ipc.listWorkspaces(),
      ]);
      settings.value = s;
      paused.value = p;
      pipCapabilities.value = caps;
      pipSessions.value = sess;
      recentTargets.value = recent;
      shortcutStatus.value = sc;
      widgets.value = w;
      adapters.value = ad;
      events.value = ev;
      workspaces.value = ws;
      applyThemeToDocument(s.theme, s.reducedMotion);
    } catch (err) {
      errorMessage.value = err instanceof Error ? err.message : String(err);
    } finally {
      initialized.value = true;
    }
  }

  async function saveSettings(next: AppSettings) {
    settings.value = { ...next };
    applyThemeToDocument(next.theme, next.reducedMotion);
    if (isTauriRuntime()) {
      await ipc.saveSettings(next);
    }
  }

  async function refreshWindows() {
    if (!isTauriRuntime()) return;
    windows.value = await ipc.listCapturableWindows();
  }

  async function refreshPip() {
    if (!isTauriRuntime()) return;
    const [sess, recent] = await Promise.all([ipc.listPipSessions(), ipc.listRecentTargets()]);
    pipSessions.value = sess;
    recentTargets.value = recent;
  }

  async function refreshWidgets() {
    if (!isTauriRuntime()) return;
    widgets.value = await ipc.listWidgetInstances();
  }

  async function refreshIntegrations() {
    if (!isTauriRuntime()) return;
    const [ad, ev] = await Promise.all([ipc.listIntegrations(), ipc.listIntegrationEvents()]);
    adapters.value = ad;
    events.value = ev;
  }

  async function refreshWorkspaces() {
    if (!isTauriRuntime()) return;
    workspaces.value = await ipc.listWorkspaces();
  }

  async function togglePaused() {
    const next = !paused.value;
    paused.value = next;
    if (isTauriRuntime()) {
      await ipc.setBackgroundPaused(next);
      await refreshIntegrations();
    }
  }

  return {
    settings,
    paused,
    windows,
    pipSessions,
    pipCapabilities,
    recentTargets,
    shortcutStatus,
    widgets,
    adapters,
    events,
    workspaces,
    errorMessage,
    initialized,
    init,
    saveSettings,
    refreshWindows,
    refreshPip,
    refreshWidgets,
    refreshIntegrations,
    refreshWorkspaces,
    togglePaused,
  };
});
