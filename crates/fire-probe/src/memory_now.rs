// SPDX-License-Identifier: Apache-2.0
//! The one reading of system memory (spec F02; spec F10, `AR-F02-1` and D-F10-14).
//!
//! A plan is made against the memory a machine has free at one moment, and an engine is
//! started at another. The figure the plan was made against and the figure the start is
//! checked against must be the same counter, or "available" would have two meanings. So the
//! probe's own reader takes installed and available memory from [`system_memory`], and so does
//! whoever starts an engine; nothing else in the workspace reads them.
//!
//! macOS is the exception, and is said here rather than hidden: the probe reads installed
//! memory there from the system's own command, and states no available memory at all. This
//! function reads **the same key** of the system's key-value interface that the command is
//! asked for — by the call in the system's base library, not by starting the command — so the
//! two installed figures are one figure; and, like the probe, it gives no available one.
//!
//! It does **not** use the portable system-information library on macOS, as it does on
//! Windows: on macOS that library is built on Apple's frameworks, which cannot be linked when
//! Fire is cross-built (spec F02, D-F02-34).

/// What the system says about its memory at this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemMemory {
    /// System memory installed, in bytes. `None`: the system did not say. Never nought.
    pub total_bytes: Option<u64>,
    /// What the system says a new program could take without pushing others out, in bytes.
    /// `None`: the system did not say, which is neither "enough" nor "too little".
    pub available_bytes: Option<u64>,
}

/// Reads installed and available system memory, now.
#[cfg(windows)]
pub fn system_memory() -> SystemMemory {
    let Ok(mut system) = sysinfo::System::new() else {
        return SystemMemory::default();
    };
    system.refresh_memory();
    SystemMemory {
        total_bytes: Some(system.total_memory()).filter(|bytes| *bytes > 0),
        available_bytes: Some(system.available_memory()),
    }
}

/// Reads installed and available system memory, now: the kernel's own table.
#[cfg(target_os = "linux")]
pub fn system_memory() -> SystemMemory {
    let info = crate::os::linux_facts::meminfo(
        &std::fs::read_to_string("/proc/meminfo").unwrap_or_default(),
    );
    SystemMemory {
        total_bytes: info.total_bytes.filter(|bytes| *bytes > 0),
        available_bytes: info.available_bytes,
    }
}

/// Reads installed system memory, now: the key the probe asks the system's command for,
/// read directly. This system states no available memory the probe uses, so none is given.
#[cfg(target_os = "macos")]
pub fn system_memory() -> SystemMemory {
    // Free and inactive pages are what the kernel hands to a new program without pushing anything
    // out — the free pages include the speculative ones (spec F02, §4).
    let page = crate::os::unix::sysctl_bytes("hw.pagesize")
        .and_then(|bytes| {
            crate::os::macos_facts::key_text(crate::os::macos_facts::KeyShape::Number, &bytes)
        })
        .and_then(|text| crate::os::macos_facts::number(&text));
    SystemMemory {
        total_bytes: crate::os::unix::installed_memory(),
        available_bytes: crate::os::unix::free_and_inactive_pages().and_then(|(free, inactive)| {
            crate::os::macos_facts::available_bytes(free, inactive, page?)
        }),
    }
}

/// A system the probe has no reader for: nothing is known.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn system_memory() -> SystemMemory {
    SystemMemory::default()
}

#[cfg(test)]
mod tests {
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_machine_states_both_figures_and_they_make_sense() {
        let now = super::system_memory();
        let total = now.total_bytes.expect("the system states its memory");
        let available = now.available_bytes.expect("the system states what is free");
        assert!(total > 0);
        assert!(available <= total, "{available} of {total}");
    }

    #[test]
    fn the_probes_readers_take_both_figures_from_here_and_nowhere_else() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/os");
        let windows = std::fs::read_to_string(folder.join("windows.rs")).expect("windows.rs");
        assert!(windows.contains("memory_now::system_memory()"));
        assert!(!windows.contains("System::available_memory"));
        assert!(!windows.contains("System::total_memory"));
        let linux = std::fs::read_to_string(folder.join("linux.rs")).expect("linux.rs");
        assert!(linux.contains("memory_now::system_memory()"));
        assert!(!linux.contains("info.available_bytes"));
        assert!(!linux.contains("info.total_bytes"));

        // On macOS the two readings are of one key: the probe asks the system's command for
        // it, and this module reads it directly. Neither can be run from here, so the key is
        // what is compared.
        let macos = std::fs::read_to_string(folder.join("macos.rs")).expect("macos.rs");
        assert!(macos.contains(r#"value(values, "hw.memsize")"#));
        let unix = std::fs::read_to_string(folder.join("unix.rs")).expect("unix.rs");
        assert!(unix.contains(r#"INSTALLED_MEMORY_KEY: &std::ffi::CStr = c"hw.memsize";"#));
    }
}
