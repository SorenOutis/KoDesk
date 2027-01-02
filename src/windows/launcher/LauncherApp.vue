<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, type Component } from 'vue';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import {
  PictureInPicture2,
  Blocks,
  Layers,
  EyeOff,
  Settings,
  X,
  ArrowLeft,
  Search,
  RefreshCw,
  Monitor,
  Globe,
  MessageSquare,
  Folder,
  FileText,
  Terminal,
  Cpu,
  Gamepad2,
  Code2,
  Music,
  AppWindow,
  Activity,
  Timer,
  Plus,
} from 'lucide-vue-next';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { WindowInfo, WorkspaceRecord } from '@/types/kodesk';
import { WIDGET_DEFINITIONS, type WidgetId } from '@/widgets/registry';

type Mode = 'root' | 'pip' | 'widgets' | 'workspaces';

const mode = ref<Mode>('root');
const openKey = ref(0);
const activeIndex = ref(0);
const windows = ref<WindowInfo[]>([]);
const workspaces = ref<WorkspaceRecord[]>([]);
const searchQuery = ref('');
const errorText = ref<string | null>(null);
const creatingWidget = ref(false);
let unlistenShown: UnlistenFn | null = null;

const rootItems = [
  { id: 'pip', label: 'Window PiP', icon: PictureInPicture2 },
  { id: 'widgets', label: 'Widgets', icon: Blocks },
  { id: 'workspaces', label: 'Workspaces', icon: Layers },
  { id: 'toggle-pip', label: 'Toggle PiP', icon: EyeOff },
  { id: 'settings', label: 'KoDesk', icon: Settings },
] as const;

const radius = 128;

function slicePosition(index: number, total: number) {
  const angle = (index / total) * Math.PI * 2 - Math.PI / 2;
  const x = Math.cos(angle) * radius;
  const y = Math.sin(angle) * radius;
  return {
    transform: `translate(${x}px, ${y}px)`,
  };
}

const subTitle = computed(() => {
  if (mode.value === 'pip') return 'Window PiP';
  if (mode.value === 'widgets') return 'Widgets';
  if (mode.value === 'workspaces') return 'Workspaces';
  return '';
});

const itemCount = computed(() => {
  if (mode.value === 'pip') return filteredWindows.value.length;
  if (mode.value === 'widgets') return WIDGET_DEFINITIONS.length;
  if (mode.value === 'workspaces') return workspaces.value.length;
  return 0;
});

const filteredWindows = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return windows.value;
  return windows.value.filter((w) => {
    const label = resolveAppVisual(w.processName).name.toLowerCase();
    return (
      w.title.toLowerCase().includes(q) ||
      w.processName.toLowerCase().includes(q) ||
      label.includes(q)
    );
  });
});

function resolveAppVisual(processName: string): { name: string; icon: Component } {
  const lower = processName.toLowerCase();
  if (lower.includes('opera')) return { name: 'Opera GX', icon: Globe };
  if (lower.includes('chrome')) return { name: 'Chrome', icon: Globe };
  if (lower.includes('msedge')) return { name: 'Edge', icon: Globe };
  if (lower.includes('firefox')) return { name: 'Firefox', icon: Globe };
  if (lower.includes('discord')) return { name: 'Discord', icon: MessageSquare };
  if (lower.includes('antigravity')) return { name: 'Antigravity', icon: Code2 };
  if (lower === 'code.exe' || lower.includes('vscode') || lower.includes('cursor')) {
    return { name: 'VS Code', icon: Code2 };
  }
  if (lower.includes('explorer')) return { name: 'File Explorer', icon: Folder };
  if (lower.includes('notepad')) return { name: 'Notepad', icon: FileText };
  if (lower.includes('riot')) return { name: 'Riot Client', icon: Gamepad2 };
  if (lower.includes('valorant') || lower.includes('steam')) {
    return { name: processName.replace(/\.exe$/i, '').trim() || 'Game', icon: Gamepad2 };
  }
  if (lower.includes('taskmgr')) return { name: 'Task Manager', icon: Cpu };
  if (lower.includes('spotify')) return { name: 'Spotify', icon: Music };
  if (
    lower.includes('windowsterminal') ||
    lower === 'wt.exe' ||
    lower.includes('powershell') ||
    lower === 'cmd.exe' ||
    lower.includes('pwsh')
  ) {
    return { name: 'Terminal', icon: Terminal };
  }
  return { name: processName.replace(/\.exe$/i, '').trim() || 'App', icon: AppWindow };
}

function resolveWidgetIcon(id: WidgetId): Component {
  switch (id) {
    case 'quick-notes':
      return FileText;
    case 'system-monitor':
      return Activity;
    case 'focus-timer':
      return Timer;
    case 'agent-activity':
      return Terminal;
  }
}

function resetState() {
  mode.value = 'root';
  activeIndex.value = 0;
  searchQuery.value = '';
  errorText.value = null;
}

async function backToRoot() {
  searchQuery.value = '';
  errorText.value = null;
  mode.value = 'root';
  if (isTauriRuntime()) {
    try {
      await ipc.setLauncherLayout('radial');
    } catch (err) {
      errorText.value = err instanceof Error ? err.message : String(err);
    }
  }
}

async function dismiss() {
  resetState();
  if (isTauriRuntime()) {
    try {
      await ipc.closeLauncher();
    } catch (err) {
      errorText.value = err instanceof Error ? err.message : String(err);
    }
  }
}

async function refreshWindows() {
  errorText.value = null;
  if (!isTauriRuntime()) return;
  try {
    windows.value = await ipc.listCapturableWindows();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function selectRoot(id: string) {
  errorText.value = null;
  try {
    if (id === 'pip') {
      if (isTauriRuntime()) {
        await ipc.setLauncherLayout('cards');
        windows.value = await ipc.listCapturableWindows();
      }
      mode.value = 'pip';
      return;
    }
    if (id === 'widgets') {
      if (isTauriRuntime()) {
        await ipc.setLauncherLayout('cards');
      }
      mode.value = 'widgets';
      return;
    }
    if (id === 'workspaces') {
      if (isTauriRuntime()) {
        await ipc.setLauncherLayout('cards');
        workspaces.value = await ipc.listWorkspaces();
      }
      mode.value = 'workspaces';
      return;
    }
    if (id === 'toggle-pip') {
      if (isTauriRuntime()) {
        await ipc.toggleAllPipVisibility();
      }
      await dismiss();
      return;
    }
    if (id === 'settings') {
      if (isTauriRuntime()) {
        await ipc.openMainWindow();
      }
      await dismiss();
    }
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function launchPip(w: WindowInfo) {
  errorText.value = null;
  try {
    if (isTauriRuntime()) {
      await ipc.startPip({
        sourceHwnd: w.hwnd,
        processName: w.processName,
        title: w.title,
      });
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

async function quickAddWidget(widgetId: string) {
  if (creatingWidget.value) return;
  const def = WIDGET_DEFINITIONS.find((d) => d.id === widgetId);
  if (!def) return;
  errorText.value = null;
  creatingWidget.value = true;
  try {
    if (isTauriRuntime()) {
      await ipc.createWidgetInstance({
        widgetId: def.id,
        title: def.name,
        width: def.defaultWidth,
        height: def.defaultHeight,
        configJson: JSON.stringify(def.defaultConfig),
      });
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  } finally {
    creatingWidget.value = false;
  }
}

async function pickWorkspace(id: string) {
  errorText.value = null;
  try {
    if (isTauriRuntime()) {
      await ipc.switchWorkspace(id);
    }
    await dismiss();
  } catch (err) {
    errorText.value = err instanceof Error ? err.message : String(err);
  }
}

function onKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    if (mode.value !== 'root') {
      backToRoot();
    } else {
      dismiss();
    }
    return;
  }
  if (mode.value !== 'root') return;
  if (e.key === 'ArrowRight' || e.key === 'ArrowDown' || e.key === 'Tab') {
    e.preventDefault();
    activeIndex.value = (activeIndex.value + 1) % rootItems.length;
  } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
    e.preventDefault();
    activeIndex.value = (activeIndex.value - 1 + rootItems.length) % rootItems.length;
  } else if (e.key === 'Enter') {
    e.preventDefault();
    selectRoot(rootItems[activeIndex.value].id);
  } else if (['1', '2', '3', '4', '5'].includes(e.key)) {
    const idx = Number(e.key) - 1;
    if (rootItems[idx]) selectRoot(rootItems[idx].id);
  }
}

onMounted(async () => {
  document.documentElement.dataset.theme = 'dark';
  window.addEventListener('keydown', onKeyDown);

  if (isTauriRuntime()) {
    try {
      await getCurrentWindow().setIgnoreCursorEvents(false);
    } catch {
      // ignore if window API unavailable
    }
    unlistenShown = await listen('launcher://shown', () => {
      resetState();
      openKey.value += 1;
    });
  }
});

onUnmounted(() => {
  window.removeEventListener('keydown', onKeyDown);
  if (unlistenShown) {
    unlistenShown();
    unlistenShown = null;
  }
});
</script>

<template>
  <div class="launcher-root" @click.self="dismiss">
    <!-- Inline error banner -->
    <div v-if="errorText" role="alert" class="hig-error">
      {{ errorText }}
    </div>

    <Transition name="hig-view" mode="out-in">
      <!-- Radial launcher menu -->
      <div
        v-if="mode === 'root'"
        :key="`root-${openKey}`"
        class="hig-radial-stage"
        @click.self="dismiss"
      >
        <div class="hig-orbital-ring" aria-hidden="true" />

        <button
          type="button"
          class="hig-center-close"
          title="Close (Esc)"
          aria-label="Close launcher"
          @click.stop="dismiss"
        >
          <X :size="16" :stroke-width="1.8" />
        </button>

        <button
          v-for="(item, idx) in rootItems"
          :key="item.id"
          type="button"
          class="hig-radial-node"
          :class="{ 'is-active': activeIndex === idx }"
          :style="slicePosition(idx, rootItems.length)"
          @mouseenter="activeIndex = idx"
          @click.stop="selectRoot(item.id)"
        >
          <component :is="item.icon" :size="18" :stroke-width="1.75" />
          <span class="hig-radial-label">{{ item.label }}</span>
        </button>
      </div>

      <!-- Unified frameless floating cards view (Window PiP / Widgets / Workspaces) -->
      <div
        v-else
        :key="`panel-${mode}`"
        class="hig-cards-stage"
        @click.self="dismiss"
      >
        <!-- Compact floating capsule toolbar -->
        <div class="hig-toolbar" @click.stop>
          <button
            type="button"
            class="hig-tool-btn"
            title="Back (Esc)"
            aria-label="Back to launcher"
            @click="backToRoot"
          >
            <ArrowLeft :size="14" :stroke-width="1.8" />
          </button>

          <div class="hig-toolbar-title">
            <span>{{ subTitle }}</span>
            <span class="hig-count">{{ itemCount }}</span>
          </div>

          <template v-if="mode === 'pip'">
            <span class="hig-divider" aria-hidden="true" />

            <div class="hig-search-wrap">
              <Search :size="12.5" class="hig-search-icon" />
              <input
                v-model="searchQuery"
                type="text"
                placeholder="Search windows"
                class="hig-search-input"
              />
            </div>

            <button
              type="button"
              class="hig-tool-btn"
              title="Refresh"
              aria-label="Refresh windows"
              @click="refreshWindows"
            >
              <RefreshCw :size="13.5" :stroke-width="1.8" />
            </button>
          </template>

          <button
            type="button"
            class="hig-tool-btn"
            title="Close"
            aria-label="Close"
            @click="dismiss"
          >
            <X :size="14" :stroke-width="1.8" />
          </button>
        </div>

        <!-- Centered card cloud directly over desktop (no outer container) -->
        <div class="launcher-scroller hig-scroll-area" @click.self="dismiss">
          <!-- Window PiP Cards -->
          <template v-if="mode === 'pip'">
            <div v-if="!filteredWindows.length" class="hig-empty" @click.stop>
              <Monitor :size="22" :stroke-width="1.6" />
              <span>No matching windows</span>
            </div>

            <div v-else class="hig-card-cloud" @click.self="dismiss">
              <button
                v-for="(w, idx) in filteredWindows"
                :key="w.hwnd"
                type="button"
                class="hig-card-btn"
                :style="{ animationDelay: `${Math.min(idx, 10) * 18}ms` }"
                @click.stop="launchPip(w)"
              >
                <article class="hig-card">
                  <header class="hig-card-header">
                    <div class="hig-icon-tile">
                      <component
                        :is="resolveAppVisual(w.processName).icon"
                        :size="17"
                        :stroke-width="1.75"
                      />
                    </div>
                    <div class="hig-status-group">
                      <span v-if="w.isElevated" class="hig-meta-text hig-meta-danger">Admin</span>
                      <span class="hig-status">
                        <span
                          class="hig-dot"
                          :class="w.isMinimized ? 'is-min' : 'is-live'"
                          aria-hidden="true"
                        />
                        <span>{{ w.isMinimized ? 'Minimized' : 'Live' }}</span>
                      </span>
                    </div>
                  </header>

                  <h3 class="hig-card-title">{{ w.title }}</h3>

                  <footer class="hig-card-footer">
                    <span class="truncate">{{ resolveAppVisual(w.processName).name }}</span>
                    <span v-if="!w.isMinimized" class="hig-card-secondary tabular-nums">
                      {{ w.width }}×{{ w.height }}
                    </span>
                    <span class="hig-card-action">Open</span>
                  </footer>
                </article>
              </button>
            </div>
          </template>

          <!-- Widgets Cards -->
          <template v-else-if="mode === 'widgets'">
            <div class="hig-card-cloud" @click.self="dismiss">
              <button
                v-for="(d, idx) in WIDGET_DEFINITIONS"
                :key="d.id"
                type="button"
                class="hig-card-btn"
                :disabled="creatingWidget"
                :style="{ animationDelay: `${idx * 22}ms` }"
                @click.stop="quickAddWidget(d.id)"
              >
                <article class="hig-card">
                  <header class="hig-card-header">
                    <div class="hig-icon-tile">
                      <component :is="resolveWidgetIcon(d.id)" :size="17" :stroke-width="1.75" />
                    </div>
                    <span class="hig-meta-text">{{ d.category }}</span>
                  </header>

                  <div>
                    <h3 class="hig-card-title">{{ d.name }}</h3>
                    <p class="hig-card-desc">{{ d.description }}</p>
                  </div>

                  <footer class="hig-card-footer">
                    <span class="tabular-nums">{{ d.defaultWidth }}×{{ d.defaultHeight }}</span>
                    <span class="hig-card-action-always">
                      <Plus :size="12" :stroke-width="2.2" />
                      <span>Add</span>
                    </span>
                  </footer>
                </article>
              </button>
            </div>
          </template>

          <!-- Workspaces Cards -->
          <template v-else-if="mode === 'workspaces'">
            <div v-if="!workspaces.length" class="hig-empty" @click.stop>
              <Layers :size="22" :stroke-width="1.6" />
              <span>No workspaces found</span>
            </div>

            <div v-else class="hig-card-cloud" @click.self="dismiss">
              <button
                v-for="(ws, idx) in workspaces"
                :key="ws.id"
                type="button"
                class="hig-card-btn"
                :style="{ animationDelay: `${idx * 22}ms` }"
                @click.stop="pickWorkspace(ws.id)"
              >
                <article class="hig-card" :class="{ 'is-selected': ws.isActive }">
                  <header class="hig-card-header">
                    <div class="hig-icon-tile">
                      <Layers :size="17" :stroke-width="1.75" />
                    </div>
                    <span v-if="ws.isActive" class="hig-status">
                      <span class="hig-dot is-live" aria-hidden="true" />
                      <span>Active</span>
                    </span>
                  </header>

                  <h3 class="hig-card-title">{{ ws.name }}</h3>

                  <footer class="hig-card-footer">
                    <span>{{ ws.isActive ? 'Current workspace' : 'Saved layout' }}</span>
                    <span class="hig-card-action">{{ ws.isActive ? 'Open' : 'Switch' }}</span>
                  </footer>
                </article>
              </button>
            </div>
          </template>
        </div>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
/* Apple HIG flat vibrancy tokens — no gradients, no colored glows */
.launcher-root {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100vw;
  height: 100vh;
  background: transparent;
  font-family: -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', system-ui, sans-serif;
  -webkit-font-smoothing: antialiased;
}

.hig-error {
  position: absolute;
  top: 14px;
  left: 50%;
  z-index: 30;
  max-width: 380px;
  transform: translateX(-50%);
  padding: 6px 12px;
  border-radius: 10px;
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  background: rgba(48, 20, 20, 0.92);
  border: 0.5px solid rgba(255, 69, 58, 0.45);
  color: #ff9f9a;
  backdrop-filter: blur(28px);
}

/* View switch transitions */
.hig-view-enter-active {
  transition: opacity 160ms cubic-bezier(0.22, 1, 0.36, 1),
    transform 160ms cubic-bezier(0.22, 1, 0.36, 1);
}

.hig-view-leave-active {
  transition: opacity 110ms ease, transform 110ms ease;
}

.hig-view-enter-from {
  opacity: 0;
  transform: scale(0.97);
}

.hig-view-leave-to {
  opacity: 0;
  transform: scale(0.98);
}

/* Radial stage */
.hig-radial-stage {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  animation: radialOpen 180ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

@keyframes radialOpen {
  from {
    opacity: 0;
    transform: scale(0.9);
  }
  to {
    opacity: 1;
    transform: scale(1);
  }
}

.hig-orbital-ring {
  pointer-events: none;
  position: absolute;
  width: 256px;
  height: 256px;
  border-radius: 999px;
  background: rgba(28, 28, 30, 0.3);
  border: 0.5px solid rgba(255, 255, 255, 0.14);
  backdrop-filter: blur(28px) saturate(160%);
}

.hig-center-close {
  z-index: 10;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 46px;
  height: 46px;
  border-radius: 999px;
  background: rgba(28, 28, 30, 0.86);
  border: 0.5px solid rgba(255, 255, 255, 0.16);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.18), 0 8px 24px rgba(0, 0, 0, 0.38);
  backdrop-filter: blur(32px) saturate(180%);
  color: #f5f5f7;
  cursor: pointer;
  transition: background-color 140ms ease, transform 140ms ease;
}

.hig-center-close:hover {
  background: rgba(44, 44, 46, 0.92);
}

.hig-center-close:active {
  transform: scale(0.95);
}

.hig-radial-node {
  position: absolute;
  z-index: 10;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  width: 96px;
  height: 74px;
  padding: 0 8px;
  border-radius: 16px;
  background: rgba(28, 28, 30, 0.84);
  border: 0.5px solid rgba(255, 255, 255, 0.14);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.16), 0 10px 26px rgba(0, 0, 0, 0.38);
  backdrop-filter: blur(36px) saturate(180%);
  color: #f5f5f7;
  cursor: pointer;
  transition: background-color 140ms ease, border-color 140ms ease, scale 140ms ease;
}

.hig-radial-node.is-active {
  background: #0a84ff;
  border-color: rgba(255, 255, 255, 0.28);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.32), 0 10px 26px rgba(0, 0, 0, 0.42);
  scale: 1.03;
}

.hig-radial-label {
  white-space: nowrap;
  font-size: 11px;
  font-weight: 500;
  letter-spacing: -0.01em;
}

/* Unified frameless floating cards stage */
.hig-cards-stage {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 18px;
  width: 100%;
  height: 100%;
  padding: 24px;
}

/* Floating capsule toolbar */
.hig-toolbar {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 6px;
  border-radius: 999px;
  background: rgba(28, 28, 30, 0.84);
  border: 0.5px solid rgba(255, 255, 255, 0.14);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.16), 0 12px 32px rgba(0, 0, 0, 0.42);
  backdrop-filter: blur(40px) saturate(180%);
}

.hig-toolbar-title {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 0 8px 0 4px;
  font-size: 13px;
  font-weight: 600;
  letter-spacing: -0.015em;
  color: #f5f5f7;
}

.hig-count {
  font-size: 11.5px;
  font-weight: 500;
  color: rgba(235, 235, 245, 0.55);
  font-variant-numeric: tabular-nums;
}

.hig-divider {
  width: 0.5px;
  height: 16px;
  margin: 0 2px;
  background: rgba(255, 255, 255, 0.14);
}

.hig-tool-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  border-radius: 999px;
  color: rgba(235, 235, 245, 0.72);
  cursor: pointer;
  transition: background-color 130ms ease, color 130ms ease;
}

.hig-tool-btn:hover {
  background: rgba(255, 255, 255, 0.1);
  color: #f5f5f7;
}

.hig-search-wrap {
  position: relative;
  width: 176px;
}

.hig-search-icon {
  pointer-events: none;
  position: absolute;
  top: 50%;
  left: 10px;
  transform: translateY(-50%);
  color: rgba(235, 235, 245, 0.45);
}

.hig-search-input {
  width: 100%;
  padding: 5px 10px 5px 28px;
  border-radius: 999px;
  font-size: 12px;
  color: #f5f5f7;
  background: rgba(255, 255, 255, 0.08);
  border: 0.5px solid rgba(255, 255, 255, 0.1);
  outline: none;
  transition: background-color 130ms ease, border-color 130ms ease;
}

.hig-search-input::placeholder {
  color: rgba(235, 235, 245, 0.42);
}

.hig-search-input:focus {
  background: rgba(255, 255, 255, 0.12);
  border-color: #0a84ff;
}

/* Scrollable centered card cloud */
.hig-scroll-area {
  display: flex;
  justify-content: center;
  width: 100%;
  max-width: 980px;
  max-height: calc(100% - 64px);
  overflow-y: auto;
  padding: 8px 12px 16px;
}

.hig-card-cloud {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 14px;
  width: 100%;
}

.hig-card-btn {
  display: block;
  width: 222px;
  padding: 0;
  border: 0;
  background: transparent;
  text-align: left;
  cursor: pointer;
  border-radius: 16px;
  outline: none;
  animation: cardEnter 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
}

@keyframes cardEnter {
  from {
    opacity: 0;
    transform: translateY(6px) scale(0.985);
  }
  to {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}

.hig-card {
  display: flex;
  flex-direction: column;
  gap: 12px;
  height: 100%;
  min-height: 144px;
  padding: 15px;
  border-radius: 16px;
  background: rgba(28, 28, 30, 0.84);
  border: 0.5px solid rgba(255, 255, 255, 0.14);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.16), 0 12px 32px rgba(0, 0, 0, 0.42);
  backdrop-filter: blur(40px) saturate(180%);
  transition: transform 150ms cubic-bezier(0.22, 1, 0.36, 1), background-color 150ms ease,
    border-color 150ms ease, box-shadow 150ms ease;
}

.hig-card.is-selected {
  border-color: rgba(10, 132, 255, 0.65);
}

.hig-card-btn:hover .hig-card {
  transform: translateY(-2px);
  background: rgba(44, 44, 46, 0.9);
  border-color: rgba(255, 255, 255, 0.26);
  box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.22), 0 16px 38px rgba(0, 0, 0, 0.48);
}

.hig-card-btn:focus-visible .hig-card {
  transform: translateY(-2px);
  border-color: #0a84ff;
  box-shadow: 0 0 0 2px rgba(10, 132, 255, 0.4), 0 16px 38px rgba(0, 0, 0, 0.48);
}

.hig-card-btn:active .hig-card {
  transform: translateY(0) scale(0.99);
}

.hig-card-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.hig-icon-tile {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border-radius: 10px;
  background: rgba(255, 255, 255, 0.08);
  border: 0.5px solid rgba(255, 255, 255, 0.1);
  color: #f5f5f7;
}

.hig-status-group {
  display: flex;
  align-items: center;
  gap: 8px;
}

.hig-status {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  font-weight: 500;
  color: rgba(235, 235, 245, 0.65);
}

.hig-dot {
  width: 6px;
  height: 6px;
  border-radius: 999px;
}

.hig-dot.is-live {
  background: #30d158;
}

.hig-dot.is-min {
  background: #ff9f0a;
}

.hig-meta-text {
  font-size: 11px;
  font-weight: 500;
  color: rgba(235, 235, 245, 0.5);
}

.hig-meta-danger {
  color: #ff6961;
}

.hig-card-title {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  font-size: 13.5px;
  font-weight: 600;
  line-height: 1.32;
  letter-spacing: -0.012em;
  color: #f5f5f7;
}

.hig-card-desc {
  margin-top: 4px;
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
  font-size: 11.5px;
  line-height: 1.38;
  color: rgba(235, 235, 245, 0.58);
}

.hig-card-footer {
  margin-top: auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding-top: 10px;
  font-size: 11px;
  color: rgba(235, 235, 245, 0.56);
  border-top: 0.5px solid rgba(255, 255, 255, 0.08);
}

.hig-card-secondary {
  flex-shrink: 0;
  color: rgba(235, 235, 245, 0.42);
}

.hig-card-action {
  display: none;
  flex-shrink: 0;
  font-weight: 600;
  color: #0a84ff;
}

.hig-card-action-always {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: 3px;
  font-weight: 600;
  color: #0a84ff;
}

.hig-card-btn:hover .hig-card-secondary,
.hig-card-btn:focus-visible .hig-card-secondary {
  display: none;
}

.hig-card-btn:hover .hig-card-action,
.hig-card-btn:focus-visible .hig-card-action {
  display: inline;
}

.hig-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 28px 36px;
  border-radius: 16px;
  font-size: 12.5px;
  font-weight: 500;
  color: rgba(235, 235, 245, 0.6);
  background: rgba(28, 28, 30, 0.84);
  border: 0.5px solid rgba(255, 255, 255, 0.14);
  box-shadow: 0 12px 32px rgba(0, 0, 0, 0.42);
  backdrop-filter: blur(40px) saturate(180%);
}

@media (prefers-reduced-motion: reduce) {
  .hig-radial-stage,
  .hig-card-btn {
    animation: none;
  }
  .hig-view-enter-active,
  .hig-view-leave-active,
  .hig-card,
  .hig-radial-node,
  .hig-center-close {
    transition: none;
  }
}

.launcher-scroller {
  --scrollbar-thumb: rgba(255, 255, 255, 0.24);
  --scrollbar-track: transparent;

  scrollbar-width: thin;
  scrollbar-color: var(--scrollbar-thumb) var(--scrollbar-track);
}

@supports not (scrollbar-color: auto) {
  .launcher-scroller {
    scrollbar-width: auto;
  }

  .launcher-scroller::-webkit-scrollbar {
    width: 8px;
    height: 8px;
  }

  .launcher-scroller::-webkit-scrollbar-thumb {
    background: var(--scrollbar-thumb);
    border-radius: 999px;
  }

  .launcher-scroller::-webkit-scrollbar-track {
    background: var(--scrollbar-track);
  }
}
</style>
