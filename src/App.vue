<script setup lang="ts">
import { onMounted } from 'vue';
import { listen } from '@tauri-apps/api/event';
import MainLayout from '@/layouts/MainLayout.vue';
import { useAppStore } from '@/stores/appStore';
import { isTauriRuntime } from '@/services/ipc';
import type { PipSessionInfo } from '@/types/kodesk';

const store = useAppStore();

onMounted(async () => {
  await store.init();
  await store.refreshWindows();
  if (isTauriRuntime()) {
    await listen<PipSessionInfo[]>('pip://updated', (event) => {
      store.pipSessions = event.payload;
    });
  }
});
</script>

<template>
  <MainLayout>
    <router-view />
  </MainLayout>
</template>
