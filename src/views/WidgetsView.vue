<script setup lang="ts">
import { onMounted } from 'vue';
import { Plus, Eye, EyeOff, Trash2 } from 'lucide-vue-next';
import { useAppStore } from '@/stores/appStore';
import { WIDGET_DEFINITIONS, type WidgetDefinition } from '@/widgets/registry';
import { ipc, isTauriRuntime } from '@/services/ipc';
import type { WidgetInstanceRecord } from '@/types/kodesk';

const store = useAppStore();

onMounted(() => {
  store.refreshWidgets();
});

async function addWidget(def: WidgetDefinition) {
  if (!isTauriRuntime()) return;
  await ipc.createWidgetInstance({
    widgetId: def.id,
    title: def.name,
    width: def.defaultWidth,
    height: def.defaultHeight,
    configJson: JSON.stringify(def.defaultConfig),
  });
  await store.refreshWidgets();
}

async function toggleVisible(inst: WidgetInstanceRecord) {
  await ipc.updateWidgetInstance({ ...inst, visible: !inst.visible });
  await store.refreshWidgets();
}

async function removeWidget(id: string) {
  await ipc.deleteWidgetInstance(id);
  await store.refreshWidgets();
}

async function toggleAll() {
  if (!isTauriRuntime()) return;
  await ipc.toggleAllWidgets();
}
</script>

<template>
  <div class="mx-auto max-w-4xl space-y-6">
    <header class="flex items-start justify-between">
      <div>
        <h1 class="text-xl font-semibold tracking-tight">Widgets</h1>
        <p class="mt-1 text-xs" style="color: var(--text-secondary)">
          Lightweight floating desktop utilities (v0.1 MVP set — 4 focused widgets).
        </p>
      </div>
      <button v-if="store.widgets.length" class="btn" @click="toggleAll">
        <EyeOff :size="14" />
        <span>Toggle All</span>
      </button>
    </header>

    <section class="grid gap-3 sm:grid-cols-2">
      <div v-for="def in WIDGET_DEFINITIONS" :key="def.id" class="card flex flex-col justify-between p-4">
        <div>
          <div class="flex items-center justify-between">
            <h2 class="text-sm font-semibold">{{ def.name }}</h2>
            <span class="badge">{{ def.category }}</span>
          </div>
          <p class="mt-1.5 text-xs" style="color: var(--text-secondary)">{{ def.description }}</p>
        </div>
        <div class="mt-4 flex items-center justify-between">
          <span class="text-[11px]" style="color: var(--text-muted)">
            {{ def.defaultWidth }}×{{ def.defaultHeight }}
          </span>
          <button class="btn btn-primary px-2.5 py-1 text-xs" @click="addWidget(def)">
            <Plus :size="13" />
            <span>Add Widget</span>
          </button>
        </div>
      </div>
    </section>

    <section class="space-y-2.5">
      <h2 class="text-sm font-semibold">Active Instances ({{ store.widgets.length }})</h2>
      <div v-if="!store.widgets.length" class="card p-6 text-center text-xs" style="color: var(--text-muted)">
        No widgets placed yet. Add one above to launch it on your desktop.
      </div>
      <div v-else class="card divide-y" style="border-color: var(--border-subtle)">
        <div
          v-for="inst in store.widgets"
          :key="inst.id"
          class="flex items-center justify-between gap-3 px-4 py-3"
          style="border-color: var(--border-subtle)"
        >
          <div>
            <div class="flex items-center gap-2">
              <span class="text-sm font-medium">{{ inst.title }}</span>
              <span class="badge" :class="inst.visible ? 'badge-success' : ''">
                {{ inst.visible ? 'Visible' : 'Hidden' }}
              </span>
            </div>
            <div class="text-xs" style="color: var(--text-muted)">
              {{ inst.widgetId }} · {{ inst.width }}×{{ inst.height }} · ({{ inst.x }}, {{ inst.y }})
            </div>
          </div>
          <div class="flex items-center gap-1.5">
            <button class="btn px-2 py-1 text-xs" @click="toggleVisible(inst)">
              <component :is="inst.visible ? EyeOff : Eye" :size="13" />
              <span>{{ inst.visible ? 'Hide' : 'Show' }}</span>
            </button>
            <button class="btn btn-danger px-2 py-1 text-xs" @click="removeWidget(inst.id)">
              <Trash2 :size="13" />
            </button>
          </div>
        </div>
      </div>
    </section>
  </div>
</template>
