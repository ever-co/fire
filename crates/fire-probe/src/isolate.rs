// SPDX-License-Identifier: Apache-2.0
//! The Vulkan and Level Zero readers in a child process (spec F02, D-F02-57).
//!
//! Creating a Vulkan instance loads every implicit layer installed on the machine and every
//! driver. A helper thread's deadline covers a hang in one of them; it does not cover a crash,
//! which ends whatever program probed. So a host that can answer a reader's request — `fire` —
//! says so once, and the probe then starts that same executable as a child for each reader, with
//! a deadline, ends it at the deadline, and reads its one JSON document. A host that did not say
//! so reads in its own process, as before: a test binary started with an argument it does not
//! know would run its tests instead.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::gpu::{level_zero, vulkan};

/// The hidden first argument on which a host answers a reader's request.
pub const FLAG: &str = "--fire-probe-reader";

/// The Vulkan loader's documented way to switch every implicit layer off for one process
/// (loader 1.3.234 and newer). Given to the Vulkan child, and to an engine Fire starts on a
/// position it read from that child (spec F10, D-F10-63).
pub const LAYERS_OFF: (&str, &str) = ("VK_LOADER_LAYERS_DISABLE", "~implicit~");

/// Level Zero's own layer switches: its loader enables a layer only when one of these asks, and
/// its child is started without them.
pub const LEVEL_ZERO_LAYERS: [&str; 2] = ["ZE_ENABLE_VALIDATION_LAYER", "ZE_ENABLE_TRACING_LAYER"];

/// The most a child's answer may be, in bytes.
const MOST: u64 = 1 << 20;

/// How often a child is looked at while it is waited for.
const TICK: Duration = Duration::from_millis(5);

/// The executable a reader runs as, once the host enabled it.
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// One of the readers that run in a child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// The Vulkan loader's list.
    Vulkan,
    /// The Level Zero loader's list.
    LevelZero,
}

impl Reader {
    /// The word the request names it by.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::LevelZero => "level-zero",
        }
    }

    fn of(word: &str) -> Option<Self> {
        [Self::Vulkan, Self::LevelZero]
            .into_iter()
            .find(|reader| reader.word() == word)
    }
}

/// What the Vulkan child answers: the reading, and the loader's version it reported
/// (`os.runtimes.vulkan_loader`, D-F02-56).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VulkanAnswer {
    /// The reading, as the reader in this process would have returned it.
    pub reading: vulkan::Reading,
    /// The loader's instance version, packed as the interface packs it.
    pub loader_version: Option<u32>,
}

/// Answers a reader's request and says with which exit code to end, when this process was
/// started for one: the first argument is [`FLAG`]. `None`: it was not, and the host goes on.
///
/// A host calls this first in its `main`, before its own argument parser.
pub fn answer_if_asked() -> Option<u8> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != OsStr::new(FLAG) {
        return None;
    }
    let Some(reader) = args
        .next()
        .as_deref()
        .and_then(OsStr::to_str)
        .and_then(Reader::of)
    else {
        return Some(2);
    };
    let text = match reader {
        Reader::Vulkan => serde_json::to_string(&vulkan_here()),
        Reader::LevelZero => serde_json::to_string(&level_zero_here()),
    };
    let Ok(text) = text else {
        return Some(1);
    };
    let mut out = std::io::stdout().lock();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    Some(u8::from(written.is_err()))
}

/// Marks this executable as one the probe may start for a reader. A host calls it after
/// [`answer_if_asked`].
pub fn enable() {
    if let Ok(program) = std::env::current_exe() {
        let _ = PROGRAM.set(program);
    }
}

/// Whether the readers run in a child.
pub fn enabled() -> bool {
    PROGRAM.get().is_some()
}

/// The Vulkan reading: in a child when the host enabled it, otherwise in this process. `None`:
/// the child did not answer by `deadline`, and was ended.
pub fn vulkan(deadline: Instant) -> Option<vulkan::Reading> {
    let Some(program) = PROGRAM.get() else {
        let answer = vulkan_here();
        remember(answer.loader_version);
        return Some(answer.reading);
    };
    let answer = vulkan_of(&ask(program, Reader::Vulkan, deadline))?;
    remember(answer.loader_version);
    Some(answer.reading)
}

/// The Level Zero reading, as [`vulkan`] reads Vulkan's.
pub fn level_zero(deadline: Instant) -> Option<level_zero::Reading> {
    let Some(program) = PROGRAM.get() else {
        return Some(level_zero_here());
    };
    level_zero_of(&ask(program, Reader::LevelZero, deadline))
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn vulkan_here() -> VulkanAnswer {
    let reading = crate::gpu::ffi::vulkan::read();
    VulkanAnswer {
        reading,
        loader_version: crate::gpu::ffi::vulkan::loader_version(),
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn vulkan_here() -> VulkanAnswer {
    VulkanAnswer {
        reading: vulkan::Reading::Absent,
        loader_version: None,
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn level_zero_here() -> level_zero::Reading {
    crate::gpu::ffi::level_zero::read()
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn level_zero_here() -> level_zero::Reading {
    level_zero::Reading::Absent
}

/// The loader's version a child reported, kept as if this process had read it.
#[cfg(any(target_os = "windows", target_os = "linux"))]
fn remember(version: Option<u32>) {
    if let Some(version) = version {
        crate::gpu::ffi::vulkan::remember_loader_version(version);
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn remember(_: Option<u32>) {}

/// How a child came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It ended well and wrote this.
    Answered(Vec<u8>),
    /// It ended without an answer; how, as the system said.
    Ended(String),
    /// It could not be started; why.
    Unstarted(String),
    /// It did not end by the deadline, and was ended.
    Late,
}

/// The Vulkan answer an outcome comes to. `None`: late.
pub(crate) fn vulkan_of(outcome: &Outcome) -> Option<VulkanAnswer> {
    let failed = |why: String| VulkanAnswer {
        reading: vulkan::Reading::Failed(why),
        loader_version: None,
    };
    Some(match outcome {
        Outcome::Answered(bytes) => serde_json::from_slice(bytes)
            .unwrap_or_else(|_| failed("the reader's answer did not read".to_owned())),
        Outcome::Ended(how) => failed(format!("the reader ended without an answer: {how}")),
        Outcome::Unstarted(why) => failed(format!("the reader could not be started: {why}")),
        Outcome::Late => return None,
    })
}

/// The Level Zero reading an outcome comes to. `None`: late.
pub(crate) fn level_zero_of(outcome: &Outcome) -> Option<level_zero::Reading> {
    Some(match outcome {
        Outcome::Answered(bytes) => serde_json::from_slice(bytes).unwrap_or_else(|_| {
            level_zero::Reading::Failed("the reader's answer did not read".to_owned())
        }),
        Outcome::Ended(how) => {
            level_zero::Reading::Failed(format!("the reader ended without an answer: {how}"))
        }
        Outcome::Unstarted(why) => {
            level_zero::Reading::Failed(format!("the reader could not be started: {why}"))
        }
        Outcome::Late => return None,
    })
}

/// A child being waited for.
pub(crate) trait Running {
    /// `Some` once it has ended: whether it ended well, and how, as the system said.
    fn ended(&mut self) -> Option<(bool, String)>;
    /// Ends it, and waits until the system says it is gone.
    fn end(&mut self);
    /// What it wrote, up to [`MOST`] bytes.
    fn output(&mut self) -> Vec<u8>;
}

/// Waits for `running` until it ends or `deadline` passes, looking every `tick`; ends it at the
/// deadline.
pub(crate) fn wait(running: &mut dyn Running, deadline: Instant, tick: Duration) -> Outcome {
    loop {
        if let Some((well, how)) = running.ended() {
            let output = running.output();
            return if well && !output.is_empty() {
                Outcome::Answered(output)
            } else {
                Outcome::Ended(how)
            };
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            running.end();
            return Outcome::Late;
        }
        std::thread::sleep(tick.min(left));
    }
}

/// The command a reader's child is started with: the reader's word, nothing on standard input,
/// standard error discarded, and the reader's environment.
pub(crate) fn command(program: &Path, reader: Reader) -> Command {
    let mut command = Command::new(program);
    command
        .arg(FLAG)
        .arg(reader.word())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match reader {
        Reader::Vulkan => {
            command.env(LAYERS_OFF.0, LAYERS_OFF.1);
        }
        Reader::LevelZero => {
            for name in LEVEL_ZERO_LAYERS {
                command.env_remove(name);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window of its own, whatever kind of program started it.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// A real child, with a thread that reads what it writes.
struct Child {
    child: std::process::Child,
    reading: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Running for Child {
    fn ended(&mut self) -> Option<(bool, String)> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some((status.success(), status.to_string())),
            Ok(None) => None,
            Err(error) => Some((false, error.kind().to_string())),
        }
    }

    fn end(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn output(&mut self) -> Vec<u8> {
        self.reading
            .take()
            .and_then(|reading| reading.join().ok())
            .unwrap_or_default()
    }
}

/// Starts `program` for `reader` and waits for its answer until `deadline`.
fn ask(program: &Path, reader: Reader, deadline: Instant) -> Outcome {
    let mut child = match command(program, reader).spawn() {
        Ok(child) => child,
        Err(error) => return Outcome::Unstarted(error.kind().to_string()),
    };
    let reading = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.take(MOST).read_to_end(&mut bytes);
            bytes
        })
    });
    let mut running = Child { child, reading };
    wait(&mut running, deadline, TICK)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::VecDeque;

    use fire_types::GpuMemoryHeap;

    use super::*;

    /// A child that ends after a set number of looks, or never, and records whether it was
    /// ended.
    struct Fake {
        looks: VecDeque<Option<(bool, String)>>,
        output: Vec<u8>,
        ended_by_us: bool,
    }

    impl Running for Fake {
        fn ended(&mut self) -> Option<(bool, String)> {
            self.looks.pop_front().flatten()
        }
        fn end(&mut self) {
            self.ended_by_us = true;
        }
        fn output(&mut self) -> Vec<u8> {
            std::mem::take(&mut self.output)
        }
    }

    fn listed() -> VulkanAnswer {
        VulkanAnswer {
            reading: vulkan::Reading::Listed(vec![vulkan::Device {
                name: Some("A card".to_owned()),
                vendor_id: 0x10de,
                device_id: 0x2684,
                device_type: vulkan::DeviceType::Discrete,
                api_version: "1.4.312".to_owned(),
                driver_info: Some("580.1".to_owned()),
                luid: Some([1, 2, 3, 4, 5, 6, 7, 8]),
                uuid: Some([9; 16]),
                pci_address: Some("0000:01:00.0".to_owned()),
                heaps: vec![GpuMemoryHeap {
                    size_bytes: 1 << 34,
                    device_local: true,
                    budget_bytes: Some(1 << 33),
                    usage_bytes: Some(1 << 20),
                }],
            }]),
            loader_version: Some((1 << 22) | (4 << 12) | 0x138),
        }
    }

    #[test]
    fn every_reading_round_trips_through_the_childs_document() {
        for answer in [
            listed(),
            VulkanAnswer {
                reading: vulkan::Reading::Absent,
                loader_version: None,
            },
            VulkanAnswer {
                reading: vulkan::Reading::Failed("creating an instance returned -9".to_owned()),
                loader_version: Some(4_206_592),
            },
        ] {
            let bytes = serde_json::to_vec(&answer).unwrap();
            assert_eq!(vulkan_of(&Outcome::Answered(bytes)), Some(answer));
        }
        for reading in [
            level_zero::Reading::Absent,
            level_zero::Reading::Failed("zeInit returned 1".to_owned()),
            level_zero::Reading::Listed(vec![level_zero::Device {
                device_type: level_zero::DeviceType::Npu,
                vendor_id: 0x8086,
                device_id: 0x7d1d,
                integrated: true,
                name: None,
                core_count: None,
                memory_bytes: Some(1 << 30),
            }]),
        ] {
            let bytes = serde_json::to_vec(&reading).unwrap();
            assert_eq!(level_zero_of(&Outcome::Answered(bytes)), Some(reading));
        }
    }

    #[test]
    fn a_child_that_ends_without_an_answer_is_a_failed_reading_and_the_probe_goes_on() {
        let mut crashed = Fake {
            looks: VecDeque::from([None, Some((false, "exit code: 0xc0000005".to_owned()))]),
            output: Vec::new(),
            ended_by_us: false,
        };
        let outcome = wait(
            &mut crashed,
            Instant::now() + Duration::from_secs(3600),
            Duration::ZERO,
        );
        assert_eq!(outcome, Outcome::Ended("exit code: 0xc0000005".to_owned()));
        assert!(!crashed.ended_by_us);
        let answer = vulkan_of(&outcome).unwrap();
        assert!(
            matches!(&answer.reading, vulkan::Reading::Failed(why) if why.contains("0xc0000005"))
        );
        // The merge reads a failed reading as a call that failed.
        assert_eq!(
            answer.reading.unlisted().0,
            fire_types::facts::UnknownReason::ApiFailed
        );
        // An answer that does not read, and one that ended well with nothing written.
        assert!(matches!(
            vulkan_of(&Outcome::Answered(b"{not json".to_vec()))
                .unwrap()
                .reading,
            vulkan::Reading::Failed(_)
        ));
        let mut silent = Fake {
            looks: VecDeque::from([Some((true, "exit code: 0".to_owned()))]),
            output: Vec::new(),
            ended_by_us: false,
        };
        assert!(matches!(
            wait(
                &mut silent,
                Instant::now() + Duration::from_secs(3600),
                Duration::ZERO
            ),
            Outcome::Ended(_)
        ));
        assert!(matches!(
            level_zero_of(&Outcome::Unstarted("not found".to_owned())),
            Some(level_zero::Reading::Failed(_))
        ));
    }

    #[test]
    fn a_child_that_does_not_answer_by_the_deadline_is_ended_and_is_late() {
        let mut hung = Fake {
            looks: VecDeque::new(),
            output: Vec::new(),
            ended_by_us: false,
        };
        // The deadline has passed: the child is ended at the first look that finds it running.
        let outcome = wait(&mut hung, Instant::now(), Duration::ZERO);
        assert_eq!(outcome, Outcome::Late);
        assert!(hung.ended_by_us);
        assert_eq!(vulkan_of(&outcome), None);
        assert_eq!(level_zero_of(&outcome), None);
    }

    #[test]
    fn an_answer_is_read_when_the_child_ends_well() {
        let bytes = serde_json::to_vec(&listed()).unwrap();
        let mut answering = Fake {
            looks: VecDeque::from([None, None, Some((true, "exit code: 0".to_owned()))]),
            output: bytes.clone(),
            ended_by_us: false,
        };
        let outcome = wait(
            &mut answering,
            Instant::now() + Duration::from_secs(3600),
            Duration::ZERO,
        );
        assert_eq!(outcome, Outcome::Answered(bytes));
        assert_eq!(vulkan_of(&outcome), Some(listed()));
    }

    #[test]
    fn each_child_is_given_its_own_environment() {
        let program = Path::new("fire");
        let vulkan = command(program, Reader::Vulkan);
        let envs: Vec<(&OsStr, Option<&OsStr>)> = vulkan.get_envs().collect();
        assert!(envs.contains(&(OsStr::new(LAYERS_OFF.0), Some(OsStr::new(LAYERS_OFF.1)))));
        let args: Vec<&OsStr> = vulkan.get_args().collect();
        assert_eq!(args, [OsStr::new(FLAG), OsStr::new("vulkan")]);

        let level_zero = command(program, Reader::LevelZero);
        let envs: Vec<(&OsStr, Option<&OsStr>)> = level_zero.get_envs().collect();
        for name in LEVEL_ZERO_LAYERS {
            assert!(
                envs.contains(&(OsStr::new(name), None)),
                "{name} is removed"
            );
        }
        assert!(
            !envs
                .iter()
                .any(|(name, _)| *name == OsStr::new(LAYERS_OFF.0))
        );
        assert_eq!(Reader::of("level-zero"), Some(Reader::LevelZero));
        assert_eq!(Reader::of("metal"), None);
    }

    #[test]
    fn a_host_that_did_not_enable_reads_in_its_own_process() {
        // Test binaries never enable: a child started from one would run its tests.
        assert!(!enabled());
    }
}
