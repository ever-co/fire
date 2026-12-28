// SPDX-License-Identifier: Apache-2.0
//! The documents behind the resources (spec F12, D-F12-22).
//!
//! A resource returns the document the matching command prints. So nothing in here defines what
//! a machine, a knowledge-base status or a brain is: each function calls the crate the command
//! calls and returns that crate's answer. The one document that is this crate's own is the
//! status, which describes the server itself.
//!
//! The functions are public so that the command line can print these documents instead of building
//! its own; every one of them reads and none of them writes.

pub mod alerts;
pub mod attachment;
pub mod brain;
pub mod catalog;
pub mod class;
pub mod dashboard;
pub mod kb;
pub mod machine;
pub(crate) mod offers;
pub mod ranking;
pub mod runs;
pub mod services;
pub mod status;
pub mod telemetry;
pub mod writing;

pub use alerts::{Alert, AlertCode, AlertSubject};
pub use brain::{BrainList, BrainRow, Comparison, MinimumTerm};
pub use class::{HardwareClass, ProfileSource};
pub use dashboard::{
    FlagSetting, FolderSetting, Measured, OriginsSetting, ServedCapabilities, ServedCapability,
    Settings, SettingsChange, StoreInventory, StoredFile, UpdateModeSetting,
};
pub use runs::{RunJournal, RunList, without_layout};
pub use services::{
    EndpointExample, EndpointStatus, Engines, NoEngines, ServedModel, ServiceLog, Services, Shell,
};
pub use status::{API_VERSION, FireState, Status};
pub use telemetry::{Benchmarks, Live, Receipts};
pub use writing::{Workload, Workloads};
