use crate::models::GpuSnapshot;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use windows::core::PCSTR;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

const NVML_SUCCESS: c_int = 0;
const NVML_TEMPERATURE_GPU: c_uint = 0;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

type FnNvmlInit = unsafe extern "C" fn() -> c_int;
type FnNvmlShutdown = unsafe extern "C" fn() -> c_int;
type FnGetHandle = unsafe extern "C" fn(c_uint, *mut *mut c_void) -> c_int;
type FnGetName = unsafe extern "C" fn(*mut c_void, *mut c_char, c_uint) -> c_int;
type FnGetUtil = unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> c_int;
type FnGetMem = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> c_int;
type FnGetTemp = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint) -> c_int;
type FnGetPower = unsafe extern "C" fn(*mut c_void, *mut c_uint) -> c_int;

struct NvmlLib {
    hmod: HMODULE,
    shutdown: FnNvmlShutdown,
    get_util: FnGetUtil,
    get_mem: FnGetMem,
    get_temp: FnGetTemp,
    get_power: Option<FnGetPower>,
    get_power_limit: Option<FnGetPower>,
    dev: *mut c_void,
    name: String,
}

unsafe impl Send for NvmlLib {}

impl NvmlLib {
    fn open() -> Option<Self> {
        unsafe {
            let candidates: [&[u8]; 2] = [
                b"nvml.dll\0",
                b"C:\\Windows\\System32\\nvml.dll\0",
            ];
            let mut hmod = HMODULE::default();
            for c in candidates {
                if let Ok(h) = LoadLibraryA(PCSTR(c.as_ptr())) {
                    if !h.is_invalid() {
                        hmod = h;
                        break;
                    }
                }
            }
            if hmod.is_invalid() {
                return None;
            }

            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    match GetProcAddress(hmod, PCSTR($name.as_ptr())) {
                        Some(p) => Some(std::mem::transmute::<_, $ty>(p)),
                        None => None,
                    }
                }};
            }

            let init = sym!(b"nvmlInit_v2\0", FnNvmlInit)
                .or_else(|| sym!(b"nvmlInit\0", FnNvmlInit))?;
            let shutdown = sym!(b"nvmlShutdown\0", FnNvmlShutdown)?;
            let get_handle = sym!(b"nvmlDeviceGetHandleByIndex_v2\0", FnGetHandle)
                .or_else(|| sym!(b"nvmlDeviceGetHandleByIndex\0", FnGetHandle))?;
            let get_name = sym!(b"nvmlDeviceGetName\0", FnGetName)?;
            let get_util = sym!(b"nvmlDeviceGetUtilizationRates\0", FnGetUtil)?;
            let get_mem = sym!(b"nvmlDeviceGetMemoryInfo\0", FnGetMem)?;
            let get_temp = sym!(b"nvmlDeviceGetTemperature\0", FnGetTemp)?;
            let get_power = sym!(b"nvmlDeviceGetPowerUsage\0", FnGetPower);
            let get_power_limit = sym!(b"nvmlDeviceGetEnforcedPowerLimit\0", FnGetPower)
                .or_else(|| sym!(b"nvmlDeviceGetPowerManagementLimit\0", FnGetPower));

            if init() != NVML_SUCCESS {
                let _ = FreeLibrary(hmod);
                return None;
            }

            let mut dev: *mut c_void = std::ptr::null_mut();
            if get_handle(0, &mut dev) != NVML_SUCCESS || dev.is_null() {
                let _ = shutdown();
                let _ = FreeLibrary(hmod);
                return None;
            }

            let mut buf = [0u8; 96];
            let name = if get_name(dev, buf.as_mut_ptr() as *mut c_char, buf.len() as c_uint)
                == NVML_SUCCESS
            {
                let raw = CStr::from_ptr(buf.as_ptr() as *const c_char)
                    .to_string_lossy()
                    .trim()
                    .to_string();
                shorten_gpu_name(&raw)
            } else {
                "NVIDIA GPU".to_string()
            };

            Some(Self {
                hmod,
                shutdown,
                get_util,
                get_mem,
                get_temp,
                get_power,
                get_power_limit,
                dev,
                name,
            })
        }
    }

    fn read_snapshot(&self) -> GpuSnapshot {
        unsafe {
            let mut util = NvmlUtilization::default();
            let _ = (self.get_util)(self.dev, &mut util);

            let mut mem = NvmlMemory::default();
            let _ = (self.get_mem)(self.dev, &mut mem);

            let mut temp = 0u32;
            let _ = (self.get_temp)(self.dev, NVML_TEMPERATURE_GPU, &mut temp);

            let mut power_mw = 0u32;
            if let Some(f) = self.get_power {
                let _ = f(self.dev, &mut power_mw);
            }
            let mut limit_mw = 0u32;
            if let Some(f) = self.get_power_limit {
                let _ = f(self.dev, &mut limit_mw);
            }

            GpuSnapshot {
                available: mem.total > 0,
                name: self.name.clone(),
                gpu_util: util.gpu.min(100),
                mem_used_mb: mem.used / (1024 * 1024),
                mem_total_mb: mem.total / (1024 * 1024),
                temp_c: temp,
                power_w: power_mw as f32 / 1000.0,
                power_limit_w: limit_mw as f32 / 1000.0,
            }
        }
    }
}

impl Drop for NvmlLib {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
            let _ = FreeLibrary(self.hmod);
        }
    }
}

fn shorten_gpu_name(raw: &str) -> String {
    let s = raw
        .trim_start_matches("NVIDIA ")
        .trim_start_matches("GeForce ")
        .trim();
    if s.is_empty() {
        "GPU".to_string()
    } else {
        s.chars().take(20).collect()
    }
}

pub struct GpuMonitor {
    stop: Arc<AtomicBool>,
}

impl GpuMonitor {
    pub fn start<F>(on_update: F) -> (Self, GpuSnapshot)
    where
        F: Fn(GpuSnapshot) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let Some(nvml) = NvmlLib::open() else {
            return (Self { stop }, GpuSnapshot::default());
        };
        let initial = nvml.read_snapshot();
        let stop_bg = stop.clone();

        thread::spawn(move || {
            let mut last_sig = format!(
                "{}:{}:{}:{}",
                initial.gpu_util,
                initial.mem_used_mb / 64,
                initial.temp_c,
                initial.power_w.round() as i32
            );
            while !stop_bg.load(Ordering::Relaxed) {
                for _ in 0..8 {
                    if stop_bg.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
                let snap = nvml.read_snapshot();
                let sig = format!(
                    "{}:{}:{}:{}",
                    snap.gpu_util,
                    snap.mem_used_mb / 64,
                    snap.temp_c,
                    snap.power_w.round() as i32
                );
                if sig != last_sig {
                    last_sig = sig;
                    on_update(snap);
                }
            }
        });

        (Self { stop }, initial)
    }
}

impl Drop for GpuMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nvml_live_read() {
        let nvml = NvmlLib::open().expect("nvml.dll should open on NVIDIA RTX machine");
        let snap = nvml.read_snapshot();
        println!(
            "GPU={} util={}% mem={}/{}MB temp={}C power={:.1}W/{:.0}W",
            snap.name,
            snap.gpu_util,
            snap.mem_used_mb,
            snap.mem_total_mb,
            snap.temp_c,
            snap.power_w,
            snap.power_limit_w
        );
        assert!(snap.available);
        assert!(snap.mem_total_mb > 4000);
    }
}
