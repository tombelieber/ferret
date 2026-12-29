use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuSummary {
    pub device_utilization_percent: Option<f64>,
    pub renderer_utilization_percent: Option<f64>,
    pub tiler_utilization_percent: Option<f64>,
    pub in_use_memory_bytes: Option<u64>,
    pub allocated_memory_bytes: Option<u64>,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GpuSnapshot {
    pub summary: Option<GpuSummary>,
    pub per_pid_ns: HashMap<u32, u64>,
}

/// Parses an IOKit `IOUserClientCreator` string such as `"pid 607, WindowServer"`.
pub fn parse_user_client_pid(creator: &str) -> Option<u32> {
    let rest = creator.trim().strip_prefix("pid ")?;
    let digits = rest.split(',').next()?.trim();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
}

/// Tracks per-process cumulative GPU nanoseconds across samples, keyed by
/// `(pid, start_time_seconds)` so PID reuse cannot produce bogus spikes.
#[derive(Debug, Default)]
pub struct GpuTracker {
    previous_ns: HashMap<(u32, u64), u64>,
    last_captured: Option<Instant>,
    latest_summary: Option<GpuSummary>,
}

impl GpuTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the initial GPU counter baseline without emitting deltas.
    pub fn seed(&mut self, snapshot: GpuSnapshot, processes: &[(u32, u64)], now: Instant) {
        self.previous_ns = current_baselines(&snapshot.per_pid_ns, processes);
        self.last_captured = Some(now);
        self.latest_summary = snapshot.summary;
    }

    /// Computes per-process GPU active-time percentages since the previous sample.
    ///
    /// Percentages are `(delta_gpu_ns / elapsed_wall_ns) * 100.0` clamped to
    /// `0.0..=100.0` (overlapping `IOAccelerator` queues can otherwise sum >100%).
    /// Counter rollbacks or PID-reuse transitions fail closed by omitting a value.
    pub fn update(
        &mut self,
        snapshot: GpuSnapshot,
        processes: &[(u32, u64)],
        now: Instant,
    ) -> (Option<GpuSummary>, HashMap<(u32, u64), f64>) {
        let mut percentages = HashMap::new();
        if let Some(previous_at) = self.last_captured {
            let elapsed_ns = now.saturating_duration_since(previous_at).as_nanos() as f64;
            if elapsed_ns > 0.0 {
                for &(pid, start_time) in processes {
                    let key = (pid, start_time);
                    let Some(&current_ns) = snapshot.per_pid_ns.get(&pid) else {
                        continue;
                    };
                    let Some(&previous_ns) = self.previous_ns.get(&key) else {
                        continue;
                    };
                    if current_ns < previous_ns {
                        continue;
                    }
                    let delta_ns = current_ns - previous_ns;
                    let raw_percent = (delta_ns as f64 / elapsed_ns) * 100.0;
                    if raw_percent.is_finite() && raw_percent >= 0.0 {
                        percentages.insert(key, raw_percent.min(100.0));
                    }
                }
            }
        }
        self.previous_ns = current_baselines(&snapshot.per_pid_ns, processes);
        self.last_captured = Some(now);
        self.latest_summary = snapshot.summary;
        (snapshot.summary, percentages)
    }

    pub fn latest_summary(&self) -> Option<GpuSummary> {
        self.latest_summary
    }
}

fn current_baselines(
    per_pid_ns: &HashMap<u32, u64>,
    processes: &[(u32, u64)],
) -> HashMap<(u32, u64), u64> {
    let mut baselines = HashMap::new();
    for &(pid, start_time) in processes {
        if let Some(&accumulated_ns) = per_pid_ns.get(&pid) {
            baselines.insert((pid, start_time), accumulated_ns);
        }
    }
    baselines
}

#[cfg(target_os = "macos")]
pub fn collect_snapshot() -> GpuSnapshot {
    macos::collect_snapshot()
}

#[cfg(not(target_os = "macos"))]
pub fn collect_snapshot() -> GpuSnapshot {
    GpuSnapshot::default()
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{GpuSnapshot, GpuSummary, parse_user_client_pid};
    use std::collections::HashMap;
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;

    type IoObjectT = u32;
    type IoIteratorT = u32;
    type IoRegistryEntryT = u32;
    type KernReturnT = i32;
    type MachPortT = u32;
    type CfTypeId = usize;
    type CfIndex = isize;
    type CfNumberType = isize;
    type CfStringEncoding = u32;

    const K_IO_MAIN_PORT_DEFAULT: MachPortT = 0;
    const KERN_SUCCESS: KernReturnT = 0;
    const K_CF_NUMBER_SINT64_TYPE: CfNumberType = 4;
    const K_CF_NUMBER_FLOAT64_TYPE: CfNumberType = 6;
    const K_CF_STRING_ENCODING_UTF8: CfStringEncoding = 0x0800_0100;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingServices(
            main_port: MachPortT,
            matching: *mut c_void,
            existing: *mut IoIteratorT,
        ) -> KernReturnT;
        fn IOIteratorNext(iterator: IoIteratorT) -> IoObjectT;
        fn IOObjectRelease(object: IoObjectT) -> KernReturnT;
        fn IORegistryEntryCreateCFProperties(
            entry: IoRegistryEntryT,
            properties: *mut *mut c_void,
            allocator: *const c_void,
            options: u32,
        ) -> KernReturnT;
        fn IORegistryEntryGetChildIterator(
            entry: IoRegistryEntryT,
            plane: *const c_char,
            iterator: *mut IoIteratorT,
        ) -> KernReturnT;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFGetTypeID(cf: *const c_void) -> CfTypeId;
        fn CFDictionaryGetTypeID() -> CfTypeId;
        fn CFArrayGetTypeID() -> CfTypeId;
        fn CFNumberGetTypeID() -> CfTypeId;
        fn CFStringGetTypeID() -> CfTypeId;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFArrayGetCount(the_array: *const c_void) -> CfIndex;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: CfIndex) -> *const c_void;
        fn CFNumberGetValue(
            number: *const c_void,
            the_type: CfNumberType,
            value_ptr: *mut c_void,
        ) -> u8;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: CfStringEncoding,
        ) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: CfIndex,
            encoding: CfStringEncoding,
        ) -> u8;
    }

    struct IoObject(IoObjectT);

    impl Drop for IoObject {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` is an owned IOKit object handle returned by
                // `IOServiceGetMatchingServices`, `IORegistryEntryGetChildIterator`,
                // or `IOIteratorNext`.
                unsafe {
                    let _ = IOObjectRelease(self.0);
                }
            }
        }
    }

    struct CfRef(*const c_void);

    impl CfRef {
        fn from_c_str(value: &CStr) -> Option<Self> {
            // SAFETY: `value` is a valid NUL-terminated C string.
            let ptr = unsafe {
                CFStringCreateWithCString(ptr::null(), value.as_ptr(), K_CF_STRING_ENCODING_UTF8)
            };
            (!ptr.is_null()).then_some(Self(ptr))
        }
    }

    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation object created by
                // a Create/Copy rule function.
                unsafe {
                    CFRelease(self.0);
                }
            }
        }
    }

    fn dict_get(dict: *const c_void, key: &CfRef) -> *const c_void {
        if dict.is_null() || key.0.is_null() {
            return ptr::null();
        }
        // SAFETY: callers validate that `dict` is a CFDictionary and `key` is a CFString.
        unsafe { CFDictionaryGetValue(dict, key.0) }
    }

    fn is_type(ptr: *const c_void, expected: CfTypeId) -> bool {
        if ptr.is_null() {
            return false;
        }
        // SAFETY: `ptr` is non-null and borrowed from a live CoreFoundation container.
        unsafe { CFGetTypeID(ptr) == expected }
    }

    fn cf_number_as_f64(ptr: *const c_void) -> Option<f64> {
        // SAFETY: `CFNumberGetTypeID` has no preconditions.
        if !is_type(ptr, unsafe { CFNumberGetTypeID() }) {
            return None;
        }
        let mut int_value: i64 = 0;
        // SAFETY: `ptr` is verified to be a CFNumber and `int_value` is properly aligned.
        if unsafe {
            CFNumberGetValue(
                ptr,
                K_CF_NUMBER_SINT64_TYPE,
                (&mut int_value as *mut i64).cast::<c_void>(),
            )
        } != 0
        {
            return (int_value >= 0).then_some(int_value as f64);
        }
        let mut float_value: f64 = 0.0;
        // SAFETY: `ptr` is verified to be a CFNumber and `float_value` is properly aligned.
        if unsafe {
            CFNumberGetValue(
                ptr,
                K_CF_NUMBER_FLOAT64_TYPE,
                (&mut float_value as *mut f64).cast::<c_void>(),
            )
        } != 0
            && float_value.is_finite()
            && float_value >= 0.0
        {
            return Some(float_value);
        }
        None
    }

    fn cf_number_as_u64(ptr: *const c_void) -> Option<u64> {
        // SAFETY: `CFNumberGetTypeID` has no preconditions.
        if !is_type(ptr, unsafe { CFNumberGetTypeID() }) {
            return None;
        }
        let mut int_value: i64 = 0;
        // SAFETY: `ptr` is verified to be a CFNumber and `int_value` is properly aligned.
        if unsafe {
            CFNumberGetValue(
                ptr,
                K_CF_NUMBER_SINT64_TYPE,
                (&mut int_value as *mut i64).cast::<c_void>(),
            )
        } != 0
        {
            return u64::try_from(int_value).ok();
        }
        None
    }

    fn cf_string_to_rust(ptr: *const c_void) -> Option<String> {
        // SAFETY: `CFStringGetTypeID` has no preconditions.
        if !is_type(ptr, unsafe { CFStringGetTypeID() }) {
            return None;
        }
        let mut buffer = [0 as c_char; 256];
        // SAFETY: `ptr` is verified to be a CFString and `buffer` is valid for 256 bytes.
        let ok = unsafe {
            CFStringGetCString(
                ptr,
                buffer.as_mut_ptr(),
                buffer.len() as CfIndex,
                K_CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        // SAFETY: `CFStringGetCString` writes a NUL-terminated string on success.
        let c_str = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        Some(c_str.to_string_lossy().into_owned())
    }

    fn max_opt(current: Option<f64>, next: Option<f64>) -> Option<f64> {
        match (current, next) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    fn sum_opt(current: Option<u64>, next: Option<u64>) -> Option<u64> {
        match (current, next) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    struct Keys {
        perf_stats: CfRef,
        device_util: CfRef,
        renderer_util: CfRef,
        tiler_util: CfRef,
        in_use_mem: CfRef,
        alloc_mem: CfRef,
        creator: CfRef,
        app_usage: CfRef,
        accumulated_gpu_time: CfRef,
    }

    impl Keys {
        fn new() -> Option<Self> {
            Some(Self {
                perf_stats: CfRef::from_c_str(c"PerformanceStatistics")?,
                device_util: CfRef::from_c_str(c"Device Utilization %")?,
                renderer_util: CfRef::from_c_str(c"Renderer Utilization %")?,
                tiler_util: CfRef::from_c_str(c"Tiler Utilization %")?,
                in_use_mem: CfRef::from_c_str(c"In use system memory")?,
                alloc_mem: CfRef::from_c_str(c"Alloc system memory")?,
                creator: CfRef::from_c_str(c"IOUserClientCreator")?,
                app_usage: CfRef::from_c_str(c"AppUsage")?,
                accumulated_gpu_time: CfRef::from_c_str(c"accumulatedGPUTime")?,
            })
        }
    }

    pub(super) fn collect_snapshot() -> GpuSnapshot {
        let Some(keys) = Keys::new() else {
            return GpuSnapshot::default();
        };

        // SAFETY: `c"IOAccelerator"` is a valid NUL-terminated class name.
        // Ownership of `matching` transfers unconditionally to `IOServiceGetMatchingServices`.
        let matching = unsafe { IOServiceMatching(c"IOAccelerator".as_ptr()) };
        if matching.is_null() {
            return GpuSnapshot::default();
        }
        let mut iter_handle: IoIteratorT = 0;
        // SAFETY: `matching` is valid and non-null; its single reference is consumed by this call.
        let status = unsafe {
            IOServiceGetMatchingServices(K_IO_MAIN_PORT_DEFAULT, matching, &mut iter_handle)
        };
        if status != KERN_SUCCESS || iter_handle == 0 {
            return GpuSnapshot::default();
        }
        let iterator = IoObject(iter_handle);

        // SAFETY: CFTypeID getters have no preconditions.
        let dict_type_id = unsafe { CFDictionaryGetTypeID() };
        // SAFETY: CFTypeID getters have no preconditions.
        let array_type_id = unsafe { CFArrayGetTypeID() };

        let mut summary: Option<GpuSummary> = None;
        let mut per_pid_ns: HashMap<u32, u64> = HashMap::new();

        loop {
            // SAFETY: `iterator.0` is a valid live IOIterator.
            let service_handle = unsafe { IOIteratorNext(iterator.0) };
            if service_handle == 0 {
                break;
            }
            let service = IoObject(service_handle);

            let mut props_ptr: *mut c_void = ptr::null_mut();
            // SAFETY: `service.0` is a valid IORegistryEntry; on success `props_ptr` is owned.
            if unsafe {
                IORegistryEntryCreateCFProperties(service.0, &mut props_ptr, ptr::null(), 0)
            } == KERN_SUCCESS
                && !props_ptr.is_null()
            {
                let _props = CfRef(props_ptr.cast_const());
                if is_type(props_ptr.cast_const(), dict_type_id) {
                    let perf = dict_get(props_ptr.cast_const(), &keys.perf_stats);
                    if is_type(perf, dict_type_id) {
                        let device = cf_number_as_f64(dict_get(perf, &keys.device_util));
                        let renderer = cf_number_as_f64(dict_get(perf, &keys.renderer_util));
                        let tiler = cf_number_as_f64(dict_get(perf, &keys.tiler_util));
                        let in_use = cf_number_as_u64(dict_get(perf, &keys.in_use_mem));
                        let alloc = cf_number_as_u64(dict_get(perf, &keys.alloc_mem));

                        if device.is_some()
                            || renderer.is_some()
                            || tiler.is_some()
                            || in_use.is_some()
                            || alloc.is_some()
                        {
                            summary = Some(match summary {
                                Some(existing) => GpuSummary {
                                    device_utilization_percent: max_opt(
                                        existing.device_utilization_percent,
                                        device,
                                    ),
                                    renderer_utilization_percent: max_opt(
                                        existing.renderer_utilization_percent,
                                        renderer,
                                    ),
                                    tiler_utilization_percent: max_opt(
                                        existing.tiler_utilization_percent,
                                        tiler,
                                    ),
                                    in_use_memory_bytes: sum_opt(
                                        existing.in_use_memory_bytes,
                                        in_use,
                                    ),
                                    allocated_memory_bytes: sum_opt(
                                        existing.allocated_memory_bytes,
                                        alloc,
                                    ),
                                    source: "IOKit IOAccelerator",
                                },
                                None => GpuSummary {
                                    device_utilization_percent: device,
                                    renderer_utilization_percent: renderer,
                                    tiler_utilization_percent: tiler,
                                    in_use_memory_bytes: in_use,
                                    allocated_memory_bytes: alloc,
                                    source: "IOKit IOAccelerator",
                                },
                            });
                        }
                    }
                }
            }

            let mut child_iter_handle: IoIteratorT = 0;
            // SAFETY: `service.0` is a valid IORegistryEntry and `c"IOService"` is NUL-terminated.
            if unsafe {
                IORegistryEntryGetChildIterator(
                    service.0,
                    c"IOService".as_ptr(),
                    &mut child_iter_handle,
                )
            } == KERN_SUCCESS
                && child_iter_handle != 0
            {
                let child_iterator = IoObject(child_iter_handle);
                loop {
                    // SAFETY: `child_iterator.0` is a valid live IOIterator.
                    let child_handle = unsafe { IOIteratorNext(child_iterator.0) };
                    if child_handle == 0 {
                        break;
                    }
                    let child = IoObject(child_handle);
                    let mut child_props_ptr: *mut c_void = ptr::null_mut();
                    // SAFETY: `child.0` is a valid IORegistryEntry; on success `child_props_ptr` is owned.
                    if unsafe {
                        IORegistryEntryCreateCFProperties(
                            child.0,
                            &mut child_props_ptr,
                            ptr::null(),
                            0,
                        )
                    } != KERN_SUCCESS
                        || child_props_ptr.is_null()
                    {
                        continue;
                    }
                    let _child_props = CfRef(child_props_ptr.cast_const());
                    if !is_type(child_props_ptr.cast_const(), dict_type_id) {
                        continue;
                    }
                    let Some(creator) =
                        cf_string_to_rust(dict_get(child_props_ptr.cast_const(), &keys.creator))
                    else {
                        continue;
                    };
                    let Some(pid) = parse_user_client_pid(&creator) else {
                        continue;
                    };
                    let app_usage = dict_get(child_props_ptr.cast_const(), &keys.app_usage);
                    if !is_type(app_usage, array_type_id) {
                        continue;
                    }
                    // SAFETY: `app_usage` is verified to be a CFArray.
                    let count = unsafe { CFArrayGetCount(app_usage) };
                    let mut total_ns: u64 = 0;
                    for index in 0..count {
                        // SAFETY: `index` is within `0..count` for this immutable CFArray.
                        let entry = unsafe { CFArrayGetValueAtIndex(app_usage, index) };
                        if !is_type(entry, dict_type_id) {
                            continue;
                        }
                        if let Some(ns) =
                            cf_number_as_u64(dict_get(entry, &keys.accumulated_gpu_time))
                        {
                            total_ns = total_ns.saturating_add(ns);
                        }
                    }
                    if total_ns > 0 {
                        let slot = per_pid_ns.entry(pid).or_insert(0);
                        *slot = slot.saturating_add(total_ns);
                    }
                }
            }
        }

        GpuSnapshot {
            summary,
            per_pid_ns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parses_valid_user_client_creators_and_rejects_malformed_values() {
        assert_eq!(parse_user_client_pid("pid 607, WindowServer"), Some(607));
        assert_eq!(
            parse_user_client_pid("  pid 72923, Google Chrome He "),
            Some(72923)
        );
        assert_eq!(parse_user_client_pid("pid 42"), Some(42));
        assert_eq!(parse_user_client_pid("WindowServer"), None);
        assert_eq!(parse_user_client_pid("pid -1, bad"), None);
        assert_eq!(parse_user_client_pid("pid abc, bad"), None);
        assert_eq!(parse_user_client_pid("pid , bad"), None);
    }

    #[test]
    fn computes_deltas_resets_on_pid_reuse_and_fails_closed_on_rollback() {
        let mut tracker = GpuTracker::new();
        let t0 = Instant::now();
        let procs_t0 = vec![(100, 1000), (200, 2000)];
        tracker.seed(
            GpuSnapshot {
                summary: None,
                per_pid_ns: HashMap::from([(100, 1_000_000_000), (200, 5_000_000_000)]),
            },
            &procs_t0,
            t0,
        );

        // 1 second elapsed: PID 100 gained 500ms (= 50%), PID 200 rolled back (= omitted).
        let t1 = t0 + Duration::from_secs(1);
        let (_, deltas) = tracker.update(
            GpuSnapshot {
                summary: Some(GpuSummary {
                    device_utilization_percent: Some(50.0),
                    renderer_utilization_percent: Some(42.0),
                    tiler_utilization_percent: Some(8.0),
                    in_use_memory_bytes: Some(1_024),
                    allocated_memory_bytes: Some(2_048),
                    source: "test",
                }),
                per_pid_ns: HashMap::from([(100, 1_500_000_000), (200, 4_000_000_000)]),
            },
            &procs_t0,
            t1,
        );
        assert!((deltas[&(100, 1000)] - 50.0).abs() < 1e-6);
        assert!(!deltas.contains_key(&(200, 2000)));
        assert_eq!(
            tracker
                .latest_summary()
                .and_then(|s| s.device_utilization_percent),
            Some(50.0)
        );

        // PID 100 reused with a new start time must emit no bogus delta.
        let t2 = t1 + Duration::from_secs(1);
        let (_, reuse_deltas) = tracker.update(
            GpuSnapshot {
                summary: None,
                per_pid_ns: HashMap::from([(100, 9_999_999_999)]),
            },
            &[(100, 9999)],
            t2,
        );
        assert!(!reuse_deltas.contains_key(&(100, 9999)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn collects_iokit_accelerator_snapshot_on_macos() {
        let snapshot = collect_snapshot();
        assert!(
            snapshot.summary.is_some(),
            "expected IOAccelerator PerformanceStatistics on macOS"
        );
    }
}
