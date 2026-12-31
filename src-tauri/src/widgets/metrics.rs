use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sysinfo::{Disks, Networks, System};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMetrics {
    pub cpu_percent: f32,
    pub memory_used_gb: f64,
    pub memory_total_gb: f64,
    pub memory_percent: f32,
    pub disk_used_percent: f32,
    pub net_rx_kbps: f64,
    pub net_tx_kbps: f64,
}

pub struct MetricsCollector {
    sys: Mutex<System>,
    networks: Mutex<Networks>,
    disks: Mutex<Disks>,
    last_rx: Mutex<u64>,
    last_tx: Mutex<u64>,
}

impl Default for MetricsCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl MetricsCollector {
    pub fn new() -> Self {
        let mut sys = System::new_all();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let networks = Networks::new_with_refreshed_list();
        let disks = Disks::new_with_refreshed_list();
        let rx: u64 = networks.iter().map(|(_, d)| d.total_received()).sum();
        let tx: u64 = networks.iter().map(|(_, d)| d.total_transmitted()).sum();
        Self {
            sys: Mutex::new(sys),
            networks: Mutex::new(networks),
            disks: Mutex::new(disks),
            last_rx: Mutex::new(rx),
            last_tx: Mutex::new(tx),
        }
    }

    pub fn sample(&self) -> SystemMetrics {
        let mut sys = self.sys.lock().unwrap();
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let cpu_percent = sys.global_cpu_usage();
        let used_bytes = sys.used_memory() as f64;
        let total_bytes = sys.total_memory().max(1) as f64;
        let memory_used_gb = used_bytes / (1024.0 * 1024.0 * 1024.0);
        let memory_total_gb = total_bytes / (1024.0 * 1024.0 * 1024.0);
        let memory_percent = ((used_bytes / total_bytes) * 100.0) as f32;

        let mut disks = self.disks.lock().unwrap();
        disks.refresh(false);
        let (disk_total, disk_avail) = disks.iter().fold((0u64, 0u64), |(t, a), d| {
            (t + d.total_space(), a + d.available_space())
        });
        let disk_used_percent = if disk_total > 0 {
            (((disk_total.saturating_sub(disk_avail)) as f64 / disk_total as f64) * 100.0) as f32
        } else {
            0.0
        };

        let mut networks = self.networks.lock().unwrap();
        networks.refresh(false);
        let rx: u64 = networks.iter().map(|(_, d)| d.total_received()).sum();
        let tx: u64 = networks.iter().map(|(_, d)| d.total_transmitted()).sum();
        let mut last_rx = self.last_rx.lock().unwrap();
        let mut last_tx = self.last_tx.lock().unwrap();
        let delta_rx = rx.saturating_sub(*last_rx);
        let delta_tx = tx.saturating_sub(*last_tx);
        *last_rx = rx;
        *last_tx = tx;

        SystemMetrics {
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            memory_used_gb: (memory_used_gb * 10.0).round() / 10.0,
            memory_total_gb: (memory_total_gb * 10.0).round() / 10.0,
            memory_percent: (memory_percent * 10.0).round() / 10.0,
            disk_used_percent: (disk_used_percent * 10.0).round() / 10.0,
            net_rx_kbps: ((delta_rx as f64 / 1024.0) * 10.0).round() / 10.0,
            net_tx_kbps: ((delta_tx as f64 / 1024.0) * 10.0).round() / 10.0,
        }
    }
}
