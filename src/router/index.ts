import { createRouter, createWebHashHistory } from 'vue-router';
import OverviewView from '@/views/OverviewView.vue';
import WindowPiPView from '@/views/WindowPiPView.vue';
import WidgetsView from '@/views/WidgetsView.vue';
import IntegrationsView from '@/views/IntegrationsView.vue';
import WorkspacesView from '@/views/WorkspacesView.vue';
import SettingsView from '@/views/SettingsView.vue';

export const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    { path: '/', name: 'overview', component: OverviewView },
    { path: '/pip', name: 'pip', component: WindowPiPView },
    { path: '/widgets', name: 'widgets', component: WidgetsView },
    { path: '/integrations', name: 'integrations', component: IntegrationsView },
    { path: '/workspaces', name: 'workspaces', component: WorkspacesView },
    { path: '/settings', name: 'settings', component: SettingsView },
  ],
});
