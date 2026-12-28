// SPDX-License-Identifier: Apache-2.0
//! Command line for the same creator that powers the graphical application.
use clap::{Args, Parser, Subcommand};
use fire_usb::{Destination, MIN, Progress, drives, open_manifest};
use std::{io::Result, path::PathBuf};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Args)]
struct Inputs {
    /// Path to live.json. Its detached signature must be adjacent.
    #[arg(long)]
    manifest: PathBuf,
    /// Directory of signed payloads named by lowercase SHA-256.
    #[arg(long)]
    cache: PathBuf,
    /// One optional model or engine ID. Repeat to add more.
    #[arg(long)]
    extra: Vec<String>,
    /// Never contact a server. Look beside the manifest, then in --cache.
    #[arg(long)]
    offline: bool,
}

#[derive(Subcommand)]
enum Action {
    /// List eligible USB disks. Unmount volumes first.
    Drives,
    /// Show signed release metadata and extras.
    Inspect {
        #[arg(long)]
        manifest: PathBuf,
    },
    /// Create a new sparse disk image. Never replace an existing file.
    Image {
        #[command(flatten)]
        input: Inputs,
        #[arg(long)]
        output: PathBuf,
        #[arg(long,default_value_t=MIN)]
        capacity: u64,
    },
    /// Erase and verify the specified removable device after backing up its contents.
    Write {
        #[command(flatten)]
        input: Inputs,
        #[arg(long)]
        id: String,
        #[arg(long)]
        confirm: String,
        #[arg(long)]
        backup_verified: bool,
    },
}

fn main() -> Result<()> {
    let (opts, destination) = match Cli::parse().command {
        Action::Drives => {
            println!("{}", serde_json::to_string_pretty(&drives()?)?);
            return Ok(());
        }
        Action::Inspect { manifest } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&open_manifest(&manifest)?)?
            );
            return Ok(());
        }
        Action::Image {
            input,
            output,
            capacity,
        } => (
            input,
            Destination::Image {
                path: output,
                capacity,
            },
        ),
        Action::Write {
            input,
            id,
            confirm,
            backup_verified,
        } => (
            input,
            Destination::Usb {
                id,
                confirmation: confirm,
                backup: backup_verified,
            },
        ),
    };
    let mut last = ("", u64::MAX);
    let mut show = |p: Progress| {
        let percent = p.done.saturating_mul(100) / p.total.max(1);
        if last != (p.phase, percent / 10) {
            eprintln!("{}  {}%", p.phase, percent);
            last = (p.phase, percent / 10);
        }
    };
    let result = open_manifest(&opts.manifest)?.create(
        &opts.cache,
        destination,
        &opts.extra,
        opts.offline,
        &mut show,
    )?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
