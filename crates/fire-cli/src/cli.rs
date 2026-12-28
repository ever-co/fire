// SPDX-License-Identifier: Apache-2.0
//! The command tree and the global flags (spec F15, D-F15-1 and D-F15-2).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use fire_types::{Channel, InstallScope, Intent};

/// Ever Fire: make this machine run AI inference the best possible way.
///
/// In development. This build describes the machine, syncs the signed knowledge base, plans a
/// setup and carries it out once you approve it, undoes it, serves the local API, the model
/// endpoint and Fire's page, and installs, updates and uninstalls itself.
///
/// It comes as is, without any warranty, and you use it at your own risk.
#[derive(Debug, Parser)]
#[command(
    name = "fire",
    disable_version_flag = true,
    disable_help_subcommand = true,
    arg_required_else_help = true,
    // Made from the exit codes themselves, so that a code added is listed (spec F15, D-F15-4).
    after_help = crate::exit::ExitCode::help()
)]
pub(crate) struct Cli {
    /// Require the machine's stand-in for this invocation (D-F17-73).
    #[cfg(debug_assertions)]
    #[arg(long, hide = true)]
    pub(crate) require_test_machine: bool,

    /// Print the version, commit, target and build profile, then exit.
    #[arg(short = 'V', long)]
    pub(crate) version: bool,

    #[command(flatten)]
    pub(crate) global: GlobalArgs,

    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

/// Flags every command accepts, before or after the command.
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Args)]
pub(crate) struct GlobalArgs {
    /// Use this folder as the state root [env: FIRE_STATE_DIR].
    #[arg(long, global = true, value_name = "DIR")]
    pub(crate) state_dir: Option<PathBuf>,

    /// Install scope [env: FIRE_SCOPE] [default: the scope of the state root, otherwise user].
    #[arg(long, global = true, value_enum, value_name = "SCOPE")]
    pub(crate) scope: Option<ScopeArg>,

    /// Print exactly one JSON document on standard output, for success and for failure.
    #[arg(long, global = true)]
    pub(crate) json: bool,
}

/// The `--scope` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ScopeArg {
    /// For the signed-in user, without administrator rights.
    User,
    /// For the whole machine, as a service account.
    System,
}

/// The `--channel` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ChannelArg {
    /// Built from `main`.
    Stable,
    /// Built from `stage`.
    Beta,
    /// Built from `develop`.
    Edge,
}

impl From<ChannelArg> for Channel {
    fn from(channel: ChannelArg) -> Self {
        match channel {
            ChannelArg::Stable => Self::Stable,
            ChannelArg::Beta => Self::Beta,
            ChannelArg::Edge => Self::Edge,
        }
    }
}

/// What `fire update` does for Fire itself and not for a person (spec F17, D-F17-39); absent
/// from the help.
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum UpdateInternal {
    /// The preflight a staged release is run with before anything is replaced.
    #[command(hide = true)]
    Preflight {
        /// The version, commit and target the release lists.
        #[arg(long, num_args = 3, value_names = ["VERSION", "COMMIT", "TARGET"])]
        expect: Vec<String>,
    },
    /// The watchdog of a probation: the previous release, outside the service (D-F17-41).
    #[command(hide = true)]
    Watch {
        /// The sequence on probation.
        #[arg(long, value_name = "SEQUENCE")]
        sequence: u64,
    },
}

/// The `--method` values of `fire install` (spec F17, D-F17-29).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum InstallMethodArg {
    /// The one-line installers, or the installer inside a package.
    Script,
    /// A desktop bundle.
    Desktop,
}

impl From<InstallMethodArg> for fire_types::InstallMethod {
    fn from(method: InstallMethodArg) -> Self {
        match method {
            InstallMethodArg::Script => Self::Script,
            InstallMethodArg::Desktop => Self::Desktop,
        }
    }
}

/// The `fire service` commands (spec F17, D-F17-35).
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Copy, Subcommand)]
pub(crate) enum ServiceCommand {
    /// Register the service to start at sign-in (with --scope system: at boot), and start it.
    Install {
        /// Register only; do not start it now.
        #[arg(long)]
        no_start: bool,
    },
    /// Stop the service and remove its registration.
    Uninstall,
    /// Start the service, and wait until its server answers.
    Start,
    /// Stop the service.
    Stop,
    /// Stop the service, then start it.
    Restart,
    /// Whether the service is registered and runs.
    Status,
}

impl From<&ServiceCommand> for crate::commands::service::Act {
    fn from(command: &ServiceCommand) -> Self {
        match command {
            ServiceCommand::Install { no_start } => Self::Install {
                no_start: *no_start,
            },
            ServiceCommand::Uninstall => Self::Uninstall,
            ServiceCommand::Start => Self::Start,
            ServiceCommand::Stop => Self::Stop,
            ServiceCommand::Restart => Self::Restart,
            ServiceCommand::Status => Self::Status,
        }
    }
}

/// The `fire keys` commands (spec F15, D-F15-16).
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum KeysCommand {
    /// Make a key. Its text is printed once, here, and is kept nowhere.
    Create {
        /// A name to tell this key from the others.
        #[arg(value_name = "NAME")]
        name: String,
    },
    /// List the keys, revoked ones included. Never their text.
    List,
    /// Revoke a key by its id. It stops opening the model endpoint at once.
    Revoke {
        /// The key's id, as `fire keys list` prints it.
        #[arg(value_name = "KEY_ID")]
        key_id: String,
    },
}

/// `fire share` (spec F18, D-F18-16): what is shared, the switch, the exact next payload, the
/// sender and the receipts.
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum ShareCommand {
    /// Say whether sharing is on, what it shares, and how many rows are queued.
    Status,
    /// Turn sharing on: what is measured from now on is shared. Prints what is shared first.
    On,
    /// Turn sharing off: nothing more is sent, and what is queued is never sent.
    Off,
    /// Print exactly what the next send would post, byte for byte, and what it would not.
    Preview,
    /// Send what is queued now, and keep a receipt of every byte.
    Send,
    /// List what was sent, newest first.
    Receipts {
        /// Delete the receipts. What was sent stays sent, and nothing is sent twice.
        #[arg(long)]
        clear: bool,
    },
}

/// `fire attach` (spec F19, D-F19-10): attach, change, rotate.
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown, clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Args)]
pub(crate) struct AttachArgs {
    /// The controller's name, shown to the person (1 to 64 characters). With --change: a new
    /// name.
    #[arg(long, value_name = "NAME")]
    pub(crate) name: Option<String>,
    /// A label of the controller's own, key=value; repeatable. Labels are not a place for
    /// secrets. With --change: the labels given replace them all.
    #[arg(long = "label", value_name = "KEY=VALUE")]
    pub(crate) label: Vec<String>,
    /// Risky steps: asked for, or approved without a click when a review would show them.
    #[arg(long, value_enum, value_name = "ask|auto")]
    pub(crate) risky_steps: Option<RiskyArg>,
    /// Restarts: asked for, made by Fire, or made by the controller in its own window.
    #[arg(long, value_enum, value_name = "ask|self|delegate")]
    pub(crate) reboot: Option<PolicyRebootArg>,
    /// Who applies a release of Fire: the person's setting, or the controller only.
    #[arg(long, value_enum, value_name = "self|managed")]
    pub(crate) updates: Option<UpdatesArg>,
    /// The licences accepted for the operator: none, or a comma list of plain, non-commercial,
    /// revenue-capped and territorial.
    #[arg(long, value_name = "LIST")]
    pub(crate) accept_licences: Option<String>,
    /// Share anonymous results while attached.
    #[arg(long, value_enum, value_name = "on|off")]
    pub(crate) share_results: Option<OnOff>,
    /// Let the controller read the metrics and the telemetry feed [default: on].
    #[arg(long, value_enum, value_name = "on|off")]
    pub(crate) telemetry_to_controller: Option<OnOff>,
    /// An address of a private network the model endpoint also answers on, over TLS, to a key:
    /// ADDRESS or ADDRESS:PORT ([ADDRESS]:PORT for IPv6).
    #[arg(long, value_name = "ADDRESS[:PORT]")]
    pub(crate) listen_extra: Option<String>,
    /// A host name the extra address also answers to; repeatable, at most 8.
    #[arg(long = "listen-extra-hostname", value_name = "NAME")]
    pub(crate) listen_extra_hostname: Vec<String>,
    /// Attach from an attachment request document, the form a controller writes.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["name", "label", "risky_steps", "reboot", "updates", "accept_licences", "share_results", "telemetry_to_controller", "listen_extra", "listen_extra_hostname", "change", "rotate_token"])]
    pub(crate) request: Option<PathBuf>,
    /// Write the controller token into this new file, its owner's alone, instead of printing
    /// it. A file that exists is refused and nothing is changed.
    #[arg(long, value_name = "FILE")]
    pub(crate) controller_token_out: Option<PathBuf>,
    /// Act as the controller, with the token in this file [default: as the state root's owner].
    #[arg(long, value_name = "FILE")]
    pub(crate) controller_token_file: Option<PathBuf>,
    /// Change the attachment: the flags given replace what they name.
    #[arg(long, conflicts_with = "rotate_token")]
    pub(crate) change: bool,
    /// With --change: give a part of the policy back to the person's setting; repeatable.
    #[arg(long, value_enum, value_name = "PART", requires = "change")]
    pub(crate) unset: Vec<PolicyPart>,
    /// With --change: close the extra address.
    #[arg(long, requires = "change", conflicts_with = "listen_extra")]
    pub(crate) no_listen_extra: bool,
    /// Rotate the controller token: the old one ends at once.
    #[arg(long, conflicts_with_all = ["name", "label", "risky_steps", "reboot", "updates", "accept_licences", "share_results", "telemetry_to_controller", "listen_extra", "listen_extra_hostname"])]
    pub(crate) rotate_token: bool,
    /// Attach without asking: whoever runs this agrees.
    #[arg(long)]
    pub(crate) yes: bool,
    /// Ask nothing on a terminal, even when one is attached. Attaching needs --yes with it.
    #[arg(long)]
    pub(crate) headless: bool,
}

/// `fire attachment` (spec F19, D-F19-10).
#[derive(Debug, Clone, Copy, Subcommand)]
pub(crate) enum AttachmentCommand {
    /// The attachment and the policy in force, each part with where it comes from.
    Show,
    /// Every attach, change, rotation and detach, oldest first.
    Log,
}

/// `on` or `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum OnOff {
    /// On.
    On,
    /// Off.
    Off,
}

impl OnOff {
    pub(crate) const fn on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// The `--risky-steps` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum RiskyArg {
    /// Asked for each time.
    Ask,
    /// Approved without a click when a review would show them.
    Auto,
}

impl From<RiskyArg> for fire_types::RiskySteps {
    fn from(arg: RiskyArg) -> Self {
        match arg {
            RiskyArg::Ask => Self::Ask,
            RiskyArg::Auto => Self::Auto,
        }
    }
}

/// The policy's `--reboot` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum PolicyRebootArg {
    /// Asked for.
    Ask,
    /// Fire restarts the machine itself.
    #[value(name = "self")]
    Immediate,
    /// The controller restarts the machine.
    Delegate,
}

impl From<PolicyRebootArg> for fire_types::RebootPolicy {
    fn from(arg: PolicyRebootArg) -> Self {
        match arg {
            PolicyRebootArg::Ask => Self::Ask,
            PolicyRebootArg::Immediate => Self::Immediate,
            PolicyRebootArg::Delegate => Self::Delegate,
        }
    }
}

/// The `--updates` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum UpdatesArg {
    /// The person's own setting.
    #[value(name = "self")]
    Person,
    /// Only the controller applies a release.
    Managed,
}

impl From<UpdatesArg> for fire_types::attachment::UpdatesPolicy {
    fn from(arg: UpdatesArg) -> Self {
        match arg {
            UpdatesArg::Person => Self::Person,
            UpdatesArg::Managed => Self::Managed,
        }
    }
}

/// A part of the controller's policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum PolicyPart {
    /// Risky steps.
    RiskySteps,
    /// Restarts.
    Reboot,
    /// Updates.
    Updates,
    /// Licences.
    Licences,
    /// Sharing.
    ShareResults,
}

/// `fire engines` (spec F15, D-F15-55).
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum EnginesCommand {
    /// Check every file of each registered engine against the record its unpack, or the build
    /// of its environment, wrote: by size and digest, the whole folder. Reads only; changes
    /// nothing.
    Verify {
        /// One instance, by its id, instead of every one.
        #[arg(value_name = "SERVICE_ID")]
        service_id: Option<String>,
    },
}

/// `fire models` (spec F15, D-F15-51).
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum ModelsCommand {
    /// Load a model that is set up, through the server that serves it, as a request for it
    /// would: subject to the memory the plan may use.
    Load {
        /// The model's id, as fire status prints it.
        #[arg(value_name = "MODEL")]
        model: String,
        /// Wait until it is ready, or its load was refused or failed.
        #[arg(long)]
        wait: bool,
        /// How long --wait waits, in seconds.
        #[arg(long, value_name = "SECONDS", default_value_t = 600)]
        timeout: u64,
    },
    /// Unload a model, through the server that serves it. A model kept loaded stays unloaded
    /// until it is loaded again or the server starts again.
    Unload {
        /// The model's id, as fire status prints it.
        #[arg(value_name = "MODEL")]
        model: String,
        /// Wait until its memory is given back.
        #[arg(long)]
        wait: bool,
        /// How long --wait waits, in seconds.
        #[arg(long, value_name = "SECONDS", default_value_t = 600)]
        timeout: u64,
    },
}

/// The flags of `fire setup` (spec F15, D-F15-14).
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
// Each flag is one of the command line's; together they are no state machine.
#[allow(clippy::doc_markdown, clippy::struct_excessive_bools)]
#[derive(Debug, Args)]
pub(crate) struct SetupArgs {
    /// What matters most, from speed at one end to capability at the other. Needed to make a
    /// plan; not needed to carry an interrupted setup on.
    #[arg(long, value_enum, value_name = "INTENT")]
    pub(crate) intent: Option<IntentArg>,
    /// Pick this model instead of the one Fire would choose: `<slot>=<name>` for a slot, a
    /// plain `<name>` for the text slot; once per slot (repeat the flag). A model's id, or a hub
    /// repository as owner/name (owner/name:<label> for one build).
    #[arg(long, value_name = "[SLOT=]MODEL")]
    pub(crate) model: Vec<String>,
    /// What the model will be used for, by the name the knowledge base gives it (chat, coding,
    /// agent) [default: the knowledge base's default workload]. Kept by a setup that is
    /// carried on.
    #[arg(long, value_name = "WORKLOAD")]
    pub(crate) workload: Option<String>,
    /// Plan on this device instead of the knowledge base's best one, by the id `fire probe`
    /// gives it (a card's `gpu:…`, or `cpu` for the processor). Kept by a setup that is
    /// carried on.
    #[arg(long, value_name = "DEVICE")]
    pub(crate) device: Option<String>,
    /// The slots to plan, by the knowledge base's words (text, embeddings, rerank, stt, tts,
    /// image, video, realtime), separated by commas, each once [default: text]. Not needed to
    /// carry an interrupted setup on, which keeps its own.
    #[arg(long, value_name = "SLOT,...", value_delimiter = ',')]
    pub(crate) slots: Vec<String>,
    /// Plan with this kind of brain instead of the chosen one. `none` needs nothing else.
    #[arg(long, value_enum, value_name = "KIND")]
    pub(crate) brain: Option<BrainKindArg>,
    /// Plan for a machine profile `fire probe` wrote instead of probing this machine. The plan
    /// is shown and nothing is carried out, unless the synced release is one trusted for
    /// development.
    #[arg(long, value_name = "FILE")]
    pub(crate) profile: Option<PathBuf>,
    /// Skip the quick measurements, as `fire plan --fast` does.
    #[arg(long, conflicts_with = "profile")]
    pub(crate) fast: bool,
    /// Approve the plan without being asked. Fire comes without any warranty: read the plan
    /// (`fire plan`) first.
    #[arg(long)]
    pub(crate) yes: bool,
    /// Ask nothing on a terminal, even when one is attached: what would have been asked is the
    /// policy in force's to decide, or the run stops with the code it has without a terminal.
    /// Grants nothing.
    #[arg(long)]
    pub(crate) headless: bool,
    /// Give one consent the plan needs; repeat it for each. One the plan does not need is
    /// refused.
    #[arg(long, value_name = "FLAG")]
    pub(crate) consent: Vec<String>,
    /// Start a new run although an interrupted setup exists. What that one made is found in
    /// place.
    #[arg(long)]
    pub(crate) new: bool,
    /// A key that names this request, 16 to 64 characters of A-Z a-z 0-9 _ -: the run made with
    /// it is carried on, or its outcome printed, instead of starting another; the same key with
    /// another request exits 47. The key of `POST /fire/v1/runs` too.
    #[arg(long, value_name = "KEY", conflicts_with_all = ["resume", "new"])]
    pub(crate) idempotency_key: Option<String>,
    /// Write the run's events to standard output, one JSON document per line, instead of
    /// text.
    #[arg(long, value_enum, value_name = "FORMAT")]
    pub(crate) events: Option<EventsArg>,
    /// Take every artifact from this folder instead of from its host. Accepted only when the
    /// synced release is one trusted for development.
    #[arg(long, value_name = "DIR")]
    pub(crate) artifact_source: Option<PathBuf>,
    /// Hold every download to this many bytes a second. Accepted only when the synced release
    /// is one trusted for development: it is there so that a download can be watched, and
    /// stopped, while it is in hand.
    #[arg(long, value_name = "BYTES_PER_SECOND", value_parser = clap::value_parser!(u64).range(1..))]
    pub(crate) download_rate: Option<u64>,
    /// The highest class an action may have: S2 (the default) changes only what is yours, S3
    /// also what needs an administrator — the system still asks, once per action — and S4 also
    /// a restart.
    #[arg(long, value_enum, value_name = "CLASS")]
    pub(crate) max_class: Option<ClassArg>,
    /// What happens when the run has to wait for the computer to restart: ask (with a
    /// terminal), later (without one: Fire never restarts it and the run carries on after it),
    /// now (asks for the restart; needs `--max-class S4`), or delegate (a controller restarts
    /// it; Fire's service or the controller carries the run on, and nothing is set in a
    /// profile). The default follows the policy in force.
    #[arg(long, value_enum, value_name = "WHEN")]
    pub(crate) reboot: Option<RebootArg>,
    /// Carry on exactly this run: one that was interrupted or waits for a restart. What a
    /// resume hook runs.
    #[arg(
        long,
        value_name = "RUN",
        conflicts_with_all = ["new", "intent", "model", "workload", "device"]
    )]
    pub(crate) resume: Option<String>,
    /// Stand in for the operating system with the files of this folder: the helper's own
    /// checks over a system kept there, the boot and the resume hooks. Accepted only when the
    /// synced release is one trusted for development.
    #[arg(long, value_name = "DIR")]
    pub(crate) os_standin: Option<PathBuf>,
    /// Also list the models nobody here has run that were named on this machine, after every
    /// curated one. It chooses none of them: only naming one with --model does.
    #[arg(long)]
    pub(crate) untested: bool,
    /// Switch on, for this run only, licence classes that are off by default, by the
    /// release's words, separated by commas (non-commercial, research-only): each states what
    /// this use is. It adds to an operator's policy and never takes away.
    #[arg(long, value_name = "CLASS,...", value_delimiter = ',')]
    pub(crate) licence_use: Vec<String>,
}

/// What `fire kb sync --candidates` fetches (spec F03, D-F03-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum CandidatesArg {
    /// The candidates whose builds are single files: `--candidates` alone.
    Files,
    /// Those and the candidates that are folders.
    Folders,
}

impl From<CandidatesArg> for fire_kb::candidates::Kinds {
    fn from(arg: CandidatesArg) -> Self {
        match arg {
            CandidatesArg::Files => Self::Files,
            CandidatesArg::Folders => Self::FilesAndFolders,
        }
    }
}

/// The `--max-class` values (spec F15, D-F15-28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ClassArg {
    /// Changes Fire makes as you, in what is yours. The default.
    #[value(name = "S2")]
    S2,
    /// Also changes for every user of the computer, which need an administrator.
    #[value(name = "S3")]
    S3,
    /// Also a restart of the computer.
    #[value(name = "S4")]
    S4,
}

impl From<ClassArg> for fire_types::SafetyClass {
    fn from(class: ClassArg) -> Self {
        match class {
            ClassArg::S2 => Self::S2,
            ClassArg::S3 => Self::S3,
            ClassArg::S4 => Self::S4,
        }
    }
}

/// The `--reboot` values (spec F15, D-F15-28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum RebootArg {
    /// Ask at the terminal whether to restart now.
    Ask,
    /// Never restart; carry on after the person restarts.
    Later,
    /// Ask the system to restart, after its notice.
    Now,
    /// The controller the machine is attached to restarts it in its own window: no hook is set
    /// in a profile, and Fire's service or the controller carries the run on (spec F19).
    Delegate,
}

/// The `--events` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum EventsArg {
    /// One JSON document per line.
    Ndjson,
}

/// The `--intent` values: what matters most, from speed at one end to capability at the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum IntentArg {
    /// The quickest answers this machine can give.
    Fastest,
    /// Leaning towards speed.
    Faster,
    /// The middle.
    Balanced,
    /// Leaning towards capability.
    Smarter,
    /// The most capable models this machine can run.
    Smartest,
}

impl From<IntentArg> for Intent {
    fn from(intent: IntentArg) -> Self {
        match intent {
            IntentArg::Fastest => Self::Fastest,
            IntentArg::Faster => Self::Faster,
            IntentArg::Balanced => Self::Balanced,
            IntentArg::Smarter => Self::Smarter,
            IntentArg::Smartest => Self::Smartest,
        }
    }
}

impl From<ScopeArg> for InstallScope {
    fn from(scope: ScopeArg) -> Self {
        match scope {
            ScopeArg::User => Self::User,
            ScopeArg::System => Self::System,
        }
    }
}

/// The commands.
#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Print the version, commit, target and build profile.
    Version,
    /// Show, create or hold the state root.
    State {
        #[command(subcommand)]
        command: Option<StateCommand>,
    },
    /// Describe this machine: operating system, processor, memory, graphics, storage, power,
    /// and the engines and model files already on it. Reads only; needs no administrator rights.
    Probe {
        /// Facts only, no measurement. The default; well under a second.
        #[arg(long, conflicts_with = "full")]
        fast: bool,

        /// Add the quick measurements: memory bandwidth, disk read, graphics memory budget.
        #[arg(long)]
        full: bool,

        /// Also write the document to this file.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,

        /// Also write it into the state root, keeping the last 20 captures.
        #[arg(long)]
        save: bool,

        /// With --full: also prove each graphics card's memory by allocating up to this share
        /// of it, in per cent (1 to 100), for about a second. Off unless given; a program
        /// using a card may fail meanwhile, so Fire asks first.
        #[arg(
            long,
            value_name = "PERCENT",
            requires = "full",
            value_parser = clap::value_parser!(u8).range(1..=100)
        )]
        gpu_allocation: Option<u8>,

        /// Answer yes to the allocation test's question, for a run with no terminal.
        #[arg(long, requires = "gpu_allocation")]
        yes: bool,
    },
    /// Sync, inspect and search the signed knowledge base.
    Kb {
        #[command(subcommand)]
        command: Option<KbCommand>,
    },
    /// List, check and choose the model that helps with setup.
    Brain {
        #[command(subcommand)]
        command: Option<BrainCommand>,
    },
    /// Sign in to Ever, which is needed only for the free hosted brain.
    Auth {
        #[command(subcommand)]
        command: Option<AuthCommand>,
    },
    /// Work out what Fire would set up on this machine, and print it. A live setup brain
    /// can run privately during planning. No serving engine is installed or started.
    Plan {
        /// What matters most, from speed at one end to capability at the other.
        #[arg(long, value_enum, value_name = "INTENT")]
        intent: IntentArg,
        /// Pick this model instead of the one Fire would choose, and show whether it fits and
        /// how fast it would be: `<slot>=<name>` for a slot, a plain `<name>` for the text slot;
        /// once per slot (repeat the flag). A model's id, or a hub repository as owner/name
        /// (owner/name:<label> for one build): a curated model's, else, for the text slot, a
        /// candidate of the knowledge base nobody here has run, shown as "not yet tested".
        #[arg(long, value_name = "[SLOT=]MODEL")]
        model: Vec<String>,
        /// Plan with this kind of brain instead of the chosen one. `none` needs nothing else.
        #[arg(long, value_enum, value_name = "KIND")]
        brain: Option<BrainKindArg>,
        /// Plan for a machine profile `fire probe` wrote instead of probing this machine.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
        /// Skip the quick measurements. About ten seconds faster; a machine whose speed estimate
        /// rests on a measured figure then gets none, and the plan says so.
        #[arg(long, conflicts_with = "profile")]
        fast: bool,
        /// Plan as if this class were granted (see `fire setup --max-class`): the plan then
        /// shows what a grant would select.
        #[arg(long, value_enum, value_name = "CLASS")]
        max_class: Option<ClassArg>,
        /// What the model will be used for, by the name the knowledge base gives it (chat,
        /// coding, agent): it sets the floor every plan keeps and the task quality is judged
        /// on [default: the knowledge base's default workload].
        #[arg(long, value_name = "WORKLOAD")]
        workload: Option<String>,
        /// Plan on this device instead of the knowledge base's best one, by the id `fire probe`
        /// gives it (a card's `gpu:…`, or `cpu` for the processor). One the machine does not
        /// have, or a card the knowledge base counts as none a model runs on, is refused.
        #[arg(long, value_name = "DEVICE")]
        device: Option<String>,
        /// The slots to plan, by the knowledge base's words (text, embeddings, rerank, stt, tts,
        /// image, video, realtime), separated by commas, each once [default: text]. A slot the
        /// release offers no model for is left without a choice, and the others are planned.
        #[arg(long, value_name = "SLOT,...", value_delimiter = ',')]
        slots: Vec<String>,
        /// Also list the models nobody here has run that were named on this machine, after every
        /// curated one. It chooses none of them: only naming one with --model does.
        #[arg(long)]
        untested: bool,
        /// Switch on, for this run only, licence classes that are off by default, by the
        /// release's words, separated by commas (non-commercial, research-only): each states what
        /// this use is. It adds to an operator's policy and never takes away.
        #[arg(long, value_name = "CLASS,...", value_delimiter = ',')]
        licence_use: Vec<String>,
    },
    /// Set this machine up: make a plan, ask for approval, and carry it out. An interrupted
    /// setup is carried on instead of starting another.
    Setup(SetupArgs),
    /// See, preview and switch the sharing of anonymous benchmark results.
    Share {
        #[command(subcommand)]
        command: Option<ShareCommand>,
    },
    /// Make, list and revoke the keys that open the model endpoint.
    Keys {
        #[command(subcommand)]
        command: KeysCommand,
    },
    /// Load or unload a model through the server that serves it, or list the knowledge base's
    /// model candidates that nobody here has run (--untested).
    #[command(args_conflicts_with_subcommands = true)]
    Models {
        #[command(subcommand)]
        command: Option<ModelsCommand>,
        /// List the release's model candidates, which nobody here has run, the most downloaded
        /// first: the list `fire kb sync --candidates` fetched. Nothing is ranked or chosen;
        /// `fire plan --model <repository>` plans one.
        #[arg(long)]
        untested: bool,
        /// With --untested: keep the candidates whose repository, or the one it was made from,
        /// holds every word, without regard to letter case.
        #[arg(long, value_name = "WORDS", requires = "untested")]
        search: Option<String>,
        /// With --untested: how many to list, from 1 to 1000 [default: 20].
        #[arg(long, value_name = "N", requires = "untested")]
        limit: Option<usize>,
    },
    /// Check the engines that are set up, file by file.
    Engines {
        #[command(subcommand)]
        command: EnginesCommand,
    },
    /// Show what is set up on this machine: what is configured, the service instances and
    /// whether each is running, and a setup that was interrupted. It reads and never writes.
    Status,
    /// Attach this machine to a controller, change the attachment, or give the controller a new
    /// token. Asks first in a terminal.
    Attach(AttachArgs),
    /// Show the attachment to a controller and the policy in force, or its log. Reads only.
    Attachment {
        #[command(subcommand)]
        command: Option<AttachmentCommand>,
    },
    /// End the attachment to a controller: its token and the keys it made stop working; Fire
    /// keeps serving, and the policy in force is yours again.
    Detach {
        /// Detach as the controller, with the token in this file.
        #[arg(long, value_name = "FILE")]
        controller_token_file: Option<PathBuf>,
        /// Ask nothing on a terminal. Detaching asks nothing anyway.
        #[arg(long)]
        headless: bool,
    },
    /// Take back what a setup did: the newest run that still has effects, or the run named.
    /// Model files are kept unless asked for.
    Undo {
        /// The run to undo [default: the newest run that still has effects].
        #[arg(value_name = "RUN")]
        run: Option<String>,
        /// Also remove the model files, which an undo keeps otherwise.
        #[arg(long)]
        models: bool,
        /// Undo every run that still has effects, newest first.
        #[arg(long, conflicts_with = "run")]
        all: bool,
        /// Stand in for the operating system as `fire setup --os-standin` does.
        #[arg(long, value_name = "DIR")]
        os_standin: Option<PathBuf>,
        /// Read the run's actions again for a machine profile `fire probe` wrote instead of
        /// probing this machine, when a variant's own rollback steps are carried out. Accepted
        /// only when the synced release is one trusted for development.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
        /// Ask nothing on a terminal, even when one is attached (spec F19, D-F19-14). An undo
        /// asks nothing anyway; a controller's agent passes it with every command.
        #[arg(long)]
        headless: bool,
    },
    /// Serve the local API, the model endpoint and Fire's page on this machine's loopback
    /// address, until stopped. Every request needs a token: the admin token from the state root,
    /// or the session the page was opened with. The page makes and carries out a setup through
    /// it; with a model set up, the server starts its engine and holds the state root's lock.
    Serve {
        /// The port on the loopback address [default: the port in the settings, 3473]. 0 takes
        /// any free port. There is no flag for the address: it is always 127.0.0.1.
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,

        /// Write one line per request on standard error. A line never holds a token.
        #[arg(long)]
        log_requests: bool,

        /// Open the setup page in the browser once the server listens, with a session of its
        /// own. On a machine with no state root yet, create it first, as `fire state init` does.
        #[arg(long)]
        open: bool,

        /// Every sync the setup page asks for reads this folder, as `fire kb sync --kb-source`.
        #[arg(long, value_name = "DIR")]
        kb_source: Option<PathBuf>,

        /// Trust the keys of this folder for that sync, as `fire kb sync --kb-keys`.
        #[arg(long, value_name = "DIR")]
        kb_keys: Option<PathBuf>,

        /// A run the page carries takes every artifact from this folder, as `fire setup
        /// --artifact-source`. Development releases only.
        #[arg(long, value_name = "DIR")]
        artifact_source: Option<PathBuf>,

        /// A run or an undo the page carries stands in for the operating system with this
        /// folder, as `fire setup --os-standin`. Development releases only.
        #[arg(long, value_name = "DIR")]
        os_standin: Option<PathBuf>,

        /// The machine the page's runs plan for is this profile `fire probe` wrote, and saving
        /// the profile saves it instead of measuring, as `fire setup --profile` does.
        /// Development releases only.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,

        /// A run the page carries holds every download to this many bytes a second, as `fire
        /// setup --download-rate`. Development releases only.
        #[arg(long, value_name = "BYTES_PER_SECOND", value_parser = clap::value_parser!(u64).range(1..))]
        download_rate: Option<u64>,

        /// The sampler plays back the recorded card readings of this folder, round and round,
        /// in place of the machine's cards; every sample says it was replayed. Development
        /// releases only.
        #[arg(long, value_name = "DIR")]
        telemetry_replay: Option<PathBuf>,

        /// Every check and apply of Fire's own update reads its releases from this folder, as
        /// `fire update --from` does, instead of the release host. What it applies is marked
        /// development or unsigned and never raises the floor; with a service, it goes on
        /// probation and is rolled back when it does not serve.
        #[arg(long, value_name = "DIR")]
        update_source: Option<PathBuf>,

        /// The keys a release of --update-source is checked against, as `fire update
        /// --update-keys`: a folder of `<role>-<name>.pub` files.
        #[arg(long, value_name = "DIR", requires = "update_source")]
        update_keys: Option<PathBuf>,

        /// Run as the per-user service: log to logs/serve.log under the state root, wait while
        /// another process holds the root, and end without an error code when no restart could
        /// help. What `fire service install` registers.
        #[arg(long, hide = true, conflicts_with_all = ["open", "kb_source", "kb_keys", "artifact_source", "os_standin", "profile", "download_rate", "telemetry_replay", "update_source", "update_keys"])]
        service: bool,
    },
    /// Check for a new release of Fire, or apply it: verified, run once, then the programs
    /// replaced, the previous ones kept for a rollback.
    Update {
        #[command(subcommand)]
        internal: Option<UpdateInternal>,
        /// Check only: say what is available and what applies to it; download nothing.
        #[arg(long)]
        check: bool,
        /// Follow this channel from now on, and check it [default: the channel followed].
        #[arg(long, value_enum, value_name = "CHANNEL")]
        channel: Option<ChannelArg>,
        /// Read the release from this folder (a pipeline's dist/, a downloaded release) instead
        /// of the release host. It is verified exactly as a downloaded one.
        #[arg(long, value_name = "DIR")]
        from: Option<PathBuf>,
        /// Trust the keys of this folder instead of the ones built into Fire. Only with --from;
        /// what it accepts is marked development and never raises the floor.
        #[arg(long, value_name = "DIR")]
        update_keys: Option<PathBuf>,
        /// Accept a release with no valid signature. Only with --from; it is marked unsigned and
        /// never raises the floor.
        #[arg(long)]
        unsigned: bool,
        /// Install the channel's newest release although it is not newer than this one. Needs
        /// --yes.
        #[arg(long, conflicts_with = "check")]
        downgrade: bool,
        /// Apply a release that changes the state root's layout; the documents it changes are
        /// kept for a rollback.
        #[arg(long, conflicts_with = "check")]
        allow_layout: bool,
        /// Say yes to what applying asks: a downgrade.
        #[arg(long)]
        yes: bool,
        /// Apply the release as the controller the machine is attached to, with the token in this
        /// file: needed while the attachment holds updates.
        #[arg(long, value_name = "FILE", requires = "from")]
        controller_token_file: Option<PathBuf>,
        /// Ask nothing on a terminal, even when one is attached: what would be asked is decided
        /// by the policy in force or ends the command with its code (spec F19, D-F19-14).
        #[arg(long)]
        headless: bool,
    },
    /// Make the program the installer placed an install: verify it against the release it came
    /// with, create the state root, record the install and register the service (per user; with
    /// --scope system, the machine's, as an administrator). What the installers run.
    Install {
        /// How it was installed.
        #[arg(long, value_enum, value_name = "METHOD")]
        method: InstallMethodArg,
        /// The release.json placed with the program.
        #[arg(long, value_name = "FILE")]
        release: PathBuf,
        /// The channel to follow [default: the release's].
        #[arg(long, value_enum, value_name = "CHANNEL")]
        channel: Option<ChannelArg>,
        /// Accept a release with no valid signature; recorded as unsigned.
        #[arg(long)]
        unsigned: bool,
        /// Do not register the service.
        #[arg(long)]
        no_service: bool,
        /// Ask nothing on a terminal, even when one is attached: what would be asked is decided
        /// by the policy in force or ends the command with its code (spec F19, D-F19-14).
        #[arg(long)]
        headless: bool,
        /// Attach the machine to a controller with this attachment request, after the root is
        /// made and before the service is registered (spec F19, D-F19-20).
        #[arg(long, value_name = "FILE")]
        attach_request: Option<PathBuf>,
        /// Where the controller token goes: a new file, its owner's alone. Required with
        /// --attach-request and --headless together, so a token is never printed to a log.
        #[arg(long, value_name = "FILE", requires = "attach_request")]
        controller_token_out: Option<PathBuf>,
    },
    /// Take back what Fire did on this machine — the service, every setup — and say what is
    /// left to remove. Your state root is kept unless you purge it.
    Uninstall {
        /// Also remove the state root: settings, journals, keys. Model files are kept.
        #[arg(long)]
        purge: bool,
        /// With --purge, remove the model files and downloads too.
        #[arg(long, requires = "purge")]
        purge_models: bool,
        /// Remove the program files the install manifest lists (Linux and macOS; on Windows the
        /// uninstaller does, once this has ended).
        #[arg(long)]
        remove_program: bool,
        /// Say yes to what cannot be undone: --purge.
        #[arg(long)]
        yes: bool,
        /// Ask nothing on a terminal, even when one is attached: what would be asked is decided
        /// by the policy in force or ends the command with its code (spec F19, D-F19-14).
        #[arg(long)]
        headless: bool,
    },
    /// Ask the Fire server of this state root to end in order, and wait until it has: its
    /// engines are stopped first.
    Stop,
    /// The service that runs Fire's server: per user at sign-in, or with --scope system for the
    /// whole machine at boot.
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// Open the setup page of the Fire server of this state root in the browser, with a
    /// session of its own. The server is asked to prove that it is this root's before it is
    /// sent the admin token.
    Open {
        /// Print the page's address instead of opening it. It works once, for one minute.
        #[arg(long)]
        no_browser: bool,
        /// The port of the server, as `fire serve` printed it [default: the one the server that
        /// holds the state root names, else the settings']. For a server started with `--port 0`
        /// that has not changed anything yet. It is asked to prove it is this root's server first.
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
    },
}

/// The `fire kb` commands (spec F03).
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum KbCommand {
    /// Fetch the newest release of a channel, verify it and unpack it.
    Sync {
        /// The channel to sync [default: this build's channel].
        #[arg(long, value_enum, value_name = "CHANNEL")]
        channel: Option<ChannelArg>,
        /// Read a bundle from a folder instead of the network: the output of the knowledge
        /// base's own compiler, or an unpacked release. It is verified exactly the same way.
        #[arg(long, value_name = "DIR")]
        kb_source: Option<PathBuf>,
        /// Development only: verify against the public keys in this folder instead of the ones
        /// compiled into Fire. Only with --kb-source; the release is then marked as development
        /// trust and cannot raise the anti-rollback floor.
        #[arg(long, value_name = "DIR", requires = "kb_source")]
        kb_keys: Option<PathBuf>,
        /// Also fetch the release's model candidates: the models nobody here has run, in an
        /// archive beside the release, checked against its signed manifest. `--candidates
        /// folders` fetches the candidates that are folders too, which no engine of the
        /// release may serve here.
        #[arg(
            long,
            value_name = "folders",
            num_args = 0..=1,
            default_missing_value = "files",
            value_enum
        )]
        candidates: Option<CandidatesArg>,
    },
    /// Show which release is in use and what it holds. Never writes. The default.
    Status,
    /// Work out this machine's hardware class from the knowledge base's rules.
    Class {
        /// Read the machine from a profile `fire probe` wrote instead of probing again.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
        /// Add the quick measurements before deriving the class, as `fire probe --full` does.
        /// Slower, and it changes nothing unless a rule reads a measured fact.
        #[arg(long)]
        full: bool,
    },
    /// Search the knowledge base the way a brain does, inside the token budget.
    Search {
        /// What to look for.
        #[arg(value_name = "QUERY")]
        query: String,
        /// The token budget for the answer.
        #[arg(long, default_value_t = 900, value_parser = clap::value_parser!(u64).range(1..=100_000))]
        budget: u64,
    },
    /// Print one article's frontmatter and sections.
    Show {
        /// The article's id, for example `engine.example`.
        #[arg(value_name = "ARTICLE")]
        id: String,
    },
    /// Re-verify the release on disk. Fetches nothing.
    Verify {
        /// Development only: the public keys the release was signed with.
        #[arg(long, value_name = "DIR")]
        kb_keys: Option<PathBuf>,
    },
}

/// The `fire brain` commands.
#[derive(Debug, Clone, Subcommand)]
pub(crate) enum BrainCommand {
    /// Show the brains the knowledge base offers, and which one is chosen. The default.
    List {
        /// Read a compiled knowledge base from this folder instead of the state root's.
        #[arg(long, value_name = "DIR")]
        kb_source: Option<PathBuf>,
    },
    /// Ask the chosen brain one constrained question and check that its answer validates.
    Test {
        /// Check this kind of brain instead of the chosen one.
        #[arg(long, value_enum, value_name = "KIND")]
        brain: Option<BrainKindArg>,
        /// Also print what was sent to the brain.
        #[arg(long)]
        show_sent: bool,
        /// Diagnostic: check this answer against the action schema without calling anything.
        #[arg(long, value_name = "JSON")]
        answer: Option<String>,
    },
    /// Choose which brain to use.
    Set(BrainSetArgs),
}

/// The arguments of `fire brain set`.
// The comments below are printed verbatim as help text in a terminal, so names stay bare.
#[allow(clippy::doc_markdown)]
#[derive(Debug, Clone, Args)]
pub(crate) struct BrainSetArgs {
    /// Which kind of brain to use.
    #[arg(value_enum, value_name = "KIND")]
    pub(crate) kind: BrainKindArg,
    /// The knowledge base's identifier for the brain, for a local one.
    #[arg(long, value_name = "ID")]
    pub(crate) brain_id: Option<String>,
    /// The provider, for your own key.
    #[arg(long, value_name = "NAME")]
    pub(crate) provider: Option<String>,
    /// The model to ask.
    #[arg(long, value_name = "NAME")]
    pub(crate) model: Option<String>,
    /// The address of the endpoint. Fire holds none of its own. `https`, or `http` to this
    /// machine's loopback address only.
    #[arg(long, value_name = "URL")]
    pub(crate) base_url: Option<String>,
    /// A file holding the key, for your own key: read once into the secret store, and left as it
    /// is. The settings hold the name it is kept under, never the key.
    #[arg(long, value_name = "FILE")]
    pub(crate) key_file: Option<PathBuf>,
}

/// The `--brain` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum BrainKindArg {
    /// A small model on this machine. Nothing leaves it.
    Local,
    /// The hosted Ever brain, free with a sign-in.
    Ever,
    /// Your own key for a provider.
    Byok,
    /// No model at all: the knowledge base's defaults.
    None,
}

impl From<BrainKindArg> for fire_brain::BrainKind {
    fn from(kind: BrainKindArg) -> Self {
        match kind {
            BrainKindArg::Local => Self::Local,
            BrainKindArg::Ever => Self::Ever,
            BrainKindArg::Byok => Self::Byok,
            BrainKindArg::None => Self::None,
        }
    }
}

/// The `fire auth` commands.
#[derive(Debug, Clone, Copy, Subcommand)]
pub(crate) enum AuthCommand {
    /// Sign in to Ever.
    #[command(alias = "signin")]
    Login {
        /// Use the browser flow instead of the device grant.
        #[arg(long)]
        browser: bool,
    },
    /// Sign out and remove the token from this machine.
    #[command(alias = "signout")]
    Logout,
    /// Show whether this machine is signed in. The default.
    Status,
}

/// The `fire state` commands.
#[derive(Debug, Clone, Copy, Subcommand)]
pub(crate) enum StateCommand {
    /// Show where the state root is and what state it is in. Never writes. The default.
    Show,
    /// Create the state root. Safe to repeat.
    Init,
    /// Diagnostic: take the single-writer lock and keep it for a while, so the lock can be
    /// seen from another terminal.
    Hold {
        /// How long to keep the lock.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=3600))]
        seconds: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_command_tree_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn global_flags_work_before_and_after_the_command() {
        for args in [
            ["fire", "--json", "--state-dir", "x", "state", "init"],
            ["fire", "state", "init", "--json", "--state-dir", "x"],
            ["fire", "state", "--state-dir", "x", "init", "--json"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert!(cli.global.json);
            assert_eq!(cli.global.state_dir, Some(PathBuf::from("x")));
            assert!(matches!(
                cli.command,
                Some(Command::State {
                    command: Some(StateCommand::Init)
                })
            ));
        }
    }

    #[test]
    fn plan_needs_an_intent_and_takes_only_the_five() {
        let intent = |args: &[&str]| match Cli::try_parse_from(args).map(|cli| cli.command) {
            Ok(Some(Command::Plan { intent, .. })) => Some(Intent::from(intent)),
            _ => None,
        };
        assert_eq!(
            intent(&["fire", "plan", "--intent", "balanced"]),
            Some(Intent::Balanced)
        );
        assert_eq!(
            intent(&["fire", "plan", "--intent", "smartest", "--brain", "none"]),
            Some(Intent::Smartest)
        );
        assert_eq!(intent(&["fire", "plan"]), None);
        assert_eq!(intent(&["fire", "plan", "--intent", "quickest"]), None);
    }

    #[test]
    fn serve_takes_a_port_and_nothing_that_could_be_an_address() {
        let parsed = |args: &[&str]| match Cli::try_parse_from(args).map(|cli| cli.command) {
            Ok(Some(Command::Serve {
                port, log_requests, ..
            })) => Some((port, log_requests)),
            _ => None,
        };
        assert_eq!(parsed(&["fire", "serve"]), Some((None, false)));
        assert_eq!(
            parsed(&["fire", "serve", "--port", "0", "--log-requests"]),
            Some((Some(0), true))
        );
        // A port is a number and nothing else: an address cannot be passed off as one.
        for refused in [
            &["fire", "serve", "--port", "0.0.0.0:3473"][..],
            &["fire", "serve", "--port", "70000"],
            &["fire", "serve", "--host", "0.0.0.0"],
            &["fire", "serve", "--listen", "0.0.0.0:3473"],
            &["fire", "serve", "--bind", "0.0.0.0"],
            &["fire", "serve", "--address", "0.0.0.0"],
            &["fire", "serve", "0.0.0.0:3473"],
        ] {
            assert_eq!(parsed(refused), None, "{refused:?}");
        }
        // And no argument of the command reads the environment.
        let command = Cli::command();
        let serve = command.find_subcommand("serve").unwrap();
        for argument in serve.get_arguments() {
            assert!(argument.get_env().is_none(), "{:?}", argument.get_id());
        }
    }

    #[test]
    fn hold_has_a_default_and_a_range() {
        let seconds = |args: &[&str]| match Cli::try_parse_from(args).map(|cli| cli.command) {
            Ok(Some(Command::State {
                command: Some(StateCommand::Hold { seconds }),
            })) => Some(seconds),
            _ => None,
        };
        assert_eq!(seconds(&["fire", "state", "hold"]), Some(30));
        assert_eq!(
            seconds(&["fire", "state", "hold", "--seconds", "5"]),
            Some(5)
        );
        assert_eq!(seconds(&["fire", "state", "hold", "--seconds", "0"]), None);
        assert_eq!(
            seconds(&["fire", "state", "hold", "--seconds", "3601"]),
            None
        );
    }
}
