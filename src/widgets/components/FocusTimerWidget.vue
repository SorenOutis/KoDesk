<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue';
import { Play, Pause, RotateCcw } from 'lucide-vue-next';

const props = defineProps<{ initialMinutes?: number }>();

const presetMinutes = ref(props.initialMinutes ?? 25);
const remainingSec = ref(presetMinutes.value * 60);
const running = ref(false);
let interval: ReturnType<typeof setInterval> | null = null;

const formatted = computed(() => {
  const m = Math.floor(remainingSec.value / 60);
  const s = remainingSec.value % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
});

function setPreset(mins: number) {
  pause();
  presetMinutes.value = mins;
  remainingSec.value = mins * 60;
}

function start() {
  if (running.value) return;
  if (remainingSec.value <= 0) remainingSec.value = presetMinutes.value * 60;
  running.value = true;
  interval = setInterval(() => {
    if (remainingSec.value > 0) {
      remainingSec.value -= 1;
    } else {
      pause();
    }
  }, 1000);
}

function pause() {
  running.value = false;
  if (interval) {
    clearInterval(interval);
    interval = null;
  }
}

function reset() {
  pause();
  remainingSec.value = presetMinutes.value * 60;
}

onUnmounted(pause);
</script>

<template>
  <div class="flex h-full flex-col items-center justify-center gap-3 p-3">
    <div class="font-mono text-3xl font-semibold tracking-tight">{{ formatted }}</div>
    <div class="flex gap-1">
      <button
        v-for="m in [5, 25, 50]"
        :key="m"
        class="btn px-2 py-0.5 text-[11px]"
        :class="presetMinutes === m ? 'btn-primary' : ''"
        @click="setPreset(m)"
      >
        {{ m }}m
      </button>
    </div>
    <div class="flex gap-1.5">
      <button class="btn btn-primary px-3 py-1 text-xs" @click="running ? pause() : start()">
        <component :is="running ? Pause : Play" :size="12" />
        <span>{{ running ? 'Pause' : 'Start' }}</span>
      </button>
      <button class="btn px-2 py-1 text-xs" title="Reset" @click="reset">
        <RotateCcw :size="12" />
      </button>
    </div>
  </div>
</template>
