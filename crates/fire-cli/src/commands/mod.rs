// SPDX-License-Identifier: Apache-2.0
//! One module per command. Each returns a report, or a typed error.

pub(crate) mod attach;
pub(crate) mod auth;
mod backend;
pub(crate) mod brain;
pub(crate) mod engines;
pub(crate) mod install;
pub(crate) mod kb;
pub(crate) mod keys;
pub(crate) mod models;
pub(crate) mod open;
pub(crate) mod plan;
pub(crate) mod probe;
pub(crate) mod serve;
pub(crate) mod service;
pub(crate) mod setup;
pub(crate) mod share;
pub(crate) mod state;
pub(crate) mod status;
pub(crate) mod stop;
pub(crate) mod undo;
pub(crate) mod uninstall;
pub(crate) mod untested;
pub(crate) mod update;
pub(crate) mod update_served;
pub(crate) mod version;
