<script setup lang="ts">
import { ref, watch } from 'vue';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { AppSettings } from '@/types/kodesk';

const store = useAppStore();
const draft = ref<AppSettings>({ ...store.settings });
const shortcutInput = ref(store.shortcutStatus?.accelerator ?? 'Ctrl+Shift+Space');
const shortcutMessage = ref<string | null>(store.shortcutStatus?.message ?? null);
const shortcutError = ref(false);
const savedNotice = ref(false);

watch(
  () => store.settings,
  (val) => {
    draft.value = { ...val };
  },
  { deep: true },
);

async function save() {
  await store.saveSettings(draft.value);
  savedNotice.value = true;
  setTimeout(() => {
    savedNotice.value = false;
  }, 1800);
}

async function setTheme(theme: AppSettings['theme']) {
  draft.value.theme = theme;
  await save();
}

async function setEngine(engine: AppSettings['defaultPipEngine']) {
  draft.value.defaultPipEngine = engine;
  await save();
}

async function applyShortcut() {
  if (!isTauriRuntime()) return;
  const st = await ipc.updateLauncherShortcut(shortcutInput.value.trim());
  store.shortcutStatus = st;
  shortcutMessage.value = st.message;
  shortcutError.value = !st.registered;
}
</script>

<template>
  <div class="mx-auto max-w-2xl space-y-6">
    <header>
      <h1 class="text-[22px] font-semibold tracking-[-0.02em]">Settings</h1>
      <p class="mt-0.5 text-[12.5px]" style="color: var(--text-secondary)">
        Local-first preferences stored in SQLite on this device.
      </p>
    </header>

    <!-- Appearance -->
    <section>
      <div class="hig-section-title">Appearance</div>
      <div class="hig-group">
        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">Theme</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Choose Light, Dark, or follow Windows system theme.
            </div>
          </div>
          <div class="hig-segmented">
            <button
              v-for="t in (['light', 'dark', 'system'] as const)"
              :key="t"
              :class="{ active: draft.theme === t }"
              @click="setTheme(t)"
            >
              {{ t[0].toUpperCase() + t.slice(1) }}
            </button>
          </div>
        </div>

        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">Reduced Motion</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Minimize animations across the launcher and desktop app.
            </div>
          </div>
          <label class="hig-switch">
            <input v-model="draft.reducedMotion" type="checkbox" @change="save" />
            <span class="hig-switch-track"><span class="hig-switch-thumb" /></span>
          </label>
        </div>
      </div>
    </section>

    <!-- Window & PiP -->
    <section>
      <div class="hig-section-title">Window & PiP</div>
      <div class="hig-group">
        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">PiP Capture Engine</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Auto uses WGC for browsers (live video) and DWM for native apps.
            </div>
          </div>
          <div class="hig-segmented">
            <button
              v-for="e in (['auto', 'wgc', 'dwm'] as const)"
              :key="e"
              :class="{ active: draft.defaultPipEngine === e }"
              @click="setEngine(e)"
            >
              {{ e.toUpperCase() }}
            </button>
          </div>
        </div>

        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">Default PiP Width</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Initial width in pixels when opening a mirrored window.
            </div>
          </div>
          <input
            v-model.number="draft.defaultPipWidth"
            type="number"
            min="200"
            max="1280"
            class="input tabular-nums w-24 text-right"
            @change="save"
          />
        </div>

        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">Close to System Tray</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Keep KoDesk running quietly when closing this window.
            </div>
          </div>
          <label class="hig-switch">
            <input v-model="draft.closeToTray" type="checkbox" @change="save" />
            <span class="hig-switch-track"><span class="hig-switch-thumb" /></span>
          </label>
        </div>

        <div class="hig-row">
          <div>
            <div class="text-[13px] font-medium">Desktop Notifications</div>
            <div class="text-[11.5px]" style="color: var(--text-muted)">
              Notify when Focus Timer finishes or key events arrive.
            </div>
          </div>
          <label class="hig-switch">
            <input v-model="draft.notificationsEnabled" type="checkbox" @change="save" />
            <span class="hig-switch-track"><span class="hig-switch-thumb" /></span>
          </label>
        </div>
      </div>
      <div v-if="savedNotice" class="mt-2 px-1 text-[11.5px] font-medium" style="color: var(--success)">
        Saved
      </div>
    </section>

    <!-- Global Shortcut -->
    <section>
      <div class="hig-section-title">Global Shortcut</div>
      <div class="hig-group p-4 space-y-2.5">
        <div class="flex items-center gap-2">
          <input v-model="shortcutInput" class="input max-w-xs font-mono text-xs" placeholder="Ctrl+Shift+Space" />
          <button class="btn btn-primary" @click="applyShortcut">Apply</button>
        </div>
        <p
          v-if="shortcutMessage"
          class="text-[11.5px]"
          :style="{ color: shortcutError ? 'var(--danger)' : 'var(--text-secondary)' }"
        >
          {{ shortcutMessage }}
        </p>
        <p class="text-[11px]" style="color: var(--text-muted)">
          If Ctrl+Shift+Space conflicts with VS Code or an IME, try Ctrl+Alt+Space or Alt+K.
        </p>
      </div>
    </section>

    <!-- Privacy & About -->
    <section>
      <div class="hig-section-title">Privacy & About</div>
      <div class="hig-group">
        <div class="hig-row text-[12.5px]">
          <span class="font-medium">Version</span>
          <span class="tabular-nums" style="color: var(--text-secondary)">KoDesk 0.1.0</span>
        </div>
        <div class="hig-row text-[12.5px]">
          <span style="color: var(--text-secondary)">
            Local-first. No account required, no telemetry, and captured frames never leave memory.
          </span>
        </div>
      </div>
    </section>
  </div>
</template>
