use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct DeviceInfo {
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub packets: u64,
    #[serde(default)]
    pub lost: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub kbps: f64,
    #[serde(default)]
    pub pps: f64,
    #[serde(default)]
    pub rms_level: f64,
    #[serde(default)]
    pub peak_level: f64,
    #[serde(default)]
    pub last_seen: f64,
    #[serde(default)]
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DaemonStatus {
    #[serde(default)]
    pub ok: bool,
    #[serde(default = "default_ip")]
    pub ip: String,
    #[serde(default)]
    pub local_ips: Vec<(String, String)>,
    #[serde(default)]
    pub udp_port: u16,
    #[serde(default)]
    pub gui_active: bool,
    #[serde(default)]
    pub should_close: bool,
    #[serde(default = "default_true")]
    pub keep_in_background: bool,
    #[serde(default)]
    pub virtual_mic_ready: bool,
    #[serde(default = "default_dash")]
    pub device_label: String,
    #[serde(default = "default_backend")]
    pub backend_name: String,
    #[serde(default = "default_starting")]
    pub status_message: String,
    #[serde(default)]
    pub monitor_enabled: bool,
    #[serde(default)]
    pub active_devices: usize,
    #[serde(default)]
    pub mic_muted: bool,
    #[serde(default = "default_one")]
    pub mic_gain: f32,
    #[serde(default = "default_one")]
    pub monitor_volume: f32,
    #[serde(default)]
    pub current_rms: f64,
    #[serde(default)]
    pub current_peak: f64,
    #[serde(default)]
    pub total_packets: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
}

fn default_ip() -> String {
    "127.0.0.1".to_string()
}

fn default_true() -> bool {
    true
}

fn default_dash() -> String {
    "-".to_string()
}

fn default_backend() -> String {
    "No inicializado".to_string()
}

fn default_starting() -> String {
    "Iniciando...".to_string()
}

fn default_one() -> f32 {
    1.0
}

impl Default for DaemonStatus {
    fn default() -> Self {
        Self {
            ok: false,
            ip: default_ip(),
            local_ips: Vec::new(),
            udp_port: 5005,
            gui_active: true,
            should_close: false,
            keep_in_background: true,
            virtual_mic_ready: false,
            device_label: default_dash(),
            backend_name: default_backend(),
            status_message: default_starting(),
            monitor_enabled: false,
            active_devices: 0,
            mic_muted: false,
            mic_gain: 1.0,
            monitor_volume: 1.0,
            current_rms: 0.0,
            current_peak: 0.0,
            total_packets: 0,
            total_bytes: 0,
            devices: Vec::new(),
        }
    }
}

/// Persistent keep-alive TCP JSON-lines client matching Python's `IPCClient`.
pub struct IpcClient {
    addr: SocketAddr,
    timeout: Duration,
    reader: Option<BufReader<TcpStream>>,
}

impl IpcClient {
    pub fn new(control_port: u16, timeout: Duration) -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], control_port)),
            timeout,
            reader: None,
        }
    }

    fn disconnect(&mut self) {
        self.reader = None;
    }

    fn ensure_connected(&mut self) -> Result<(), std::io::Error> {
        if self.reader.is_some() {
            return Ok(());
        }
        let stream = TcpStream::connect_timeout(&self.addr, self.timeout)?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(self.timeout));
        self.reader = Some(BufReader::new(stream));
        Ok(())
    }

    pub fn send_raw(&mut self, command: &str) -> Option<String> {
        let payload = format!("{}\n", command.trim());
        for _attempt in 0..2 {
            if self.ensure_connected().is_err() {
                self.disconnect();
                return None;
            }
            if let Some(reader) = self.reader.as_mut() {
                if reader.get_mut().write_all(payload.as_bytes()).is_ok()
                    && reader.get_mut().flush().is_ok()
                {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(n) if n > 0 => return Some(line),
                        _ => {}
                    }
                }
            }
            self.disconnect();
        }
        None
    }

    pub fn fetch_status(&mut self) -> Option<DaemonStatus> {
        let raw = self.send_raw("STATUS")?;
        serde_json::from_str::<DaemonStatus>(&raw).ok()
    }
}

struct CmdQueue {
    ordered: VecDeque<String>,
    coalesced: HashMap<String, String>,
}

struct SharedState {
    status: DaemonStatus,
    last_mutation: Option<Instant>,
}

pub struct IpcBridge {
    control_port: u16,
    shared: Arc<Mutex<SharedState>>,
    version: Arc<AtomicU64>,
    should_close: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    cmd_queue: Arc<(Mutex<CmdQueue>, Condvar)>,
}

impl IpcBridge {
    pub fn start(control_port: u16) -> (Self, DaemonStatus) {
        let mut initial_client = IpcClient::new(control_port, Duration::from_millis(800));
        let initial_status = initial_client.fetch_status().unwrap_or_else(|| DaemonStatus {
            udp_port: control_port.saturating_sub(1),
            ..Default::default()
        });

        let shared = Arc::new(Mutex::new(SharedState {
            status: initial_status.clone(),
            last_mutation: None,
        }));
        let version = Arc::new(AtomicU64::new(1));
        let should_close = Arc::new(AtomicBool::new(initial_status.should_close));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let cmd_queue = Arc::new((
            Mutex::new(CmdQueue {
                ordered: VecDeque::new(),
                coalesced: HashMap::new(),
            }),
            Condvar::new(),
        ));

        // Background status polling worker (persistent TCP keep-alive)
        {
            let shared = Arc::clone(&shared);
            let version = Arc::clone(&version);
            let should_close = Arc::clone(&should_close);
            let stop_flag = Arc::clone(&stop_flag);
            std::thread::Builder::new()
                .name("BindCurseIpcPoll".to_string())
                .spawn(move || {
                    let mut client = initial_client;
                    let mut failures: u32 = 0;

                    while !stop_flag.load(Ordering::Relaxed) {
                        let poll_started = Instant::now();
                        let mut audio_active = false;
                        match client.fetch_status() {
                            Some(mut next) => {
                                failures = 0;
                                if next.should_close {
                                    should_close.store(true, Ordering::SeqCst);
                                    version.fetch_add(1, Ordering::Release);
                                    break;
                                }
                                audio_active = !next.mic_muted
                                    && (next.current_peak > 0.002 || next.current_rms > 0.002);

                                let mut guard = shared.lock().unwrap();
                                // Preserve optimistic user toggles/sliders for 350ms
                                if let Some(last_mut) = guard.last_mutation {
                                    if poll_started
                                        < last_mut + Duration::from_millis(350)
                                    {
                                        next.monitor_enabled = guard.status.monitor_enabled;
                                        next.mic_muted = guard.status.mic_muted;
                                        next.keep_in_background =
                                            guard.status.keep_in_background;
                                        next.mic_gain = guard.status.mic_gain;
                                        next.monitor_volume = guard.status.monitor_volume;
                                        next.ip = guard.status.ip.clone();
                                    }
                                }

                                if guard.status != next {
                                    guard.status = next;
                                    version.fetch_add(1, Ordering::Release);
                                }
                            }
                            None => {
                                failures += 1;
                                if failures > 50 {
                                    should_close.store(true, Ordering::SeqCst);
                                    version.fetch_add(1, Ordering::Release);
                                    break;
                                }
                            }
                        }

                        // Adaptive poll rate: ~30 Hz while voice/audio is active, ~12.5 Hz when silent
                        let (slices, slice_ms) = if audio_active { (2, 16) } else { (4, 20) };
                        for _ in 0..slices {
                            if stop_flag.load(Ordering::Relaxed) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(slice_ms));
                        }
                    }
                })
                .ok();
        }

        // Background command worker (persistent TCP keep-alive + slider coalescing)
        {
            let cmd_queue = Arc::clone(&cmd_queue);
            let stop_flag = Arc::clone(&stop_flag);
            let version = Arc::clone(&version);
            std::thread::Builder::new()
                .name("BindCurseIpcCmd".to_string())
                .spawn(move || {
                    let mut client = IpcClient::new(control_port, Duration::from_millis(1500));
                    let (lock, cvar) = &*cmd_queue;

                    while !stop_flag.load(Ordering::Relaxed) {
                        let cmd_opt = {
                            let mut q = lock.lock().unwrap();
                            while q.ordered.is_empty()
                                && q.coalesced.is_empty()
                                && !stop_flag.load(Ordering::Relaxed)
                            {
                                q = cvar.wait(q).unwrap();
                            }
                            if stop_flag.load(Ordering::Relaxed) {
                                None
                            } else if let Some(cmd) = q.ordered.pop_front() {
                                Some(cmd)
                            } else if let Some(key) = q.coalesced.keys().next().cloned() {
                                q.coalesced.remove(&key)
                            } else {
                                None
                            }
                        };

                        let Some(cmd) = cmd_opt else {
                            break;
                        };
                        let _ = client.send_raw(&cmd);
                        version.fetch_add(1, Ordering::Release);
                    }
                })
                .ok();
        }

        let bridge = Self {
            control_port,
            shared,
            version,
            should_close,
            stop_flag,
            cmd_queue,
        };
        (bridge, initial_status)
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn should_close(&self) -> bool {
        self.should_close.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> DaemonStatus {
        self.shared.lock().unwrap().status.clone()
    }

    pub fn mutate_optimistic(&self, f: impl FnOnce(&mut DaemonStatus)) {
        let mut guard = self.shared.lock().unwrap();
        f(&mut guard.status);
        guard.last_mutation = Some(Instant::now());
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn send_async(&self, command: impl Into<String>) {
        let cmd = command.into();
        let prefix = cmd
            .split('|')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let (lock, cvar) = &*self.cmd_queue;
        let mut q = lock.lock().unwrap();
        if prefix == "SET_GAIN" || prefix == "SET_MONITOR_VOL" {
            q.coalesced.insert(prefix, cmd);
        } else {
            q.ordered.push_back(cmd);
        }
        cvar.notify_one();
    }

    pub fn send_sync_and_stop(&self, command: &str) {
        self.stop();
        let mut client = IpcClient::new(self.control_port, Duration::from_millis(800));
        let _ = client.send_raw(command);
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let (_, cvar) = &*self.cmd_queue;
        cvar.notify_all();
    }
}

impl Drop for IpcBridge {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn format_bytes(num_bytes: u64) -> String {
    let mut val = num_bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if val < 1024.0 {
            return if unit == "B" {
                format!("{:.0} {}", val, unit)
            } else {
                format!("{:.1} {}", val, unit)
            };
        }
        val /= 1024.0;
    }
    format!("{:.1} TB", val)
}
