<script setup lang="ts">
import { computed } from 'vue';
import { useRoute, RouterLink } from 'vue-router';
import {
  LayoutDashboard,
  PictureInPicture2,
  Blocks,
  Cpu,
  Layers,
  Settings,
  Pause,
  Play,
  Command,
} from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { ipc, isTauriRuntime } from '@/services/ipc';

const route = useRoute();
const store = useAppStore();

const primaryNav = [
  { path: '/', label: 'Overview', icon: LayoutDashboard },
  { path: '/pip', label: 'Window PiP', icon: PictureInPicture2 },
  { path: '/widgets', label: 'Widgets', icon: Blocks },
  { path: '/integrations', label: 'Integrations', icon: Cpu },
  { path: '/workspaces', label: 'Workspaces', icon: Layers },
];

const activeWorkspaceName = computed(
  () => store.workspaces.find((w) => w.isActive)?.name ?? 'Development',
);

async function openLauncher() {
  if (isTauriRuntime()) {
    await ipc.showLauncher();
  }
}
</script>

<template>
  <div class="flex h-full overflow-hidden">
    <aside
      class="flex w-60 shrink-0 flex-col"
      style="
        background: var(--bg-sidebar);
        border-right: 0.5px solid var(--border-subtle);
        backdrop-filter: blur(20px);
      "
    >
      <!-- App Header -->
      <div class="flex items-center gap-2.5 px-4 pt-5 pb-4">
        <div
          class="flex h-8 w-8 items-center justify-center rounded-[9px]"
          style="
            background: linear-gradient(180deg, var(--accent) 0%, var(--accent-hover) 100%);
            box-shadow: inset 0 0.5px 0 rgba(255, 255, 255, 0.35), 0 2px 6px rgba(10, 132, 255, 0.3);
            color: #fff;
          "
        >
          <PictureInPicture2 :size="16" :stroke-width="2" />
        </div>
        <div class="leading-tight">
          <div class="text-[13.5px] font-semibold tracking-[-0.015em]">KoDesk</div>
          <div class="text-[11px]" style="color: var(--text-muted)">
            {{ activeWorkspaceName }}
          </div>
        </div>
      </div>

      <!-- Navigation -->
      <nav class="flex flex-1 flex-col gap-0.5 px-3">
        <div class="hig-section-title mt-1">Companion</div>
        <RouterLink
          v-for="item in primaryNav"
          :key="item.path"
          :to="item.path"
          class="flex items-center gap-2.5 rounded-[8px] px-2.5 py-[7px] text-[13px] font-medium transition-colors"
          :style="
            route.path === item.path
              ? { background: 'var(--bg-active)', color: 'var(--accent)' }
              : { color: 'var(--text-primary)' }
          "
        >
          <component :is="item.icon" :size="15.5" :stroke-width="1.85" />
          <span>{{ item.label }}</span>
        </RouterLink>

        <div class="hig-section-title mt-4">System</div>
        <RouterLink
          to="/settings"
          class="flex items-center gap-2.5 rounded-[8px] px-2.5 py-[7px] text-[13px] font-medium transition-colors"
          :style="
            route.path === '/settings'
              ? { background: 'var(--bg-active)', color: 'var(--accent)' }
              : { color: 'var(--text-primary)' }
          "
        >
          <Settings :size="15.5" :stroke-width="1.85" />
          <span>Settings</span>
        </RouterLink>
      </nav>

      <!-- Footer Actions -->
      <div class="flex flex-col gap-1.5 p-3" style="border-top: 0.5px solid var(--border-subtle)">
        <button class="btn w-full justify-between text-[12px]" @click="openLauncher">
          <span class="flex items-center gap-1.5">
            <Command :size="13" />
            <span>Launcher</span>
          </span>
          <span class="kbd">{{ store.shortcutStatus?.accelerator ?? 'Ctrl+Shift+Space' }}</span>
        </button>
        <button class="btn w-full justify-start text-[12px]" @click="store.togglePaused()">
          <component :is="store.paused ? Play : Pause" :size="13" />
          <span>{{ store.paused ? 'Resume Background' : 'Pause Background' }}</span>
        </button>
      </div>
    </aside>

    <main class="flex-1 overflow-y-auto px-8 py-7">
      <div
        v-if="store.errorMessage"
        class="mb-5 rounded-[10px] border px-3.5 py-2.5 text-xs"
        style="border-color: rgba(255, 69, 58, 0.3); color: var(--danger); background: rgba(255, 69, 58, 0.08)"
      >
        {{ store.errorMessage }}
      </div>
      <slot />
    </main>
  </div>
</template>
