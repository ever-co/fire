// SPDX-License-Identifier: Apache-2.0
//! The account engines run as in system scope (spec F19, D-F19-59, D-F19-61 … D-F19-64; spec F10,
//! D-F10-111).
//!
//! At system scope Fire's server is the machine's administrator (F19 D-F19-35). The engines it
//! starts are not: each is started as an account of their own, which may pass through the state
//! root to its own folders, read the engines and the models, and nothing else. What is done to the
//! root before a start is a plan — a list of [`FolderAct`] computed by [`plan`], a pure function —
//! carried out act by act through an [`EngineAccount`]: the real one ([`SystemAccount`]), a
//! recording one for the tests ([`RecordingAccount`]), or the machine's stand-in, which the
//! command line hands this process ([`use_in_this_process`]). The calls that make and remove the
//! account are the command line's, which runs the system's tools.
//!
//! Nothing here runs at user scope: a supervisor of a root whose install record does not say
//! `system` reads no account (D-F19-62).

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use fire_state::{RelPath, StateDir, StateLock};

use crate::env::System;

/// Windows: the acts through handles (D-F19-77).
#[cfg(windows)]
pub(crate) mod handles;
/// Windows' access lists as bytes, made without the system and so tried on every system.
#[cfg(any(windows, test))]
pub(crate) mod lists;

/// The engines' account on Linux (D-F19-59).
pub const LINUX_NAME: &str = "ever-fire";
/// The engines' account on macOS (D-F19-59).
pub const MACOS_NAME: &str = "_everfire";
/// The engines' account on Windows (D-F19-65, D-F19-66).
pub const WINDOWS_NAME: &str = "EverFireEngine";

/// The engines' account on `system`.
pub const fn name_on(system: System) -> &'static str {
    match system {
        System::Linux => LINUX_NAME,
        System::Macos => MACOS_NAME,
        System::Windows => WINDOWS_NAME,
    }
}

/// The engines' account on this system.
pub const fn name() -> &'static str {
    name_on(System::HOST)
}

/// The account, as the system's user database knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Its name.
    pub name: String,
    /// Its user id (Linux and macOS; nought on Windows).
    pub uid: u32,
    /// Its own group's id (Linux and macOS; nought on Windows).
    pub gid: u32,
    /// Its security identifier as the system writes it, which every access list names
    /// (Windows, D-F19-66). `None` elsewhere.
    pub sid: Option<String>,
}

/// The account a child is started as (spec F10, D-F10-111 … D-F10-113): Linux and macOS read the
/// ids, Windows the name, which it logs on without a password (spec F19, D-F19-68).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunAs {
    /// The user id.
    pub uid: u32,
    /// The group id.
    pub gid: u32,
    /// The account's name.
    pub name: &'static str,
    /// The device groups the child is in beside its own, and no other (spec F19, D-F19-74):
    /// those of [`DEVICE_GROUPS`] the account is a member of. Linux; none elsewhere.
    pub groups: [Option<u32>; 2],
}

impl RunAs {
    /// The ids of the device groups the child is given, in the order of [`DEVICE_GROUPS`].
    pub fn group_ids(&self) -> Vec<u32> {
        self.groups.iter().flatten().copied().collect()
    }

    /// Whether a start as this account changes nothing of who the child is (spec F10, D-F10-113):
    /// its user and its group are the starting process's own — `user` and `group` are that
    /// process's real id and the one in effect — and there is no device group to give.
    ///
    /// Only then is a system that refuses to set a child's groups let through: the child keeps
    /// what its parent has, as it would without the account. In every other case the refusal
    /// ends the start, or the child would run as the account's user in the groups of the
    /// process that started it.
    pub const fn changes_nothing_for(&self, user: (u32, u32), group: (u32, u32)) -> bool {
        self.uid == user.0
            && self.uid == user.1
            && self.gid == group.0
            && self.gid == group.1
            && matches!(self.groups, [None, None])
    }
}

/// The groups that own the device files of a card on Linux (spec F19, D-F19-74): the engines'
/// account joins those the machine has when it is made, and a child is given those it is in.
pub const DEVICE_GROUPS: [&str; 2] = ["render", "video"];

/// Those of [`DEVICE_GROUPS`] this machine has, with their ids, from the group database. Linux;
/// none elsewhere, where a card needs no group.
pub fn device_groups() -> Vec<(&'static str, u32)> {
    #[cfg(target_os = "linux")]
    {
        DEVICE_GROUPS
            .into_iter()
            .filter_map(|name| Some((name, crate::os::unix::group_id(name).ok()??)))
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Those of the machine's device groups `known` that are among `member_of`, every group id the
/// user database lists for an account: what a child of it is given, and nothing else it is in
/// (D-F19-74).
pub fn device_groups_among(
    known: &[(&'static str, u32)],
    member_of: &[u32],
) -> Vec<(&'static str, u32)> {
    known
        .iter()
        .filter(|(_, gid)| member_of.contains(gid))
        .copied()
        .collect()
}

/// The device groups the system's account `account` is a member of (D-F19-74). Linux; none
/// elsewhere, and none when the databases cannot be read.
pub fn device_groups_of(account: &Account) -> Vec<(&'static str, u32)> {
    #[cfg(target_os = "linux")]
    {
        let member_of = crate::os::unix::groups_of(&account.name, account.gid).unwrap_or_default();
        device_groups_among(&device_groups(), &member_of)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = account;
        Vec::new()
    }
}

/// One act on the state root (D-F19-62, D-F19-63). Paths are absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderAct {
    /// Every entry of `folder` loses every right of others. Links are left as they are.
    Seal {
        /// The folder whose entries are sealed.
        folder: PathBuf,
    },
    /// The account's group may pass through `path` and nothing more: group the account's,
    /// mode `0710`.
    Pass {
        /// The folder passed through.
        path: PathBuf,
        /// Whether it is the state root, whose access list Windows checks at every open and
        /// leaves as it is (D-F19-67).
        root: bool,
    },
    /// `path` is the account's own: owner and group the account's, with `mode`.
    Own {
        /// The folder or file.
        path: PathBuf,
        /// Its mode.
        mode: u32,
    },
    /// The tree at `path` is the account's group's to read: group the account's, read for the
    /// group, search or run for it wherever the owner may, nothing for others, never write.
    Share {
        /// The tree's top.
        path: PathBuf,
    },
    /// What the account was given under `path` is given back (the uninstall's root, D-F19-63; a
    /// step's folder once its program ended, D-F19-69): every entry owned by the account's user
    /// or group becomes the administrator's (user and group 0) with the rights of group and
    /// others taken away, and `path` is `0700` again. On Windows what it owns is the
    /// Administrators group's, and every entry's access list is replaced by the root's two
    /// owners' (D-F19-67, D-F19-77).
    GiveBack {
        /// The state root, or a step's folder.
        path: PathBuf,
    },
}

impl FolderAct {
    /// The act's word, as the machine's stand-in records it.
    pub const fn word(&self) -> &'static str {
        match self {
            Self::Seal { .. } => "seal",
            Self::Pass { .. } => "pass",
            Self::Own { .. } => "own",
            Self::Share { .. } => "share",
            Self::GiveBack { .. } => "give_back",
        }
    }

    /// The folder or file it acts on.
    pub fn path(&self) -> &Path {
        match self {
            Self::Seal { folder: path }
            | Self::Pass { path, .. }
            | Self::Own { path, .. }
            | Self::Share { path }
            | Self::GiveBack { path } => path,
        }
    }
}

/// The folder all instances live in.
const SERVICES: &str = "services";
/// The engines' programs.
const ENGINES: &str = "engines";
/// The model files.
const MODELS: &str = "models";
/// The environments a recipe builds.
const ENVS: &str = "envs";
/// The store, and the two parts of it a start hands an engine something from: its verified
/// files, and the folders it builds out of them (spec F05).
const STORE: &str = "store";
const BLOBS: &str = "blobs";
const FOLDERS: &str = "folders";

/// What is done to the root before a start of the instance whose folder is `instance` (relative
/// to `root`), as the account (D-F19-62): others lose every right on the entries of the root, of
/// `services/` and of the instance's folder; those three are passed through; the environment's
/// folders and, when `key` names it, the secret's file are the account's own, and so is the
/// folder `state` names, which the instance's program may write (spec F10, D-F10-122);
/// `engines/` and `models/` are shared for reading. Fire's records in the instance's folder are
/// named by none of these, so they stay the owner's.
pub fn plan(
    root: &Path,
    instance: &RelPath,
    system: System,
    key: Option<&RelPath>,
    state: Option<&RelPath>,
) -> Vec<FolderAct> {
    let folder = root.join(instance.as_str());
    let services = root.join(SERVICES);
    let mut acts = vec![
        FolderAct::Seal {
            folder: root.to_path_buf(),
        },
        FolderAct::Seal {
            folder: services.clone(),
        },
        FolderAct::Seal {
            folder: folder.clone(),
        },
        FolderAct::Pass {
            path: root.to_path_buf(),
            root: true,
        },
        FolderAct::Pass {
            path: services,
            root: false,
        },
        FolderAct::Pass {
            path: folder.clone(),
            root: false,
        },
    ];
    for (_, inside) in system.folders() {
        let path = folder.join(inside);
        // A folder inside another of the list (Windows' application data inside its home) is
        // the account's through the one above it.
        if acts
            .iter()
            .any(|act| matches!(act, FolderAct::Own { path: above, .. } if path.starts_with(above)))
        {
            continue;
        }
        acts.push(FolderAct::Own { path, mode: 0o700 });
    }
    if let Some(key) = key {
        acts.push(FolderAct::Own {
            path: root.join(key.as_str()),
            mode: 0o600,
        });
    }
    if let Some(state) = state {
        acts.push(FolderAct::Own {
            path: root.join(state.as_str()),
            mode: 0o700,
        });
    }
    acts.push(FolderAct::Share {
        path: root.join(ENGINES),
    });
    acts.push(FolderAct::Share {
        path: root.join(MODELS),
    });
    acts
}

/// What is done to the root before the program of a `run` step or a build works in `folder`
/// (relative to `root`; the step's `tmp/<run>-<step>`) as the account (spec F19, D-F19-69):
/// others lose every right on the entries of the root and of the folder above the step's; those
/// two are passed through; the step's folder and the environment's folders in it are the
/// account's own; `engines/` and `models/` are shared for reading, and so is each of `reads`,
/// the files Fire hands the program to read outside its folder.
///
/// The environment's folders come before the step's folder (D-F19-76): none is given while the
/// folder that holds it is already the account's.
pub fn step_plan(
    root: &Path,
    folder: &RelPath,
    system: System,
    reads: &[RelPath],
) -> Vec<FolderAct> {
    let at = root.join(folder.as_str());
    let above = at
        .parent()
        .filter(|above| *above != root)
        .map(Path::to_path_buf);
    let mut acts = vec![FolderAct::Seal {
        folder: root.to_path_buf(),
    }];
    acts.extend(above.iter().map(|above| FolderAct::Seal {
        folder: above.clone(),
    }));
    acts.push(FolderAct::Pass {
        path: root.to_path_buf(),
        root: true,
    });
    acts.extend(above.iter().map(|above| FolderAct::Pass {
        path: above.clone(),
        root: false,
    }));
    for (_, inside) in system.folders() {
        let path = at.join(inside);
        // A folder inside another of the list (Windows' application data inside its home) is
        // the account's through the one above it.
        if acts
            .iter()
            .any(|act| matches!(act, FolderAct::Own { path: mine, .. } if path.starts_with(mine)))
        {
            continue;
        }
        acts.push(FolderAct::Own { path, mode: 0o700 });
    }
    acts.push(FolderAct::Own {
        path: at.clone(),
        mode: 0o700,
    });
    for shared in [ENGINES, MODELS] {
        acts.push(FolderAct::Share {
            path: root.join(shared),
        });
    }
    acts.extend(reads.iter().map(|read| FolderAct::Share {
        path: root.join(read.as_str()),
    }));
    acts
}

/// What is done, after [`plan`], for the files and folders a start hands the engine to read
/// (spec F19, D-F19-79): each of `reads`, a path relative to `root` that a value of the instance
/// names — a model's blob in the store first of all. One inside `engines/` or `models/` is
/// shared with its tree by [`plan`], and gets no act here. For any other, every folder between
/// the root and it loses others' rights on its entries and is passed through — the account
/// opens what it is given there, and never lists the folder — and the path itself is shared for
/// reading. Each act once, the folders outermost first; nothing else of the store is named.
///
/// A read is taken only where Fire hands an engine something: in `engines/` or `models/`, in
/// `envs/`, or below `store/blobs/` or `store/folders/` — a folder the store built is a tree,
/// and its share reaches what is in it. `Err`, with the read: it lies anywhere else — the
/// settings, the admin token, a run's records, another part of the store, the store itself —
/// and then nothing is planned at all. This is the function that hands a file to the account
/// the rest of the root is kept from, so it is the one that says where such a file may lie,
/// whatever wrote the value that names it.
pub fn reads_plan(root: &Path, reads: &[RelPath]) -> Result<Vec<FolderAct>, RelPath> {
    let mut above: Vec<PathBuf> = Vec::new();
    let mut shared: Vec<PathBuf> = Vec::new();
    for read in reads {
        let mut names: Vec<&str> = read.as_str().split('/').collect();
        match names.as_slice() {
            // Shared with its tree by the instance's plan.
            [ENGINES | MODELS, ..] => continue,
            // An environment or what is in one; a verified file of the store or a folder it
            // built, and nothing else of the store.
            [ENVS, ..] | [STORE, BLOBS | FOLDERS, _, ..] => {}
            _ => return Err(read.clone()),
        }
        names.pop();
        let mut folder = root.to_path_buf();
        for name in names {
            folder.push(name);
            if !above.contains(&folder) {
                above.push(folder.clone());
            }
        }
        let path = root.join(read.as_str());
        if !shared.contains(&path) {
            shared.push(path);
        }
    }
    let sealed = above.iter().map(|folder| FolderAct::Seal {
        folder: folder.clone(),
    });
    let passed = above.iter().map(|folder| FolderAct::Pass {
        path: folder.clone(),
        root: false,
    });
    let shared = shared.into_iter().map(|path| FolderAct::Share { path });
    Ok(sealed.chain(passed).chain(shared).collect())
}

/// What is done before a `container` step as the account is given its folders (spec F19,
/// D-F19-75): each folder it only reads is shared for reading; each folder it may write is the
/// account's own — the folder itself; what was in it stays Fire's. Nothing above them is passed
/// through: a mount hands the container the folder itself.
pub fn mounts_plan(root: &Path, writable: &[RelPath], reads: &[RelPath]) -> Vec<FolderAct> {
    let shared = reads.iter().map(|read| FolderAct::Share {
        path: root.join(read.as_str()),
    });
    let owned = writable.iter().map(|folder| FolderAct::Own {
        path: root.join(folder.as_str()),
        mode: 0o700,
    });
    shared.chain(owned).collect()
}

/// What a `run` step's program is handed to read outside its folder (spec F19, D-F19-69,
/// D-F19-80), each a path relative to the state root.
#[derive(Debug, Clone, Copy, Default)]
pub struct StepReads<'r> {
    /// Fire's own files for the step, beside its folder — a build's lock file: shared by
    /// [`step_plan`].
    pub fire: &'r [RelPath],
    /// What the step's values name — a model's blob: through [`reads_plan`], whose places
    /// alone are taken.
    pub handed: &'r [RelPath],
}

/// The account a step's program runs as, at a system root where the account exists (spec F19,
/// D-F19-69, D-F19-75): the plan carried out for its folders before the start, the folders given
/// back once the program ended.
pub struct StepAccount<'a> {
    engines: &'a dyn EngineAccount,
    account: Account,
    /// The state root, from which every act reaches what it changes.
    root: PathBuf,
    /// What is given back: a `run` step's one folder, or a `container` step's writable ones —
    /// each once, and none that lies in another of them ([`outermost`]).
    folders: Vec<PathBuf>,
    /// What was in a `container` step's writable folders before they were the account's, each
    /// entry by its device and file number (D-F19-75): Fire's, and no part of what the step
    /// made. Empty for a `run` step's folder, and on Windows, where no owner is checked.
    before: BTreeSet<(u64, u64)>,
    /// Whether a hard link to a file the step did not make is taken out of the folders when
    /// they are given back: a `container` step's stay where they are (D-F19-75); a `run`
    /// step's folder is removed or moved by Fire.
    unlink: bool,
    run_as: Option<RunAs>,
}

impl std::fmt::Debug for StepAccount<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StepAccount")
            .field("account", &self.account)
            .field("folders", &self.folders)
            .field("run_as", &self.run_as)
            .finish_non_exhaustive()
    }
}

impl StepAccount<'static> {
    /// [`StepAccount::prepare_with`] the account of a system root in this process: the system's
    /// own, or the one this process was given ([`use_in_this_process`]).
    pub fn prepare(
        dir: &StateDir,
        lock: &StateLock,
        folder: &RelPath,
        reads: &StepReads<'_>,
    ) -> io::Result<Option<Self>> {
        StepAccount::prepare_with(for_system_scope(), dir, lock, folder, reads)
    }

    /// [`StepAccount::for_mounts_with`] the account of a system root in this process.
    pub fn for_mounts(
        dir: &StateDir,
        lock: &StateLock,
        writable: &[RelPath],
        reads: &[RelPath],
    ) -> io::Result<Option<Self>> {
        StepAccount::for_mounts_with(for_system_scope(), dir, lock, writable, reads)
    }
}

impl<'a> StepAccount<'a> {
    /// At a root whose install record says `system`, when `engines` finds the account: makes the
    /// step's folder and the environment's folders in it, and carries out [`step_plan`] through
    /// `engines`. `None`: a root at user scope — the program starts as before. `Err`: the account
    /// could not be read or is not on the machine (D-F19-86), or an act was refused; nothing is
    /// started.
    pub fn prepare_with(
        engines: &'a dyn EngineAccount,
        dir: &StateDir,
        lock: &StateLock,
        folder: &RelPath,
        reads: &StepReads<'_>,
    ) -> io::Result<Option<Self>> {
        if !system_scope(dir)? {
            return Ok(None);
        }
        let Some(account) = engines.find()? else {
            return Err(no_account());
        };
        // What the step's values name, looked at before anything is done (D-F19-80): a place
        // Fire hands a program nothing from refuses the step.
        let handed = reads_plan(dir.root(), reads.handed).map_err(|read| {
            io::Error::other(format!(
                "the step names {}, which lies where Fire hands a program nothing: it is not \
                 shared, and the step is refused",
                read.as_str()
            ))
        })?;
        let made = |error: fire_state::StateError| io::Error::other(error.to_string());
        dir.ensure_dir(lock, folder).map_err(made)?;
        for (_, inside) in System::HOST.folders() {
            dir.ensure_dir(lock, &folder.join(inside).map_err(made)?)
                .map_err(made)?;
        }
        for act in step_plan(dir.root(), folder, System::HOST, reads.fire) {
            engines.apply(dir.root(), &act, &account)?;
        }
        for act in handed {
            match engines.apply(dir.root(), &act, &account) {
                // Nothing is there to hand over: the program says what it could not open.
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        let run_as = engines.starts_as(&account);
        Ok(Some(Self {
            engines,
            root: dir.root().to_path_buf(),
            folders: vec![dir.path(folder)],
            before: BTreeSet::new(),
            unlink: false,
            account,
            run_as,
        }))
    }

    /// For a `container` step (D-F19-75), at a root whose install record says `system`, when
    /// `engines` finds the account and gives a child its ids: makes the folders the step may
    /// write and carries out [`mounts_plan`] through `engines`. `None`: a root at user scope, or an
    /// account that gives a child no other user — the container starts as before, and nothing was
    /// done. `Err`: the account could not be read or is not on the machine (D-F19-86), or an act
    /// was refused.
    pub fn for_mounts_with(
        engines: &'a dyn EngineAccount,
        dir: &StateDir,
        lock: &StateLock,
        writable: &[RelPath],
        reads: &[RelPath],
    ) -> io::Result<Option<Self>> {
        if !system_scope(dir)? {
            return Ok(None);
        }
        let Some(account) = engines.find()? else {
            return Err(no_account());
        };
        let Some(run_as) = engines.starts_as(&account) else {
            return Ok(None);
        };
        for folder in writable {
            dir.ensure_dir(lock, folder)
                .map_err(|error| io::Error::other(error.to_string()))?;
        }
        let folders = outermost(writable.iter().map(|folder| dir.path(folder)).collect());
        // What is in them now is Fire's and stays so: noted before any of them is the account's.
        #[cfg(unix)]
        let before = {
            let mut noted = BTreeSet::new();
            for folder in &folders {
                modes::note(dir.root(), folder, &mut noted)?;
            }
            noted
        };
        #[cfg(not(unix))]
        let before = BTreeSet::new();
        for act in mounts_plan(dir.root(), writable, reads) {
            engines.apply(dir.root(), &act, &account)?;
        }
        Ok(Some(Self {
            engines,
            root: dir.root().to_path_buf(),
            folders,
            before,
            unlink: true,
            account,
            run_as: Some(run_as),
        }))
    }

    /// What a container runtime is told to run the container as (D-F19-70, D-F19-75):
    /// `<uid>:<gid>`. `None`: the account gives a child no other user.
    pub fn user(&self) -> Option<String> {
        self.run_as
            .map(|run_as| format!("{}:{}", run_as.uid, run_as.gid))
    }

    /// The ids of the device groups the program is given beside its own (D-F19-74).
    pub fn group_ids(&self) -> Vec<u32> {
        self.run_as
            .map(|run_as| run_as.group_ids())
            .unwrap_or_default()
    }

    /// The account the program is started as. `None`: the account was found, but this one
    /// gives a child no other user (the machine's stand-in).
    pub fn run_as(&self) -> Option<RunAs> {
        self.run_as
    }

    /// The account's name.
    pub fn name(&self) -> &str {
        &self.account.name
    }

    /// Whether everything under the step's folders is the account's own (D-F19-69, D-F19-75): on
    /// Linux and macOS each entry's user is the account's, never through a link, or the entry
    /// was in a `container` step's folder before the step. An entry of another account's is a
    /// hard link to a file the program did not make. `true` where the program was not started as
    /// the account, and on Windows, where a hard link needs the right to write the file it names.
    pub fn made_by_it(&self) -> io::Result<bool> {
        #[cfg(unix)]
        if let Some(run_as) = self.run_as {
            let judge = modes::Judge {
                uid: run_as.uid,
                before: &self.before,
                unlink: false,
            };
            for folder in &self.folders {
                if !modes::look(&self.root, folder, &judge)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Gives the step's folders back once its program ended (D-F19-69, D-F19-75): everything in
    /// them Fire's again, before Fire reads or moves anything of it. One that lies in `engines/`
    /// or `models/` is shared again at once, so that an engine that runs keeps reading it.
    pub fn give_back(&self) -> io::Result<()> {
        for folder in &self.folders {
            self.engines.apply(
                &self.root,
                &FolderAct::GiveBack {
                    path: folder.clone(),
                },
                &self.account,
            )?;
            self.share_again(folder)?;
        }
        Ok(())
    }

    /// [`give_back`](Self::give_back), saying whether everything under the step's folders was
    /// the account's own — or was there before a `container` step — when it was given back, as
    /// [`made_by_it`](Self::made_by_it) judges it (D-F19-69, D-F19-75, D-F19-76): what a build's
    /// folder and a `container` step's writable folders must be. In a `container` step's
    /// folders an entry that fails and is a name of a file that has another name — a hard link
    /// to a file the step did not make — is taken out, so that no share that follows opens the
    /// file it names to the account; the file keeps its other name, and an entry with no other
    /// name is left where it is. The system's own account looks and gives back in one walk, so
    /// that nothing can be added between the two.
    pub fn give_back_checked(&self) -> io::Result<bool> {
        let check = OwnerCheck {
            starts: self.run_as,
            before: &self.before,
            unlink: self.unlink,
        };
        let mut own = true;
        for folder in &self.folders {
            own &= self
                .engines
                .give_back_checked(&self.root, folder, &self.account, &check)?;
            self.share_again(folder)?;
        }
        Ok(own)
    }

    /// A folder given back that lies in `engines/` or `models/` is shared again at once, so
    /// that an engine that runs keeps reading it.
    fn share_again(&self, folder: &Path) -> io::Result<()> {
        let shared = [ENGINES, MODELS]
            .iter()
            .any(|tree| folder.starts_with(self.root.join(tree)));
        if shared {
            self.engines.apply(
                &self.root,
                &FolderAct::Share {
                    path: folder.to_path_buf(),
                },
                &self.account,
            )?;
        }
        Ok(())
    }
}

/// The folders of `folders` that are given back by a walk of their own (D-F19-75, D-F19-76): each
/// once, and none that lies in another of them. A folder inside another is noted, judged and
/// given back by the walk of the one that holds it; walked again, it would be found holding
/// what that walk has just made the administrator's, which is no longer the account's own.
fn outermost(mut folders: Vec<PathBuf>) -> Vec<PathBuf> {
    folders.sort();
    folders.dedup();
    let all = folders.clone();
    folders.retain(|folder| {
        !all.iter()
            .any(|other| other != folder && folder.starts_with(other))
    });
    folders
}

/// Why nothing of a system root starts when the engines' account is not on the machine (spec F19,
/// D-F19-86): what the supervisor's log says, and the command that makes the account.
pub(crate) const NO_ACCOUNT: &str = "the engines' account is not on this machine, and the whole \
    machine's engines run only as it: `fire install --scope system`, or `fire service install \
    --scope system`, makes it";

/// [`NO_ACCOUNT`], as the error a refused start or step carries.
pub(crate) fn no_account() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, NO_ACCOUNT)
}

/// Whether the root is one of the whole machine: its install record says `system` (spec F19,
/// D-F19-62). A root without a record is not. A record that cannot be read is an error (D-F19-87):
/// what it says decides who an engine runs as.
pub(crate) fn system_scope(dir: &StateDir) -> io::Result<bool> {
    let inspection = fire_state::inspect(dir.root()).map_err(|error| {
        io::Error::other(format!(
            "the root's install record could not be read, and it says who engines run as: {error}"
        ))
    })?;
    Ok(inspection
        .install
        .is_some_and(|install| install.scope == fire_types::InstallScope::System))
}

/// The rights an access list entry gives the account on Windows (D-F19-67), as the system's
/// access masks.
pub mod rights {
    /// Pass through a folder and read its attributes: `FILE_TRAVERSE`, `FILE_READ_ATTRIBUTES`,
    /// `SYNCHRONIZE`.
    pub const PASS: u32 = 0x0010_00A0;
    /// Modify: read, write, run and delete (`FILE_GENERIC_READ | FILE_GENERIC_WRITE |
    /// FILE_GENERIC_EXECUTE | DELETE`), never the list itself nor the owner.
    pub const MODIFY: u32 = 0x0013_01BF;
    /// Read and write a file (`FILE_GENERIC_READ | FILE_GENERIC_WRITE`).
    pub const READ_WRITE: u32 = 0x0012_019F;
    /// Read and run (`FILE_GENERIC_READ | FILE_GENERIC_EXECUTE`).
    pub const READ_RUN: u32 = 0x0012_00A9;
    /// Read (`FILE_GENERIC_READ`): what a file of the store is shared with, which holds
    /// nothing to run (D-F19-77, D-F19-79).
    pub const READ: u32 = 0x0012_0089;
}

/// One change of a path's access list on Windows, for the account (D-F19-67).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowsEntry {
    /// The account is given `rights` on `path`, which replace its own entries there; every other
    /// entry stays. `inherit`: the files and folders inside a folder inherit them.
    Grant {
        /// The folder or file.
        path: PathBuf,
        /// The access mask ([`rights`]).
        rights: u32,
        /// Whether what is inside inherits them (a folder's only).
        inherit: bool,
    },
    /// Everything under `path`, never through a link: an entry the account owns given to the
    /// Administrators group, and each entry's list made the root's two owners' alone
    /// (D-F19-77).
    GiveBack {
        /// The tree's top.
        path: PathBuf,
    },
}

/// What one act of the plan is on Windows (D-F19-67): nothing for `Seal` (everything under a
/// system root inherits its protected list) and for the root's own `Pass` (its list keeps its
/// two owners, and the account passes it by the traverse right every account holds); a grant
/// for the others. An `Own` whose mode lets nobody search it is a file's, the secret's.
pub fn windows_entries(act: &FolderAct) -> Vec<WindowsEntry> {
    let grant = |path: &Path, rights: u32, inherit: bool| {
        vec![WindowsEntry::Grant {
            path: path.to_path_buf(),
            rights,
            inherit,
        }]
    };
    match act {
        FolderAct::Seal { .. } | FolderAct::Pass { root: true, .. } => Vec::new(),
        FolderAct::Pass { path, .. } => grant(path, rights::PASS, false),
        FolderAct::Own { path, mode } if mode & 0o100 == 0 => {
            grant(path, rights::READ_WRITE, false)
        }
        FolderAct::Own { path, .. } => grant(path, rights::MODIFY, true),
        FolderAct::Share { path } => grant(path, rights::READ_RUN, true),
        FolderAct::GiveBack { path } => vec![WindowsEntry::GiveBack { path: path.clone() }],
    }
}

/// The buffer of a service-for-user logon (D-F19-68), but for its first `header` bytes: the
/// structure the system reads, which only the caller on Windows can write. After it come the
/// account's name and its domain, each in UTF-16 without an end; the structure's two strings
/// point at them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S4uLogon {
    /// The whole buffer: `header` bytes of nought, then the two names.
    pub bytes: Vec<u8>,
    /// Where the account's name starts in it, and its length in bytes.
    pub user: (usize, u16),
    /// Where the domain starts in it, and its length in bytes.
    pub domain: (usize, u16),
}

/// The logon's buffer for `user` of `domain`, after a structure of `header` bytes (D-F19-68).
/// `None`: a name too long for the system's string (32,767 characters).
pub fn s4u_logon(header: usize, user: &str, domain: &str) -> Option<S4uLogon> {
    let wide = |text: &str| -> Option<(Vec<u8>, u16)> {
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let length = u16::try_from(bytes.len())
            .ok()
            .filter(|length| *length < u16::MAX)?;
        Some((bytes, length))
    };
    let (user_bytes, user_length) = wide(user)?;
    let (domain_bytes, domain_length) = wide(domain)?;
    let mut bytes = vec![0_u8; header];
    let user_at = bytes.len();
    bytes.extend_from_slice(&user_bytes);
    let domain_at = bytes.len();
    bytes.extend_from_slice(&domain_bytes);
    Some(S4uLogon {
        bytes,
        user: (user_at, user_length),
        domain: (domain_at, domain_length),
    })
}

/// What a give-back judges of the tree it gives back (spec F19, D-F19-69, D-F19-75, D-F19-76).
#[derive(Debug, Clone, Copy)]
pub struct OwnerCheck<'a> {
    /// What a child was given: every entry must be its user's own. `None`: no child was given
    /// another user, and nothing is judged.
    pub starts: Option<RunAs>,
    /// What was in the tree before it was the account's, each entry by its device and file
    /// number: Fire's, and not judged.
    pub before: &'a BTreeSet<(u64, u64)>,
    /// Whether an entry that fails and is a name of a file that has another name — a hard link
    /// to a file the account did not make — is taken out of its folder.
    pub unlink: bool,
}

/// What an engine's start asks of the account (D-F19-64). The real one is [`SystemAccount`];
/// the tests hand a [`RecordingAccount`]; the machine's stand-in records.
pub trait EngineAccount: Send + Sync {
    /// The account, when it exists. `Err`: the user database could not be read.
    fn find(&self) -> io::Result<Option<Account>>;

    /// Carries out one act of the plan for `account`, under the state root `root`: what the act
    /// names is reached from the root one name at a time, and no name on the way is followed
    /// (spec F19, D-F19-76). An act on anything that is not under `root` is refused.
    fn apply(&self, root: &Path, act: &FolderAct, account: &Account) -> io::Result<()>;

    /// The user and group a child is given. `None`: the child starts as Fire's own account (the
    /// machine's stand-in, which changes nothing on the machine).
    fn starts_as(&self, account: &Account) -> Option<RunAs>;

    /// Gives back what the account was given under `path`, a path under the state root `root`
    /// reached as [`apply`](Self::apply) reaches it, as [`FolderAct::GiveBack`] does, and
    /// says whether everything there passed `check` (spec F19, D-F19-69, D-F19-75, D-F19-76):
    /// on Linux and macOS each entry's user is the one a child was given, never through a
    /// link, or the entry was there before. `true` where no child was given another user, and
    /// on Windows.
    ///
    /// As written here the tree is looked at first and given back afterwards: right for an
    /// account that changes nothing on the machine — a recording one, the machine's stand-in.
    /// The system's own account does both in one walk, so that nothing can be added to the
    /// tree between the look and the give-back.
    fn give_back_checked(
        &self,
        root: &Path,
        path: &Path,
        account: &Account,
        check: &OwnerCheck<'_>,
    ) -> io::Result<bool> {
        #[cfg(unix)]
        let own = check.starts.is_none_or(|run_as| {
            let judge = modes::Judge {
                uid: run_as.uid,
                before: check.before,
                unlink: check.unlink,
            };
            modes::look(root, path, &judge).unwrap_or(false)
        });
        #[cfg(not(unix))]
        let own = {
            let _ = check;
            true
        };
        let given_back = self.apply(
            root,
            &FolderAct::GiveBack {
                path: path.to_path_buf(),
            },
            account,
        );
        // What was not the account's own is said first, whatever the give-back met.
        if !own {
            return Ok(false);
        }
        given_back.map(|()| true)
    }
}

impl<T: EngineAccount + ?Sized> EngineAccount for &T {
    fn find(&self) -> io::Result<Option<Account>> {
        (**self).find()
    }

    fn apply(&self, root: &Path, act: &FolderAct, account: &Account) -> io::Result<()> {
        (**self).apply(root, act, account)
    }

    fn starts_as(&self, account: &Account) -> Option<RunAs> {
        (**self).starts_as(account)
    }

    fn give_back_checked(
        &self,
        root: &Path,
        path: &Path,
        account: &Account,
        check: &OwnerCheck<'_>,
    ) -> io::Result<bool> {
        (**self).give_back_checked(root, path, account, check)
    }
}

/// The account a supervisor of a system root uses unless it is handed another: the one this
/// process was given ([`use_in_this_process`]), or the system's own.
static THIS_PROCESS: OnceLock<Box<dyn EngineAccount>> = OnceLock::new();

/// Makes `account` the one every supervisor of a system root in this process uses. The command
/// line calls it once, at its start, with the machine's stand-in (a debug build with
/// `FIRE_TEST_MACHINE`, F17 D-F17-73). `false`: one was given already, and it stays.
pub fn use_in_this_process(account: Box<dyn EngineAccount>) -> bool {
    THIS_PROCESS.set(account).is_ok()
}

/// The account of a system root in this process.
pub(crate) fn for_system_scope() -> &'static dyn EngineAccount {
    THIS_PROCESS
        .get()
        .map_or(&SystemAccount as &dyn EngineAccount, Box::as_ref)
}

/// The system's own account: on Linux and macOS the user database, and the owner and mode of the
/// root's entries; on Windows the account's identifier and the access lists of D-F19-67, read
/// and written through handles (D-F19-77). The account itself exists on no build machine: there
/// the acts are tried on folders of a test's own, and with the account they wait for a Windows
/// test machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemAccount;

impl EngineAccount for SystemAccount {
    fn find(&self) -> io::Result<Option<Account>> {
        #[cfg(unix)]
        {
            Ok(crate::os::unix::user(name())?.map(|(uid, gid)| Account {
                name: name().to_owned(),
                uid,
                gid,
                sid: None,
            }))
        }
        #[cfg(windows)]
        {
            Ok(crate::os::windows::account_sid(name())?.map(|sid| Account {
                name: name().to_owned(),
                uid: 0,
                gid: 0,
                sid: Some(sid),
            }))
        }
    }

    fn apply(&self, root: &Path, act: &FolderAct, account: &Account) -> io::Result<()> {
        #[cfg(unix)]
        {
            modes::apply(root, act, account)
        }
        #[cfg(windows)]
        {
            let sid = account
                .sid
                .as_deref()
                .ok_or_else(|| io::Error::other("the account has no identifier"))?;
            handles::apply(root, act, sid)
        }
    }

    fn starts_as(&self, account: &Account) -> Option<RunAs> {
        let mut groups = [None; 2];
        for (place, (_, gid)) in groups.iter_mut().zip(device_groups_of(account)) {
            *place = Some(gid);
        }
        Some(RunAs {
            uid: account.uid,
            gid: account.gid,
            name: name(),
            groups,
        })
    }

    fn give_back_checked(
        &self,
        root: &Path,
        path: &Path,
        account: &Account,
        check: &OwnerCheck<'_>,
    ) -> io::Result<bool> {
        #[cfg(unix)]
        {
            let Some(run_as) = check.starts else {
                // No child was given another user: nothing is judged.
                let given_back = FolderAct::GiveBack {
                    path: path.to_path_buf(),
                };
                return modes::apply(root, &given_back, account).map(|()| true);
            };
            // One walk: what an entry is, is read from the handle that is then given back.
            let judge = modes::Judge {
                uid: run_as.uid,
                before: check.before,
                unlink: check.unlink,
            };
            modes::give_back_checked(root, path, account, &judge)
        }
        #[cfg(windows)]
        {
            let _ = check;
            self.apply(
                root,
                &FolderAct::GiveBack {
                    path: path.to_path_buf(),
                },
                account,
            )?;
            Ok(true)
        }
    }
}

/// What an account of the engines' name is beyond its name (spec F19, D-F19-73): what decides
/// whether `fire install` may adopt one that is already there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    /// Its user id (Linux and macOS).
    pub uid: u32,
    /// The names of every group it is in, its own among them (Linux and macOS).
    pub groups: Vec<String>,
    /// Its shell, empty for the system's default (Linux and macOS).
    pub shell: Option<String>,
    /// Whether it is a member of the Administrators group, directly or through another group
    /// (Windows).
    pub administrator: bool,
}

/// What the system's account `account` is (D-F19-73): on Linux and macOS from the user database,
/// on Windows its groups. `Ok(None)`: the account is gone.
pub fn standing(account: &Account) -> io::Result<Option<Standing>> {
    #[cfg(unix)]
    {
        crate::os::unix::standing(&account.name)
    }
    #[cfg(windows)]
    {
        Ok(Some(Standing {
            administrator: crate::os::windows::administrator(&account.name)?,
            ..Standing::default()
        }))
    }
}

/// An account kept in memory, for tests: it finds what it was given, records every act, refuses
/// the act it is told to, and gives a child the user and group it was given.
#[derive(Debug, Default)]
pub struct RecordingAccount {
    /// What `find` answers.
    pub account: Option<Account>,
    /// What `starts_as` answers.
    pub starts: Option<RunAs>,
    /// The index of the act refused (counted from nought over every `apply`).
    pub refuse_at: Option<usize>,
    /// Every act asked, in order.
    pub acts: Mutex<Vec<FolderAct>>,
    /// How many times `find` was asked.
    pub found: Mutex<usize>,
}

impl RecordingAccount {
    /// Every act asked so far.
    pub fn acts(&self) -> Vec<FolderAct> {
        self.acts
            .lock()
            .map(|acts| acts.clone())
            .unwrap_or_default()
    }

    /// How many times the account was looked up.
    pub fn lookups(&self) -> usize {
        self.found.lock().map(|found| *found).unwrap_or_default()
    }
}

impl EngineAccount for RecordingAccount {
    fn find(&self) -> io::Result<Option<Account>> {
        if let Ok(mut found) = self.found.lock() {
            *found += 1;
        }
        Ok(self.account.clone())
    }

    fn apply(&self, _root: &Path, act: &FolderAct, _account: &Account) -> io::Result<()> {
        let mut acts = self
            .acts
            .lock()
            .map_err(|_| io::Error::other("the recording was poisoned"))?;
        let at = acts.len();
        acts.push(act.clone());
        if self.refuse_at == Some(at) {
            return Err(io::Error::from_raw_os_error(1));
        }
        Ok(())
    }

    fn starts_as(&self, _account: &Account) -> Option<RunAs> {
        self.starts
    }
}

/// Makes every file and folder this process creates from now on give its group and others
/// nothing (D-F19-62): the file-creation mask `077`, at system scope. Elsewhere nothing.
pub fn owner_only_files() {
    #[cfg(unix)]
    crate::os::unix::owner_only_files();
}

#[cfg(unix)]
mod modes {
    //! The acts, through handles (spec F19, D-F19-76).
    //!
    //! Nothing is looked at by its path and then changed by its path: whatever runs as the
    //! account could put a link where the entry was between the two, and the change would land
    //! on what the link names. So an act opens what it changes as itself — never through a
    //! link — reads what it is from the handle, and changes its owner and its mode through the
    //! handle. A walk goes down through the handles it holds: a folder is listed from its own
    //! handle, and each entry is opened from it by its name. A link is never opened: its own
    //! owner is changed by its name in the folder that is held, without following it, and its
    //! mode never. What cannot be opened as itself — a socket — is treated as a link is.
    //!
    //! The top of an act is reached the same way: the state root is opened once, and every name
    //! from it down to the top is opened from the folder before it, none of them followed
    //! ([`Place`]). Only the root itself is opened by its path. The folders above it are the
    //! administrator's, and a root that is a link is refused at every open of it (D-F01-54).

    use std::collections::BTreeSet;
    use std::ffi::{OsStr, OsString};
    use std::fs::{File, Metadata, Permissions};
    use std::io;
    use std::os::fd::{AsFd, BorrowedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    use std::path::{Component, Path};

    use rustix::fs::{AtFlags, CWD, Dir, Gid, Mode, OFlags, Uid};
    use rustix::io::Errno;

    use super::{Account, FolderAct};

    /// Every right of others.
    const OTHERS: u32 = 0o007;
    /// The owner's rights, and nothing else: no right of group or others, and no set-id bit.
    const OWNER: u32 = 0o700;
    /// How deep a tree is walked: one handle is held for each folder on the way down, and a tree
    /// of the account's making may be as deep as the account likes. Deeper is an error, and
    /// nothing below is changed.
    const MOST_DEPTH: usize = 256;

    /// How an entry is opened as itself: for reading, never through a link, without waiting
    /// where it is a pipe, and without taking a terminal as this process's own where it is one.
    const AS_ITSELF: OFlags = OFlags::RDONLY
        .union(OFlags::NOFOLLOW)
        .union(OFlags::NONBLOCK)
        .union(OFlags::NOCTTY)
        .union(OFlags::CLOEXEC);

    /// Where an act is with an entry when it says so to what watches it: nothing, but in the
    /// tests, which change the machine at that moment as something running as the account could.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum Moment {
        /// The entry is opened and what it is has been read; nothing of it is changed yet.
        Looked,
        /// A give-back has changed the entry's mode, and not yet its owner.
        ModeChanged,
    }

    /// What watches an act: told each moment, and the path of the entry it is about.
    type Watch<'a> = &'a mut dyn FnMut(Moment, &Path);
    /// What a walk does with each entry it meets, which is `At` its name in the folder the walk
    /// holds; it may tell of a moment of its own.
    type Each<'a> = &'a mut dyn FnMut(&Entry<'_>, At<'_>, &mut dyn FnMut(Moment)) -> io::Result<()>;

    /// Where an entry of a walk is: its name in the folder that holds it, which the walk holds.
    #[derive(Clone, Copy)]
    struct At<'a> {
        folder: BorrowedFd<'a>,
        name: &'a OsStr,
    }

    /// What a walk judges of each entry it meets, from the entry's own handle and before
    /// anything is done to it (spec F19, D-F19-69, D-F19-75): an entry passes that is the user
    /// `uid`'s or was there `before`.
    pub(super) struct Judge<'a> {
        /// The user a child was given.
        pub(super) uid: u32,
        /// What was in the tree before it was the account's, by device and file number.
        pub(super) before: &'a BTreeSet<(u64, u64)>,
        /// Whether an entry that fails and is a name of a file that has another name — a hard
        /// link to a file the account did not make — is taken out of its folder.
        pub(super) unlink: bool,
    }

    impl Judge<'_> {
        fn passes(&self, entry: &Entry<'_>) -> bool {
            entry.uid() == self.uid || self.before.contains(&entry.id())
        }
    }

    /// An entry opened as itself, with what the system says of it through the handle.
    struct Opened {
        file: File,
        metadata: Metadata,
    }

    impl Opened {
        /// Its rights, without its kind.
        fn mode(&self) -> u32 {
            self.metadata.mode() & 0o7777
        }

        fn set_mode(&self, mode: u32) -> io::Result<()> {
            self.file.set_permissions(Permissions::from_mode(mode))
        }

        fn set_owner(&self, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
            fchown(&self.file, uid, gid)
        }
    }

    /// What is not opened — a link, or what cannot be opened as itself: known by its name in the
    /// folder that is held, and by what the system says of the name itself.
    struct Named<'a> {
        folder: BorrowedFd<'a>,
        name: &'a OsStr,
        uid: u32,
        gid: u32,
        /// Its device and file number.
        id: (u64, u64),
        /// Whether its file has another name.
        linked: bool,
    }

    /// One entry of a walk.
    enum Entry<'a> {
        Opened(Opened),
        Named(Named<'a>),
    }

    impl Entry<'_> {
        fn uid(&self) -> u32 {
            match self {
                Self::Opened(opened) => opened.metadata.uid(),
                Self::Named(named) => named.uid,
            }
        }

        fn gid(&self) -> u32 {
            match self {
                Self::Opened(opened) => opened.metadata.gid(),
                Self::Named(named) => named.gid,
            }
        }

        /// Changes its own owner: through the handle, or — what is not opened — by its name in
        /// the held folder, without following it.
        fn set_owner(&self, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
            match self {
                Self::Opened(opened) => opened.set_owner(uid, gid),
                Self::Named(named) => {
                    rustix::fs::chownat(
                        named.folder,
                        named.name,
                        uid.map(Uid::from_raw),
                        gid.map(Gid::from_raw),
                        AtFlags::SYMLINK_NOFOLLOW,
                    )?;
                    Ok(())
                }
            }
        }

        /// Its device and file number: what it is, whatever it is named.
        fn id(&self) -> (u64, u64) {
            match self {
                Self::Opened(opened) => (opened.metadata.dev(), opened.metadata.ino()),
                Self::Named(named) => named.id,
            }
        }

        /// Whether it is a name of a file that has another name: a hard link. A folder has
        /// none.
        fn linked(&self) -> bool {
            match self {
                Self::Opened(opened) => !opened.metadata.is_dir() && opened.metadata.nlink() > 1,
                Self::Named(named) => named.linked,
            }
        }

        /// The folder it is, when it is one that was opened.
        fn folder(&self) -> Option<&Opened> {
            match self {
                Self::Opened(opened) if opened.metadata.is_dir() => Some(opened),
                _ => None,
            }
        }
    }

    /// Opens `name` in `folder` as itself. `None`: it is a link, or it cannot be opened as
    /// itself.
    fn open(folder: BorrowedFd<'_>, name: &OsStr) -> io::Result<Option<Opened>> {
        match rustix::fs::openat(folder, name, AS_ITSELF, Mode::empty()) {
            Ok(handle) => {
                let file = File::from(handle);
                let metadata = file.metadata()?;
                Ok(Some(Opened { file, metadata }))
            }
            // A link is refused by its own name; a socket is no file to open.
            Err(error)
                if [Errno::LOOP, Errno::MLINK, Errno::NXIO, Errno::OPNOTSUPP].contains(&error) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// `name` in `folder`, opened as itself or — a link, a socket — named.
    fn entry<'a>(folder: BorrowedFd<'a>, name: &'a OsStr) -> io::Result<Entry<'a>> {
        if let Some(opened) = open(folder, name)? {
            return Ok(Entry::Opened(opened));
        }
        let stat = rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let (id, linked) = identity(&stat);
        Ok(Entry::Named(Named {
            folder,
            name,
            uid: stat.st_uid,
            gid: stat.st_gid,
            id,
            linked,
        }))
    }

    /// The device and file number the system says of a name, as the standard library gives
    /// those of a handle, and whether the name is one of several of its file. The fields' types
    /// differ between systems, so each is cast.
    #[allow(
        clippy::unnecessary_cast,
        clippy::useless_conversion,
        clippy::cast_sign_loss,
        clippy::cast_lossless,
        clippy::cast_possible_truncation
    )]
    fn identity(stat: &rustix::fs::Stat) -> ((u64, u64), bool) {
        (
            (stat.st_dev as u64, stat.st_ino as u64),
            stat.st_nlink as u64 > 1,
        )
    }

    /// Where the top of an act is: the folder that holds it — reached from the state root's own
    /// handle one name at a time, no name on the way followed — and its name there. The state
    /// root itself is held by nothing but the working folder, and is named by its path.
    struct Place {
        holder: Option<Opened>,
        name: OsString,
    }

    impl Place {
        /// The place of `path` under the state root `root`. `Err`: `path` is not a plain path
        /// under `root`; a name on the way is a link or no folder; or one is not there (which
        /// [`gone`] says).
        fn of(root: &Path, path: &Path) -> io::Result<Self> {
            let outside = || {
                io::Error::other(format!(
                    "{} is not a path under the state root",
                    path.display()
                ))
            };
            let mut names = Vec::new();
            for part in path.strip_prefix(root).map_err(|_| outside())?.components() {
                match part {
                    Component::Normal(name) => names.push(name),
                    _ => return Err(outside()),
                }
            }
            let Some(last) = names.pop() else {
                return Ok(Self {
                    holder: None,
                    name: root.as_os_str().to_owned(),
                });
            };
            let on_the_way = |what: &str| {
                io::Error::other(format!(
                    "{}: a folder above it is {what}, and is never passed through",
                    path.display()
                ))
            };
            let mut holder = open(CWD, root.as_os_str())?.ok_or_else(|| on_the_way("a link"))?;
            for name in names {
                if !holder.metadata.is_dir() {
                    return Err(on_the_way("no folder"));
                }
                holder = open(holder.file.as_fd(), name)?.ok_or_else(|| on_the_way("a link"))?;
            }
            if !holder.metadata.is_dir() {
                return Err(on_the_way("no folder"));
            }
            Ok(Self {
                holder: Some(holder),
                name: last.to_owned(),
            })
        }

        /// The folder that holds the top.
        fn folder(&self) -> BorrowedFd<'_> {
            self.holder
                .as_ref()
                .map_or(CWD, |holder| holder.file.as_fd())
        }

        /// The top, opened as itself or named.
        fn entry(&self) -> io::Result<Entry<'_>> {
            entry(self.folder(), &self.name)
        }

        /// Where the top is.
        fn at(&self) -> At<'_> {
            At {
                folder: self.folder(),
                name: &self.name,
            }
        }

        /// The top, opened as itself. A link there is refused: it is `never` what the act is
        /// for.
        fn opened(&self, never: &'static str) -> io::Result<Opened> {
            open(self.folder(), &self.name)?.ok_or_else(|| io::Error::other(never))
        }
    }

    /// The names in `folder`, read from its own handle.
    fn names(folder: &File) -> io::Result<Vec<OsString>> {
        let mut names = Vec::new();
        for listed in Dir::read_from(folder)? {
            let listed = listed?;
            let name = OsStr::from_bytes(listed.file_name().to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    /// Whether `error` says the entry is not there.
    fn gone(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::NotFound
    }

    /// Calls `each` on everything under `folder`, which is at `path`: each entry as it was
    /// opened from the folder that holds it, never through a link, once `watch` was told it was
    /// looked at. A folder is listed after `each` has seen it, so what `each` did to it holds
    /// while it is read. An entry that has gone since its folder was listed is passed over.
    fn below(
        folder: &Opened,
        path: &Path,
        depth: usize,
        watch: Watch<'_>,
        each: Each<'_>,
    ) -> io::Result<()> {
        if depth > MOST_DEPTH {
            return Err(io::Error::other(format!(
                "{} is deeper than Fire walks a tree",
                path.display()
            )));
        }
        for name in names(&folder.file)? {
            let met = match entry(folder.file.as_fd(), &name) {
                Ok(met) => met,
                Err(error) if gone(&error) => continue,
                Err(error) => return Err(error),
            };
            let at = path.join(&name);
            let held = At {
                folder: folder.file.as_fd(),
                name: &name,
            };
            let mut tell = |moment: Moment| watch(moment, &at);
            tell(Moment::Looked);
            each(&met, held, &mut tell)?;
            if let Some(inner) = met.folder() {
                below(inner, &at, depth + 1, watch, each)?;
            }
        }
        Ok(())
    }

    /// Calls `each` on the top of the tree at `path` under the state root `root` and on
    /// everything under it, as [`below`] does. `false`: nothing is at `path`.
    fn walk(root: &Path, path: &Path, watch: Watch<'_>, each: Each<'_>) -> io::Result<bool> {
        let place = match Place::of(root, path) {
            Ok(place) => place,
            Err(error) if gone(&error) => return Ok(false),
            Err(error) => return Err(error),
        };
        let top = match place.entry() {
            Ok(top) => top,
            Err(error) if gone(&error) => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut tell = |moment: Moment| watch(moment, path);
        tell(Moment::Looked);
        each(&top, place.at(), &mut tell)?;
        if let Some(folder) = top.folder() {
            below(folder, path, 1, watch, each)?;
        }
        Ok(true)
    }

    /// The store's verified files, each by device and file number (D-F19-82): `store/blobs/`
    /// reached from the state root as an act's top is, read once, when an act first meets a
    /// file with more than one name. Only the store writes there.
    struct StoreFiles<'r> {
        root: &'r Path,
        files: Option<BTreeSet<(u64, u64)>>,
    }

    impl<'r> StoreFiles<'r> {
        const fn of(root: &'r Path) -> Self {
            Self { root, files: None }
        }

        /// Whether the entry is one of the store's files.
        fn has(&mut self, entry: &Entry<'_>) -> io::Result<bool> {
            if self.files.is_none() {
                self.files = Some(Self::read(self.root)?);
            }
            Ok(self
                .files
                .as_ref()
                .is_some_and(|files| files.contains(&entry.id())))
        }

        /// Whether an act may change `entry`: one name, or one of the store's files.
        fn may_change(&mut self, entry: &Entry<'_>) -> io::Result<bool> {
            Ok(!entry.linked() || self.has(entry)?)
        }

        fn read(root: &Path) -> io::Result<BTreeSet<(u64, u64)>> {
            let mut files = BTreeSet::new();
            let blobs = root.join("store").join("blobs");
            let folder = match Place::of(root, &blobs).and_then(|place| place.opened("a link")) {
                Ok(folder) if folder.metadata.is_dir() => folder,
                Ok(_) => return Ok(files),
                Err(error) if gone(&error) => return Ok(files),
                Err(error) => return Err(error),
            };
            for name in names(&folder.file)? {
                match open(folder.file.as_fd(), &name) {
                    Ok(Some(blob)) if blob.metadata.is_file() => {
                        files.insert((blob.metadata.dev(), blob.metadata.ino()));
                    }
                    Ok(_) => {}
                    Err(error) if gone(&error) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(files)
        }
    }

    /// Gives one entry of a tree back: what is the account's user's or group's is the
    /// administrator's again, and — where it was opened — keeps its owner's rights alone.
    ///
    /// A file with more than one name whose user is another's is taken back only when it is
    /// one of the store's files (D-F19-82): any other name reaches a file elsewhere, which is
    /// left as it is. The account's own is taken back, as every entry of its own is.
    ///
    /// The mode is changed first, while the entry is still the account's, and the owner after
    /// it: whether a change of owner by the administrator clears the set-id bits differs between
    /// systems, and no file is ever the administrator's with them. The account, still the
    /// owner in between, may set them again; so the mode is set once more when it no longer can.
    fn give_back_entry(
        entry: &Entry<'_>,
        account: &Account,
        store: &mut StoreFiles<'_>,
        tell: &mut dyn FnMut(Moment),
    ) -> io::Result<()> {
        if entry.uid() != account.uid && !store.may_change(entry)? {
            return Ok(());
        }
        if entry.uid() == account.uid || entry.gid() == account.gid {
            let opened = match entry {
                Entry::Opened(opened) => Some(opened),
                Entry::Named(_) => None,
            };
            if let Some(opened) = opened {
                opened.set_mode(opened.mode() & OWNER)?;
            }
            tell(Moment::ModeChanged);
            entry.set_owner(Some(0), Some(0))?;
            if let Some(opened) = opened {
                opened.set_mode(opened.mode() & OWNER)?;
            }
        }
        Ok(())
    }

    /// Walks the tree at `path` as a give-back does, and says whether every entry of it passed
    /// `judge` (D-F19-76).
    ///
    /// - `give`: every entry is given back to the administrator as it is met
    ///   ([`FolderAct::GiveBack`]). A folder is the administrator's again before it is listed,
    ///   so nothing that runs as the account can add to the tree behind the walk.
    /// - `judge`: each entry is judged from its own handle before anything is done to it. One
    ///   that fails and is a hard link is, where the judge says so, taken out of its folder by
    ///   its name in the folder the walk holds; nothing of the file it names is changed.
    ///
    /// With both, what an entry is, is read from the handle that is then given back: nothing
    /// can be added between the look and the give-back. What is not there has nothing to give
    /// back; looked at alone, it is an error.
    fn judged(
        root: &Path,
        path: &Path,
        give: Option<&Account>,
        judge: Option<&Judge<'_>>,
        watch: Watch<'_>,
    ) -> io::Result<bool> {
        let missing = |error: io::Error| match give {
            Some(_) if gone(&error) => Ok(true),
            _ => Err(error),
        };
        let place = match Place::of(root, path) {
            Ok(place) => place,
            Err(error) => return missing(error),
        };
        let top = match place.entry() {
            Ok(top) => top,
            Err(error) => return missing(error),
        };
        watch(Moment::Looked, path);
        let passes = |entry: &Entry<'_>| judge.is_none_or(|judge| judge.passes(entry));
        let mut own = passes(&top);
        let mut store = StoreFiles::of(root);
        let Entry::Opened(opened) = &top else {
            // A link where the top should be is given back as a link is, and never followed.
            if let Some(account) = give {
                give_back_entry(&top, account, &mut store, &mut |moment: Moment| {
                    watch(moment, path);
                })?;
            }
            return Ok(own);
        };
        if let Some(account) = give {
            // The top is the administrator's whoever held it: its mode first, as an entry's is.
            // A file with another name is so only when an entry below would be — the account's
            // own, or one of the store's; any other is a file elsewhere, left as it is
            // (D-F19-82).
            if top.uid() == account.uid || store.may_change(&top)? {
                opened.set_mode(OWNER)?;
                watch(Moment::ModeChanged, path);
                opened.set_owner(Some(0), Some(0))?;
                opened.set_mode(OWNER)?;
            }
        }
        if opened.metadata.is_dir() {
            let each: Each<'_> = &mut |entry, at, tell| {
                if !passes(entry) {
                    own = false;
                    if judge.is_some_and(|judge| judge.unlink) && entry.linked() {
                        rustix::fs::unlinkat(at.folder, at.name, AtFlags::empty())?;
                        return Ok(());
                    }
                }
                if let Some(account) = give {
                    give_back_entry(entry, account, &mut store, tell)?;
                }
                Ok(())
            };
            below(opened, path, 1, watch, each)?;
        }
        Ok(own)
    }

    pub(super) fn apply(root: &Path, act: &FolderAct, account: &Account) -> io::Result<()> {
        apply_with(root, act, account, &mut |_: Moment, _: &Path| {})
    }

    /// [`FolderAct::GiveBack`] for the tree at `path`, saying whether every entry of it passed
    /// `judge` when the walk gave it back (D-F19-76).
    pub(super) fn give_back_checked(
        root: &Path,
        path: &Path,
        account: &Account,
        judge: &Judge<'_>,
    ) -> io::Result<bool> {
        judged(
            root,
            path,
            Some(account),
            Some(judge),
            &mut |_: Moment, _: &Path| {},
        )
    }

    /// Whether every entry of the tree at `path` passes `judge`, with nothing given back: the
    /// look of an account that changes nothing on the machine. A hard link that fails is still
    /// taken out where the judge says so.
    pub(super) fn look(root: &Path, path: &Path, judge: &Judge<'_>) -> io::Result<bool> {
        judged(root, path, None, Some(judge), &mut |_: Moment, _: &Path| {})
    }

    /// Notes the tree at `top` — itself and everything under it, never through a link — by
    /// device and file number: what is there before it is the account's (D-F19-75).
    pub(super) fn note(
        root: &Path,
        top: &Path,
        noted: &mut BTreeSet<(u64, u64)>,
    ) -> io::Result<()> {
        walk(
            root,
            top,
            &mut |_: Moment, _: &Path| {},
            &mut |entry: &Entry<'_>, _: At<'_>, _: &mut dyn FnMut(Moment)| {
                noted.insert(entry.id());
                Ok(())
            },
        )?;
        Ok(())
    }

    /// [`apply`], telling `watch` each [`Moment`] of each entry. Whatever is done to the path
    /// at one of them changes nothing of what the act changes: the tests put a link there.
    fn apply_with(
        root: &Path,
        act: &FolderAct,
        account: &Account,
        watch: Watch<'_>,
    ) -> io::Result<()> {
        match act {
            FolderAct::Seal { folder } => {
                let top = match Place::of(root, folder)
                    .and_then(|place| place.opened("a link is never sealed"))
                {
                    Ok(top) => top,
                    // A folder that is not there yet has nothing to seal.
                    Err(error) if gone(&error) => return Ok(()),
                    Err(error) => return Err(error),
                };
                let mut store = StoreFiles::of(root);
                for name in names(&top.file)? {
                    let inside = match open(top.file.as_fd(), &name) {
                        Ok(Some(inside)) => Entry::Opened(inside),
                        // A link keeps its mode, and what has gone has none.
                        Ok(None) => continue,
                        Err(error) if gone(&error) => continue,
                        Err(error) => return Err(error),
                    };
                    watch(Moment::Looked, &folder.join(&name));
                    // A file with another name is left as it is, unless it is the store's
                    // (D-F19-82).
                    if !store.may_change(&inside)? {
                        continue;
                    }
                    if let Entry::Opened(inside) = &inside
                        && inside.mode() & OTHERS != 0
                    {
                        inside.set_mode(inside.mode() & !OTHERS)?;
                    }
                }
                Ok(())
            }
            FolderAct::Pass { path, .. } => {
                let top = Place::of(root, path)?.opened("a link is never passed through")?;
                watch(Moment::Looked, path);
                top.set_owner(None, Some(account.gid))?;
                top.set_mode(0o710)
            }
            FolderAct::Own { path, mode } => {
                let top = Place::of(root, path)?.opened("a link is never given to the account")?;
                if !top.metadata.is_dir() && top.metadata.nlink() > 1 {
                    return Err(io::Error::other(
                        "a file with another name is never given to the account",
                    ));
                }
                watch(Moment::Looked, path);
                top.set_owner(Some(account.uid), Some(account.gid))?;
                top.set_mode(*mode)
            }
            FolderAct::Share { path } => {
                // A tree that is not there has nothing to share.
                let mut store = StoreFiles::of(root);
                walk(
                    root,
                    path,
                    watch,
                    &mut |entry: &Entry<'_>, _: At<'_>, _: &mut dyn FnMut(Moment)| {
                        // A file with another name is left as it is, unless it is the store's
                        // (D-F19-82).
                        if !store.may_change(entry)? {
                            return Ok(());
                        }
                        entry.set_owner(None, Some(account.gid))?;
                        if let Entry::Opened(opened) = entry {
                            let mode = shared(opened.metadata.mode(), opened.metadata.is_dir());
                            if mode != opened.mode() {
                                opened.set_mode(mode)?;
                            }
                        }
                        Ok(())
                    },
                )?;
                Ok(())
            }
            FolderAct::GiveBack { path } => {
                judged(root, path, Some(account), None, watch).map(|_| ())
            }
        }
    }

    /// A mode shared with the group for reading: the owner's rights kept, the group's read where
    /// the owner reads, search or run where the owner may (always for a folder), nothing for
    /// others, no special bits.
    pub(super) const fn shared(mode: u32, folder: bool) -> u32 {
        let owner = mode & 0o700;
        let read = if owner & 0o400 != 0 { 0o040 } else { 0 };
        let pass = if folder || owner & 0o100 != 0 {
            0o010
        } else {
            0
        };
        owner | read | pass
    }

    #[cfg(test)]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    mod tests {
        //! Each act is tried with a link put where an entry was between the act's look at it and
        //! its change (D-F19-76): what the link names must stay as it is, and what was opened
        //! must be what is changed. As root in the pipeline's Linux container
        //! (`scripts/demo-m8-linux.sh container`) the account is the engines' own, so owners
        //! really change; anywhere else it is the test's own user and group, which the system
        //! lets any account give its own files.

        use std::fs;
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
        use std::path::{Path, PathBuf};

        use super::super::{Account, FolderAct};
        use super::{Judge, Moment, apply, apply_with, give_back_checked, look, note, shared};

        /// Whether the tree at `top` is all the user `uid`'s, with nothing noted before and
        /// nothing taken out.
        fn all_owned_by(root: &Path, top: &Path, uid: u32) -> std::io::Result<bool> {
            let judge = Judge {
                uid,
                before: &std::collections::BTreeSet::new(),
                unlink: false,
            };
            look(root, top, &judge)
        }

        #[test]
        fn a_shared_mode_gives_the_group_what_the_owner_reads_and_runs_and_others_nothing() {
            assert_eq!(shared(0o100_600, false), 0o640);
            assert_eq!(shared(0o100_755, false), 0o750);
            assert_eq!(shared(0o104_755, false), 0o750, "no set-user bit survives");
            assert_eq!(shared(0o040_700, true), 0o750);
            assert_eq!(shared(0o040_300, true), 0o310);
        }

        fn mode(path: &Path) -> u32 {
            fs::symlink_metadata(path).unwrap().mode() & 0o7777
        }

        fn owner(path: &Path) -> (u32, u32) {
            let metadata = fs::symlink_metadata(path).unwrap();
            (metadata.uid(), metadata.gid())
        }

        fn set(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        /// A state root of the test's for the acts, and beside it what must stay as it is: a
        /// folder and a file in it, open to others as nothing of the account's ever is.
        struct World {
            _temp: tempfile::TempDir,
            /// The state root the acts are tried under.
            root: PathBuf,
            /// The folder a link is made to name.
            kept: PathBuf,
            /// The file in it.
            kept_file: PathBuf,
            /// The account the acts are tried as.
            account: Account,
            /// Whether the test is the administrator.
            administrator: bool,
        }

        impl World {
            fn new() -> Self {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("root");
                let kept = temp.path().join("elsewhere");
                let kept_file = kept.join("kept");
                fs::create_dir(&root).unwrap();
                fs::create_dir(&kept).unwrap();
                fs::write(&kept_file, "not the account's").unwrap();
                set(&kept, 0o755);
                set(&kept_file, 0o644);
                let mine = fs::metadata(&root).unwrap();
                let administrator = mine.uid() == 0;
                let engines = if administrator {
                    crate::os::unix::user(super::super::name()).unwrap()
                } else {
                    None
                };
                if std::env::var("FIRE_DEMO_PHASE").ok().as_deref() == Some("container") {
                    assert!(
                        engines.is_some(),
                        "the container phase tries the acts as root, with the engines' account made"
                    );
                }
                let (uid, gid) = engines.unwrap_or((mine.uid(), mine.gid()));
                println!(
                    "the acts are tried as user {uid} and group {gid}; the test is user {}",
                    mine.uid()
                );
                Self {
                    _temp: temp,
                    root,
                    kept,
                    kept_file,
                    account: Account {
                        name: "engines".to_owned(),
                        uid,
                        gid,
                        sid: None,
                    },
                    administrator,
                }
            }

            /// What a link was made to name is as it was made: the test's, and open to others.
            fn kept_as_it_was(&self) {
                let mine = owner(self.root.parent().unwrap());
                assert_eq!(mode(&self.kept), 0o755);
                assert_eq!(mode(&self.kept_file), 0o644);
                assert_eq!(owner(&self.kept), mine);
                assert_eq!(owner(&self.kept_file), mine);
            }
        }

        /// Puts a link to `to` where `entry` is and keeps what was there beside it, under
        /// another name: what a process of the account's does between a look and a change.
        fn swap(entry: &Path, to: &Path) -> PathBuf {
            let mut moved = entry.as_os_str().to_owned();
            moved.push(".moved");
            let moved = PathBuf::from(moved);
            fs::rename(entry, &moved).unwrap();
            symlink(to, entry).unwrap();
            moved
        }

        /// Carries `act` out with `entry` swapped for a link to `to` between the look at it and
        /// the change, and answers where what was at `entry` is now.
        fn with_a_swap(world: &World, act: &FolderAct, entry: &Path, to: &Path) -> PathBuf {
            let mut moved = None;
            apply_with(
                &world.root,
                act,
                &world.account,
                &mut |moment: Moment, path: &Path| {
                    if moment == Moment::Looked && path == entry && moved.is_none() {
                        moved = Some(swap(entry, to));
                    }
                },
            )
            .unwrap();
            moved.expect("the act was at the entry between its look and its change")
        }

        /// `Seal` takes others' rights from what it opened in the folder, never from what a
        /// link put in an entry's place names; a link that stands in the folder keeps its mode.
        #[test]
        fn seal_changes_what_it_opened_and_never_what_a_link_names() {
            let world = World::new();
            let folder = world.root.join("services");
            let entry = folder.join("settings");
            fs::create_dir(&folder).unwrap();
            fs::write(&entry, "{}").unwrap();
            set(&entry, 0o644);
            let act = FolderAct::Seal {
                folder: folder.clone(),
            };
            let moved = with_a_swap(&world, &act, &entry, &world.kept_file);
            world.kept_as_it_was();
            assert_eq!(mode(&moved), 0o640, "what was opened lost others' rights");
            // The link now stands in the folder at the look.
            apply(&world.root, &act, &world.account).unwrap();
            world.kept_as_it_was();
        }

        /// `Pass` gives the account's group the way through what it opened, never through what
        /// a link put in its place names; a link that stands there is refused.
        #[test]
        fn pass_changes_what_it_opened_and_never_what_a_link_names() {
            let world = World::new();
            let path = world.root.join("services");
            fs::create_dir(&path).unwrap();
            let act = FolderAct::Pass {
                path: path.clone(),
                root: false,
            };
            let moved = with_a_swap(&world, &act, &path, &world.kept);
            world.kept_as_it_was();
            assert_eq!(mode(&moved), 0o710);
            assert_eq!(owner(&moved).1, world.account.gid);
            let refused = apply(&world.root, &act, &world.account);
            assert!(refused.is_err(), "a link is refused");
            world.kept_as_it_was();
        }

        /// `Own` gives the account what it opened, never what a link put in its place names —
        /// the folder of a step's environment inside a folder that is already the account's
        /// (D-F19-69); a link that stands there is refused.
        #[test]
        fn own_gives_what_it_opened_and_never_what_a_link_names() {
            let world = World::new();
            let path = world.root.join("home");
            fs::create_dir(&path).unwrap();
            let act = FolderAct::Own {
                path: path.clone(),
                mode: 0o700,
            };
            let moved = with_a_swap(&world, &act, &path, &world.kept);
            world.kept_as_it_was();
            assert_eq!(mode(&moved), 0o700);
            assert_eq!(owner(&moved), (world.account.uid, world.account.gid));
            let refused = apply(&world.root, &act, &world.account).unwrap_err();
            assert!(refused.to_string().contains("a link is never given"));
            world.kept_as_it_was();
        }

        /// `Share` shares what it opened and goes on below it, never below what a link put in a
        /// folder's place names; a link that stands in the tree gets the account's group
        /// itself, and what it names nothing.
        #[test]
        fn share_changes_what_it_opened_and_never_what_a_link_names() {
            let world = World::new();
            let top = world.root.join("models");
            let inner = top.join("box");
            fs::create_dir_all(&inner).unwrap();
            fs::write(inner.join("m.gguf"), "a model").unwrap();
            set(&inner, 0o700);
            set(&inner.join("m.gguf"), 0o600);
            let act = FolderAct::Share { path: top.clone() };
            let moved = with_a_swap(&world, &act, &inner, &world.kept);
            world.kept_as_it_was();
            // What was opened is shared, and so is what is in it: the walk went on through the
            // handle it held, not through the name.
            assert_eq!(mode(&moved), 0o750);
            assert_eq!(mode(&moved.join("m.gguf")), 0o640);
            assert_eq!(owner(&moved.join("m.gguf")).1, world.account.gid);
            // The link now stands in the tree at the look.
            apply(&world.root, &act, &world.account).unwrap();
            world.kept_as_it_was();
            assert_eq!(owner(&inner).1, world.account.gid, "the link's own group");
        }

        /// `GiveBack` gives back what it opened, never what a link put in an entry's place
        /// names. Giving to the administrator needs one: as anyone else the system refuses at
        /// the top, and nothing below it is changed.
        #[test]
        fn give_back_changes_what_it_opened_and_never_what_a_link_names() {
            let world = World::new();
            let account = &world.account;
            let top = world.root.join("step");
            let inner = top.join("home");
            let made = inner.join("made");
            fs::create_dir_all(&inner).unwrap();
            fs::write(&made, "by the account").unwrap();
            set(&inner, 0o755);
            set(&made, 0o644);
            let act = FolderAct::GiveBack { path: top.clone() };
            if !world.administrator {
                let refused = apply(&world.root, &act, account).unwrap_err();
                assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
                world.kept_as_it_was();
                assert_eq!(mode(&inner), 0o755);
                assert_eq!(mode(&made), 0o644);
                return;
            }
            // The tree is the account's, as a step's folder is while its program runs — and so
            // is what the link will name, so that being left alone shows.
            for path in [&top, &inner, &made, &world.kept, &world.kept_file] {
                chown(path, Some(account.uid), Some(account.gid)).unwrap();
            }
            let moved = with_a_swap(&world, &act, &made, &world.kept_file);
            assert_eq!(owner(&world.kept_file), (account.uid, account.gid));
            assert_eq!(owner(&world.kept), (account.uid, account.gid));
            assert_eq!(mode(&world.kept_file), 0o644);
            assert_eq!(mode(&world.kept), 0o755);
            // What was opened is the administrator's, with nothing for group and others.
            assert_eq!(owner(&moved), (0, 0));
            assert_eq!(mode(&moved), 0o600);
            assert_eq!(owner(&top), (0, 0));
            assert_eq!(mode(&top), 0o700);
            assert_eq!(owner(&inner), (0, 0));
            assert_eq!(mode(&inner), 0o700);
            // The link now stands in the tree at the look.
            apply(&world.root, &act, account).unwrap();
            assert_eq!(owner(&world.kept_file), (account.uid, account.gid));
            assert_eq!(mode(&world.kept_file), 0o644);
        }

        /// A file given back is never the administrator's with a set-id bit: its mode is changed
        /// while it is still the account's, its owner after it, and what the account sets again
        /// in between — it is still the owner then — is taken away once it no longer can. As the
        /// administrator, who alone can give a file away.
        #[test]
        fn a_file_given_back_never_carries_a_set_id_bit_to_the_administrator() {
            let world = World::new();
            if !world.administrator {
                println!("giving to the administrator needs one: nothing is tried");
                return;
            }
            let account = &world.account;
            let top = world.root.join("step");
            let made = top.join("made");
            fs::create_dir(&top).unwrap();
            fs::write(&made, "#!").unwrap();
            for path in [&top, &made] {
                chown(path, Some(account.uid), Some(account.gid)).unwrap();
            }
            // After the change of owner, which may clear the bits by itself.
            set(&top, 0o2755);
            set(&made, 0o6755);
            let mut seen = Vec::new();
            let act = FolderAct::GiveBack { path: top.clone() };
            apply_with(
                &world.root,
                &act,
                account,
                &mut |moment: Moment, path: &Path| {
                    if moment == Moment::ModeChanged {
                        // The mode is changed and the entry is still the account's: there is no
                        // bit to carry over.
                        seen.push((path.to_path_buf(), mode(path), owner(path)));
                        // What its owner may still do: set them again.
                        set(path, 0o6755);
                    }
                },
            )
            .unwrap();
            let still_its_own = (account.uid, account.gid);
            assert_eq!(
                seen,
                [
                    (top.clone(), 0o700, still_its_own),
                    (made.clone(), 0o700, still_its_own)
                ]
            );
            for path in [&top, &made] {
                assert_eq!(owner(path), (0, 0));
                assert_eq!(
                    mode(path),
                    0o700,
                    "no set-id bit, and nothing set in between"
                );
            }
        }

        /// The top of an act is reached from the state root one name at a time, and no name on
        /// the way is followed: with a link one level above a top every act is refused, and what
        /// the link leads to is as it was. A top outside the state root is refused too.
        #[test]
        fn a_link_above_the_top_of_an_act_is_never_passed_through() {
            let world = World::new();
            let account = &world.account;
            // A folder of Fire's is a link to a folder elsewhere, which holds what an act names.
            let reached = world.kept.join("home");
            fs::create_dir(&reached).unwrap();
            fs::write(reached.join("made"), "x").unwrap();
            set(&reached, 0o755);
            set(&reached.join("made"), 0o644);
            symlink(&world.kept, world.root.join("services")).unwrap();
            let top = world.root.join("services/home");
            assert!(
                top.join("made").is_file(),
                "by its path the link leads there"
            );
            let as_it_was = || {
                world.kept_as_it_was();
                assert_eq!(mode(&reached), 0o755);
                assert_eq!(mode(&reached.join("made")), 0o644);
                assert_eq!(owner(&reached), owner(&world.kept));
                assert_eq!(owner(&reached.join("made")), owner(&world.kept));
            };
            let acts = [
                FolderAct::Seal {
                    folder: top.clone(),
                },
                FolderAct::Pass {
                    path: top.clone(),
                    root: false,
                },
                FolderAct::Own {
                    path: top.clone(),
                    mode: 0o700,
                },
                FolderAct::Share { path: top.clone() },
                FolderAct::GiveBack { path: top.clone() },
            ];
            for act in &acts {
                let refused = apply(&world.root, act, account).unwrap_err();
                assert!(
                    refused.to_string().contains("a folder above it is a link"),
                    "{act:?}: {refused}"
                );
                as_it_was();
            }
            let mine = owner(&world.root).0;
            assert!(all_owned_by(&world.root, &top, mine).is_err());
            // What is not under the state root is no act's to change.
            let outside = FolderAct::Own {
                path: reached.clone(),
                mode: 0o700,
            };
            let refused = apply(&world.root, &outside, account).unwrap_err();
            assert!(
                refused
                    .to_string()
                    .contains("not a path under the state root")
            );
            as_it_was();
        }

        /// A-F19-46 (D-F19-82), as the test's own account: a file with more than one name is
        /// changed by a share only when it is one of the store's files — a blob of the store,
        /// shared under both its names — and any other keeps its mode wherever its other name
        /// is; a seal leaves such a file as it is too; `Own` refuses one as its top.
        #[test]
        fn a_file_with_another_name_is_changed_only_when_it_is_the_stores() {
            let world = World::new();
            let blobs = world.root.join("store/blobs");
            fs::create_dir_all(&blobs).unwrap();
            fs::write(blobs.join("aa11"), "a model").unwrap();
            set(&blobs.join("aa11"), 0o600);
            let models = world.root.join("models");
            fs::create_dir_all(models.join("linked")).unwrap();
            fs::hard_link(blobs.join("aa11"), models.join("linked/model.bin")).unwrap();
            fs::hard_link(&world.kept_file, models.join("linked/elsewhere")).unwrap();
            fs::write(models.join("linked/own"), "one name").unwrap();
            set(&models.join("linked/own"), 0o600);
            apply(
                &world.root,
                &FolderAct::Share {
                    path: models.clone(),
                },
                &world.account,
            )
            .unwrap();
            assert_eq!(
                mode(&blobs.join("aa11")),
                0o640,
                "the store's, by either name"
            );
            assert_eq!(mode(&models.join("linked/own")), 0o640);
            world.kept_as_it_was();

            // A seal of a folder holding such a file leaves it, whatever others may do with it.
            let services = world.root.join("services");
            fs::create_dir(&services).unwrap();
            fs::hard_link(&world.kept_file, services.join("linked")).unwrap();
            apply(
                &world.root,
                &FolderAct::Seal {
                    folder: services.clone(),
                },
                &world.account,
            )
            .unwrap();
            world.kept_as_it_was();

            // `Own` of such a file is refused.
            let refused = apply(
                &world.root,
                &FolderAct::Own {
                    path: services.join("linked"),
                    mode: 0o600,
                },
                &world.account,
            )
            .unwrap_err();
            assert!(
                refused.to_string().contains("a file with another name"),
                "{refused}"
            );
            world.kept_as_it_was();
        }

        /// A-F19-46 (D-F19-82), as the administrator with the engines' account: a step's
        /// folder holding a name of a file elsewhere that is the administrator's and the
        /// account's group's is given back, and that file keeps its owner, its group and its
        /// mode; so does it named as the top of a give-back. The account's own file with
        /// another name, as the top, is taken back. A blob of the store, shared to the account
        /// and linked into a built folder, is the administrator's alone again once the root is
        /// given back, and once its built folder's name is, as the top.
        #[test]
        fn a_give_back_takes_a_file_with_another_name_only_when_it_is_the_accounts_or_the_stores() {
            let world = World::new();
            if !world.administrator || world.account.uid == 0 {
                println!("giving back to the administrator needs one: nothing is tried");
                return;
            }
            let account = &world.account;
            // A file elsewhere, the administrator's and the account's group's, as a shared file
            // of Fire's is.
            chown(&world.kept_file, Some(0), Some(account.gid)).unwrap();
            set(&world.kept_file, 0o640);
            let step = world.root.join("tmp/run_1-4");
            fs::create_dir_all(&step).unwrap();
            fs::hard_link(&world.kept_file, step.join("linked")).unwrap();
            chown(&step, Some(account.uid), Some(account.gid)).unwrap();
            apply(
                &world.root,
                &FolderAct::GiveBack { path: step.clone() },
                account,
            )
            .unwrap();
            assert_eq!(owner(&world.kept_file), (0, account.gid));
            assert_eq!(mode(&world.kept_file), 0o640);
            assert_eq!(owner(&step), (0, 0));

            // The same file named where a step's folder was, as the top of a give-back: left
            // as it is too.
            let top = world.root.join("tmp/run_1-5");
            fs::hard_link(&world.kept_file, &top).unwrap();
            apply(
                &world.root,
                &FolderAct::GiveBack { path: top.clone() },
                account,
            )
            .unwrap();
            assert_eq!(owner(&world.kept_file), (0, account.gid));
            assert_eq!(mode(&world.kept_file), 0o640);

            // The account's own file with another name, as the top: taken back, as the
            // account's own is.
            let its_own = world.root.join("tmp/its-own");
            fs::write(&its_own, "the account's").unwrap();
            chown(&its_own, Some(account.uid), Some(account.gid)).unwrap();
            set(&its_own, 0o640);
            let named_again = world.root.join("tmp/run_1-6");
            fs::hard_link(&its_own, &named_again).unwrap();
            apply(
                &world.root,
                &FolderAct::GiveBack {
                    path: named_again.clone(),
                },
                account,
            )
            .unwrap();
            assert_eq!(owner(&its_own), (0, 0));
            assert_eq!(mode(&its_own) & 0o077, 0);

            // The store's blob, shared and linked into a built folder: taken back with the root.
            let blobs = world.root.join("store/blobs");
            let built = world.root.join("store/folders/f1");
            fs::create_dir_all(&blobs).unwrap();
            fs::create_dir_all(&built).unwrap();
            fs::write(blobs.join("aa11"), "a model").unwrap();
            fs::hard_link(blobs.join("aa11"), built.join("weights")).unwrap();
            chown(blobs.join("aa11"), Some(0), Some(account.gid)).unwrap();
            set(&blobs.join("aa11"), 0o640);
            apply(
                &world.root,
                &FolderAct::GiveBack {
                    path: world.root.clone(),
                },
                account,
            )
            .unwrap();
            assert_eq!(owner(&blobs.join("aa11")), (0, 0));
            assert_eq!(mode(&blobs.join("aa11")), 0o600);
            // What lies outside the root is as it was.
            assert_eq!(owner(&world.kept_file), (0, account.gid));

            // The blob shared again, and given back by its built folder's name as the top.
            chown(blobs.join("aa11"), Some(0), Some(account.gid)).unwrap();
            set(&blobs.join("aa11"), 0o640);
            apply(
                &world.root,
                &FolderAct::GiveBack {
                    path: built.join("weights"),
                },
                account,
            )
            .unwrap();
            assert_eq!(owner(&blobs.join("aa11")), (0, 0));
            assert_eq!(mode(&blobs.join("aa11")) & 0o077, 0);
        }

        /// D-F19-75, D-F19-76, with the system's own account: a `container` step's writable
        /// folder inside another is given back by the outer folder's walk and by no second one,
        /// so what the account wrote through the inner mount passes and is the administrator's
        /// afterwards. As the administrator with the engines' account — the container phase.
        #[test]
        fn a_nested_writable_folder_passes_with_the_systems_own_account() {
            use fire_state::{RelPath, StateDir, StateLock};

            use super::super::{StepAccount, SystemAccount};

            let world = World::new();
            if !world.administrator || world.account.uid == 0 {
                println!(
                    "the system's own account gives back as the administrator: nothing is tried"
                );
                return;
            }
            // A system root is its owner's alone.
            set(&world.root, 0o700);
            fire_state::layout::init_guarded(
                &world.root,
                &fire_state::InitOptions {
                    scope: fire_types::InstallScope::System,
                    version: "0.0.0".to_owned(),
                    channel: fire_types::Channel::Edge,
                },
                Some(&fire_state::FakeGuard::default()),
            )
            .unwrap();
            let dir = StateDir::new(&world.root);
            let lock = StateLock::acquire(&world.root, "test", "0").unwrap();
            let writable = [
                RelPath::new("work/out").unwrap(),
                RelPath::new("work/out/child").unwrap(),
            ];
            let step = StepAccount::for_mounts_with(&SystemAccount, &dir, &lock, &writable, &[])
                .unwrap()
                .expect("a system root, and the account gives a child its ids");
            let outer = world.root.join("work/out");
            let inner = outer.join("child");
            let account = (world.account.uid, world.account.gid);
            assert_eq!(owner(&outer), account);
            assert_eq!(owner(&inner), account);
            // What a container as the account writes through the inner mount.
            let made = inner.join("made");
            fs::write(&made, "by the container").unwrap();
            chown(&made, Some(account.0), Some(account.1)).unwrap();
            assert!(step.give_back_checked().unwrap(), "its own output passes");
            for path in [&outer, &inner, &made] {
                assert_eq!(owner(path), (0, 0));
            }
        }

        /// The owner check reads each entry's owner from what it opened, and a link's from the
        /// link itself: a tree is the user's own with a link in it to a file that is not.
        #[test]
        fn the_owner_check_never_reads_what_a_link_names() {
            let world = World::new();
            let top = world.root.join("built");
            fs::create_dir(&top).unwrap();
            fs::write(top.join("made"), "x").unwrap();
            symlink(&world.kept_file, top.join("link")).unwrap();
            let mine = owner(&top).0;
            assert!(all_owned_by(&world.root, &top, mine).unwrap());
            assert!(!all_owned_by(&world.root, &top, mine.wrapping_add(1)).unwrap());
            assert!(all_owned_by(&world.root, &world.root.join("absent"), mine).is_err());
            world.kept_as_it_was();
        }

        /// D-F19-75, D-F19-76: a tree is judged as it is walked — what was there before passes,
        /// what is the user's passes, and a hard link to a file elsewhere that is neither fails
        /// and is taken out of its folder by its name there, the file it names untouched. As the
        /// administrator with the engines' account the tree is given back in the same walk; as
        /// anyone else it is looked at, against a user that is not the test's.
        #[test]
        fn a_tree_is_judged_as_it_is_walked_and_a_hard_link_to_a_file_elsewhere_is_taken_out() {
            let world = World::new();
            let account = &world.account;
            let top = world.root.join("out");
            let there = top.join("there");
            fs::create_dir_all(top.join("made")).unwrap();
            fs::write(&there, "before the step").unwrap();
            set(&there, 0o644);
            let mut before = std::collections::BTreeSet::new();
            note(&world.root, &top, &mut before).unwrap();
            assert_eq!(before.len(), 3, "the folder, the folder in it and the file");
            // A user the test is not: the account where the test is another, else the next one.
            let mine = owner(&top).0;
            let uid = if account.uid == mine {
                mine.wrapping_add(1)
            } else {
                account.uid
            };
            let judge = |unlink: bool| Judge {
                uid,
                before: &before,
                unlink,
            };
            // What was there before passes, whoever's it is.
            assert!(look(&world.root, &top, &judge(true)).unwrap());
            // A hard link to a file elsewhere, and a file with one name, appear.
            let linked = top.join("made/linked");
            let single = top.join("made/single");
            fs::hard_link(&world.kept_file, &linked).unwrap();
            fs::write(&single, "one name").unwrap();
            // Looked at without taking anything out, both are still there.
            assert!(!look(&world.root, &top, &judge(false)).unwrap());
            assert!(linked.exists() && single.exists());
            let passed = if world.administrator {
                give_back_checked(&world.root, &top, account, &judge(true)).unwrap()
            } else {
                look(&world.root, &top, &judge(true)).unwrap()
            };
            assert!(!passed);
            assert!(!linked.exists(), "the hard link is out of the folder");
            world.kept_as_it_was();
            assert_eq!(
                fs::read_to_string(&world.kept_file).unwrap(),
                "not the account's"
            );
            assert!(single.is_file(), "a file with no other name stays");
            assert!(there.is_file());
            if world.administrator {
                assert_eq!(owner(&top), (0, 0));
                assert_eq!(mode(&top), 0o700);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(rel: &str) -> RelPath {
        RelPath::new(rel).unwrap()
    }

    /// D-F10-122: the folder an instance's program may write is the account's own, as the
    /// secret's file is, and nothing else of the plan changes.
    #[test]
    fn the_plan_gives_the_account_the_folder_its_program_may_write() {
        let root = Path::new("/var/lib/ever-fire");
        let instance = folder("services/7");
        let state = folder("services/7/state");
        let without = plan(root, &instance, System::Linux, None, None);
        let with = plan(root, &instance, System::Linux, None, Some(&state));
        let own = FolderAct::Own {
            path: root.join("services/7/state"),
            mode: 0o700,
        };
        assert!(!without.contains(&own));
        assert!(with.contains(&own));
        assert_eq!(with.len(), without.len() + 1);
    }

    /// A-F19-42 (D-F19-79): what a start hands the engine to read — a model's blob in the store
    /// — is shared, the folders above it sealed and passed, each once and outermost first; what
    /// lies in a tree the instance's plan shares whole gets no act, and nothing else of the
    /// store is named. A read that lies where Fire hands an engine nothing is refused, and
    /// with it the whole plan.
    // One table of what is handed over and what is refused, read as one.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn the_plan_for_what_a_start_hands_the_engine_shares_it_and_nothing_beside_it() {
        let root = Path::new("/var/lib/ever-fire");
        let at = |rel: &str| root.join(rel);
        let seal = |rel: &str| FolderAct::Seal { folder: at(rel) };
        let pass = |rel: &str| FolderAct::Pass {
            path: at(rel),
            root: false,
        };
        let share = |rel: &str| FolderAct::Share { path: at(rel) };
        let reads_plan = |root: &Path, reads: &[RelPath]| super::reads_plan(root, reads).unwrap();
        assert_eq!(
            reads_plan(root, &[folder("store/blobs/aa11")]),
            vec![
                seal("store"),
                seal("store/blobs"),
                pass("store"),
                pass("store/blobs"),
                share("store/blobs/aa11"),
            ]
        );
        // Two blobs, one of them named twice, and a file deeper elsewhere: each folder once.
        assert_eq!(
            reads_plan(
                root,
                &[
                    folder("store/blobs/aa11"),
                    folder("store/blobs/bb22"),
                    folder("store/blobs/aa11"),
                    folder("envs/e/lib/site.txt"),
                ]
            ),
            vec![
                seal("store"),
                seal("store/blobs"),
                seal("envs"),
                seal("envs/e"),
                seal("envs/e/lib"),
                pass("store"),
                pass("store/blobs"),
                pass("envs"),
                pass("envs/e"),
                pass("envs/e/lib"),
                share("store/blobs/aa11"),
                share("store/blobs/bb22"),
                share("envs/e/lib/site.txt"),
            ]
        );
        // Inside a tree the instance's plan shares whole: nothing more.
        assert_eq!(
            reads_plan(
                root,
                &[
                    folder("engines/standin/notes.txt"),
                    folder("models/m.gguf"),
                    folder("models"),
                ]
            ),
            vec![]
        );
        // An environment handed over whole: its share, and nothing above it to pass.
        assert_eq!(reads_plan(root, &[folder("envs")]), vec![share("envs")]);
        // A folder the store built, and a file in one: the folder is a tree, and one share of
        // it reaches what is in it; a file in it is reached through the folders above it.
        assert_eq!(
            reads_plan(root, &[folder("store/folders/f1")]),
            vec![
                seal("store"),
                seal("store/folders"),
                pass("store"),
                pass("store/folders"),
                share("store/folders/f1"),
            ]
        );
        assert_eq!(
            reads_plan(root, &[folder("store/folders/f1/unet/weights")]),
            vec![
                seal("store"),
                seal("store/folders"),
                seal("store/folders/f1"),
                seal("store/folders/f1/unet"),
                pass("store"),
                pass("store/folders"),
                pass("store/folders/f1"),
                pass("store/folders/f1/unet"),
                share("store/folders/f1/unet/weights"),
            ]
        );
        assert_eq!(reads_plan(root, &[]), vec![]);
        // Anywhere else Fire hands an engine nothing, and the plan is refused with the read:
        // the settings and the secrets, a run's records, another part of the store, the store
        // and its folder of files themselves, a file directly under the root, and a folder
        // whose name only begins like a shared tree's.
        for refused in [
            "secrets.json",
            "admin.token",
            "config.json",
            "ownership.jsonl",
            "runs/run_1/log",
            "services/7/service.json",
            "store/other/aa11",
            "store/refs/aa11",
            "store/index.json",
            "store",
            "store/blobs",
            "store/folders",
            "notes.txt",
            "models-old/m.gguf",
            "storefront/blobs/aa11",
        ] {
            assert_eq!(
                super::reads_plan(root, &[folder(refused)]),
                Err(folder(refused)),
                "{refused}"
            );
            // One such read among others refuses all of them: nothing is planned.
            assert_eq!(
                super::reads_plan(root, &[folder("store/blobs/aa11"), folder(refused)]),
                Err(folder(refused)),
                "{refused}"
            );
        }
        // On Windows: nothing for the seals, the pass-through entry on each folder alone, read
        // and run on the file (D-F19-67).
        let entries: Vec<WindowsEntry> = reads_plan(root, &[folder("store/blobs/aa11")])
            .iter()
            .flat_map(windows_entries)
            .collect();
        let grant = |rel: &str, rights: u32, inherit: bool| WindowsEntry::Grant {
            path: at(rel),
            rights,
            inherit,
        };
        assert_eq!(
            entries,
            vec![
                grant("store", rights::PASS, false),
                grant("store/blobs", rights::PASS, false),
                grant("store/blobs/aa11", rights::READ_RUN, true),
            ]
        );
    }

    /// A-F19-23: the plan for an instance — what others lose, what is passed through, what is the
    /// account's own and what is shared — and nothing else named.
    #[test]
    fn the_plan_names_what_an_engine_may_reach_and_nothing_else() {
        let root = Path::new("/var/lib/ever-fire");
        let instance = folder("services/7");
        let key = folder("services/7/upstream.key");
        let acts = plan(root, &instance, System::Linux, Some(&key), None);
        let at = |rel: &str| root.join(rel);
        assert_eq!(
            acts,
            vec![
                FolderAct::Seal {
                    folder: root.to_path_buf()
                },
                FolderAct::Seal {
                    folder: at("services")
                },
                FolderAct::Seal {
                    folder: at("services/7")
                },
                FolderAct::Pass {
                    path: root.to_path_buf(),
                    root: true
                },
                FolderAct::Pass {
                    path: at("services"),
                    root: false
                },
                FolderAct::Pass {
                    path: at("services/7"),
                    root: false
                },
                FolderAct::Own {
                    path: at("services/7/home"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("services/7/cache"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("services/7/config"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("services/7/data"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("services/7/tmp"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("services/7/upstream.key"),
                    mode: 0o600
                },
                FolderAct::Share {
                    path: at("engines")
                },
                FolderAct::Share { path: at("models") },
            ]
        );
        // Fire's records are named by no act.
        for record in ["service.json", "pid.json", "logs"] {
            assert!(
                !acts.iter().any(|act| match act {
                    FolderAct::Own { path, .. } | FolderAct::Pass { path, .. } => {
                        path.ends_with(record)
                    }
                    _ => false,
                }),
                "{record}"
            );
        }
        // macOS has two folders; without a key file there is no act for one.
        let mac = plan(root, &instance, System::Macos, None, None);
        let owned: Vec<&FolderAct> = mac
            .iter()
            .filter(|act| matches!(act, FolderAct::Own { .. }))
            .collect();
        assert_eq!(owned.len(), 2, "{mac:?}");
        // Windows' application data is inside its home, and is the account's through it.
        let windows = plan(root, &instance, System::Windows, None, None);
        assert_eq!(
            windows
                .iter()
                .filter(|act| matches!(act, FolderAct::Own { .. }))
                .count(),
            2,
            "{windows:?}"
        );
    }

    /// The recording account records, refuses where told, and the real one finds nothing where
    /// no such account exists (every build machine).
    #[test]
    fn the_recording_account_records_and_refuses_where_told() {
        let recording = RecordingAccount {
            account: Some(Account {
                name: "test".to_owned(),
                uid: 1,
                gid: 1,
                sid: None,
            }),
            refuse_at: Some(1),
            ..RecordingAccount::default()
        };
        let account = recording.find().unwrap().unwrap();
        let act = FolderAct::Seal {
            folder: PathBuf::from("x"),
        };
        let root = Path::new("root");
        recording.apply(root, &act, &account).unwrap();
        assert!(recording.apply(root, &act, &account).is_err());
        assert_eq!(recording.acts().len(), 2);
        assert_eq!(recording.lookups(), 1);
        assert_eq!(name_on(System::Linux), "ever-fire");
        assert_eq!(name_on(System::Macos), "_everfire");
        assert_eq!(name_on(System::Windows), "EverFireEngine");
        // The system's own account gives a child its ids and its name, which Windows logs on.
        let starts = SystemAccount.starts_as(&account).unwrap();
        assert_eq!((starts.uid, starts.gid, starts.name), (1, 1, name()));
        // An account the user database does not know is in no device group.
        assert_eq!(starts.group_ids(), Vec::<u32>::new());
    }

    /// A-F19-31 (D-F19-69): the plan for a step's folder — the root and `tmp/` passed, the
    /// step's folder and its environment's folders the account's own, the engines, the models
    /// and the files it is handed shared for reading; nothing of the runs or the settings.
    #[test]
    fn a_steps_plan_gives_the_account_its_folder_and_shares_what_it_reads() {
        let root = Path::new("/var/lib/ever-fire");
        let at = |rel: &str| root.join(rel);
        let lock = folder("tmp/run_1-4.lock");
        let acts = step_plan(root, &folder("tmp/run_1-4"), System::Macos, &[lock]);
        assert_eq!(
            acts,
            vec![
                FolderAct::Seal {
                    folder: root.to_path_buf()
                },
                FolderAct::Seal { folder: at("tmp") },
                FolderAct::Pass {
                    path: root.to_path_buf(),
                    root: true
                },
                FolderAct::Pass {
                    path: at("tmp"),
                    root: false
                },
                // The environment's folders first: none is given while the folder that holds
                // it is already the account's (D-F19-76).
                FolderAct::Own {
                    path: at("tmp/run_1-4/home"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("tmp/run_1-4/tmp"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: at("tmp/run_1-4"),
                    mode: 0o700
                },
                FolderAct::Share {
                    path: at("engines")
                },
                FolderAct::Share { path: at("models") },
                FolderAct::Share {
                    path: at("tmp/run_1-4.lock")
                },
            ]
        );
        // On Windows the application data inside the home is the account's through it, and the
        // root's own list is left as it is.
        let windows = step_plan(root, &folder("tmp/run_1-4"), System::Windows, &[]);
        let owned = windows
            .iter()
            .filter(|act| matches!(act, FolderAct::Own { .. }))
            .count();
        assert_eq!(owned, 3, "{windows:?}");
        assert!(
            windows
                .iter()
                .flat_map(windows_entries)
                .all(|entry| !matches!(entry, WindowsEntry::Grant { path, .. } if path == root))
        );
    }

    /// A-F19-50 (D-F19-87): a root whose install record cannot be read is not taken as one of a
    /// single person: a step there is refused, and nothing is done to the root.
    #[test]
    fn a_step_at_a_root_whose_record_cannot_be_read_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join(fire_state::layout::files::INSTALL),
            "{ not a record",
        )
        .unwrap();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let rel = folder("tmp/run_1-4");
        let recording = RecordingAccount::default();
        let step = StepAccount::prepare_with(&recording, &dir, &lock, &rel, &StepReads::default());
        assert!(step.is_err(), "an unread record is an error");
        let mounts = StepAccount::for_mounts_with(&recording, &dir, &lock, &[rel], &[]);
        assert!(mounts.is_err());
        assert_eq!(recording.lookups(), 0);
        assert!(!root.join("tmp/run_1-4").exists());
    }

    /// A-F19-49 (D-F19-86): at a root of the whole machine, a step and a container's mounts with
    /// no account on the machine are refused, naming the command that makes it, and nothing is
    /// done to the root.
    #[test]
    fn a_step_of_the_whole_machine_without_the_account_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let rel = folder("tmp/run_1-4");
        let recording = RecordingAccount::default();
        let Err(refused) =
            StepAccount::prepare_with(&recording, &dir, &lock, &rel, &StepReads::default())
        else {
            panic!("a step without the account is refused");
        };
        assert!(
            refused.to_string().contains("fire install --scope system"),
            "{refused}"
        );
        let mounts = StepAccount::for_mounts_with(&recording, &dir, &lock, &[rel], &[]);
        assert!(mounts.is_err());
        assert_eq!(recording.acts(), vec![]);
        assert!(!root.join("tmp/run_1-4").exists());
    }

    /// A-F19-31: over a recording account, a step's folder is made with the environment's
    /// folders, the plan carried out in order and the folder given back; a root without an
    /// install record reads no account.
    #[test]
    fn a_step_over_a_recording_account_is_given_its_folder_and_gives_it_back() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let rel = folder("tmp/run_1-4");
        let recording = RecordingAccount {
            account: Some(Account {
                name: "engines".to_owned(),
                uid: 7,
                gid: 7,
                sid: None,
            }),
            starts: Some(RunAs {
                uid: 7,
                gid: 7,
                name: "engines",
                groups: [None; 2],
            }),
            ..RecordingAccount::default()
        };
        {
            let dir = StateDir::new(root);
            let lock = StateLock::acquire(root, "test", "0").unwrap();
            assert!(
                StepAccount::prepare_with(&recording, &dir, &lock, &rel, &StepReads::default())
                    .unwrap()
                    .is_none(),
                "no install record: user scope"
            );
            assert_eq!(recording.lookups(), 0);
        }
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let step = StepAccount::prepare_with(&recording, &dir, &lock, &rel, &StepReads::default())
            .unwrap()
            .unwrap();
        assert_eq!(step.name(), "engines");
        assert_eq!(step.run_as().map(|run_as| run_as.uid), Some(7));
        for (_, inside) in System::HOST.folders() {
            assert!(root.join("tmp/run_1-4").join(inside).is_dir(), "{inside}");
        }
        assert_eq!(
            recording.acts(),
            step_plan(dir.root(), &rel, System::HOST, &[])
        );
        step.give_back().unwrap();
        assert_eq!(
            recording.acts().last(),
            Some(&FolderAct::GiveBack {
                path: root.join("tmp/run_1-4")
            })
        );
    }

    /// A-F19-44 (D-F19-80): what a step's values name is shared after the step's own plan —
    /// a model's blob with the two folders above it, once though named twice; a place Fire
    /// hands a program nothing from refuses the step before any act is carried out.
    #[test]
    fn a_steps_values_are_shared_after_its_plan_and_a_place_of_nothing_refuses_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let rel = folder("tmp/run_1-4");
        let recording = || RecordingAccount {
            account: Some(Account {
                name: "engines".to_owned(),
                uid: 7,
                gid: 7,
                sid: None,
            }),
            starts: Some(RunAs {
                uid: 7,
                gid: 7,
                name: "engines",
                groups: [None; 2],
            }),
            ..RecordingAccount::default()
        };
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let handed = [
            folder("store/blobs/aa11"),
            folder("engines/e/bin/run"),
            folder("store/blobs/aa11"),
        ];
        let account = recording();
        let reads = StepReads {
            fire: &[],
            handed: &handed,
        };
        StepAccount::prepare_with(&account, &dir, &lock, &rel, &reads)
            .unwrap()
            .unwrap();
        let mut expected = step_plan(dir.root(), &rel, System::HOST, &[]);
        let for_the_blob = reads_plan(dir.root(), &handed).unwrap();
        assert_eq!(for_the_blob.len(), 5, "{for_the_blob:?}");
        expected.extend(for_the_blob);
        assert_eq!(account.acts(), expected);

        for refused in ["config.json", "store/refs/aa11", "runs/run_1/log"] {
            let account = recording();
            let named = [folder("store/blobs/aa11"), folder(refused)];
            let reads = StepReads {
                fire: &[],
                handed: &named,
            };
            let error = StepAccount::prepare_with(&account, &dir, &lock, &rel, &reads).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("the step names {refused}")),
                "{error}"
            );
            assert_eq!(account.acts(), vec![], "{refused}: nothing was done");
        }
    }

    /// D-F19-69: a build's folder is the account's own only when every entry's user is the
    /// account's; one of another account's (here: the test's, against an account of another id)
    /// is not. Linux and macOS, on a folder of the test's own.
    #[cfg(unix)]
    #[test]
    fn a_folder_with_an_entry_another_account_owns_is_not_made_by_it() {
        use std::os::unix::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let mine = std::fs::metadata(root).unwrap().uid();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let rel = folder("tmp/run_1-4");
        let judged = |uid: u32| {
            let recording = RecordingAccount {
                account: Some(Account {
                    name: "engines".to_owned(),
                    uid,
                    gid: uid,
                    sid: None,
                }),
                starts: Some(RunAs {
                    uid,
                    gid: uid,
                    name: "engines",
                    groups: [None; 2],
                }),
                ..RecordingAccount::default()
            };
            let step =
                StepAccount::prepare_with(&recording, &dir, &lock, &rel, &StepReads::default())
                    .unwrap()
                    .unwrap();
            std::fs::write(root.join("tmp/run_1-4/home/made"), "x").unwrap();
            step.made_by_it().unwrap()
        };
        assert!(judged(mine));
        assert!(!judged(mine.wrapping_add(1)));
    }

    /// A-F19-36 (D-F19-74): a child is given those of the card's device groups the machine has
    /// that the account is a member of, and no other group it is in.
    #[test]
    fn a_child_is_given_the_device_groups_the_account_is_in_and_no_other() {
        let both = [("render", 109), ("video", 44)];
        // In its own group, `video`, and one that would make it an administrator.
        assert_eq!(
            device_groups_among(&both, &[998, 44, 27]),
            vec![("video", 44)]
        );
        assert_eq!(device_groups_among(&both, &[998, 109, 44]), both.to_vec());
        assert_eq!(device_groups_among(&both, &[998]), vec![]);
        // A machine without the groups gives none, whatever the account is in.
        assert_eq!(device_groups_among(&[], &[998, 44]), vec![]);
        assert_eq!(DEVICE_GROUPS, ["render", "video"]);
        let run_as = RunAs {
            uid: 998,
            gid: 998,
            name: "engines",
            groups: [Some(109), Some(44)],
        };
        assert_eq!(run_as.group_ids(), [109, 44]);
        // Only Linux has them: elsewhere the machine is asked nothing.
        if !cfg!(target_os = "linux") {
            assert_eq!(device_groups(), vec![]);
        }
    }

    /// A-F19-37 (D-F19-75): a `container` step's folders — the ones it only reads shared, the
    /// ones it may write made and the account's own; given back afterwards, and shared again
    /// where they lie in `models/`; the runtime told the account's ids and its device groups.
    #[test]
    fn a_container_steps_folders_are_shared_or_owned_and_given_back() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let reads = [folder("models/box")];
        let writable = [folder("models/out"), folder("work/out")];
        assert_eq!(
            mounts_plan(root, &writable, &reads),
            vec![
                FolderAct::Share {
                    path: root.join("models/box")
                },
                FolderAct::Own {
                    path: root.join("models/out"),
                    mode: 0o700
                },
                FolderAct::Own {
                    path: root.join("work/out"),
                    mode: 0o700
                },
            ]
        );
        let recording = |starts: Option<RunAs>| RecordingAccount {
            account: Some(Account {
                name: "engines".to_owned(),
                uid: 7,
                gid: 8,
                sid: None,
            }),
            starts,
            ..RecordingAccount::default()
        };
        let as_account = recording(Some(RunAs {
            uid: 7,
            gid: 8,
            name: "engines",
            groups: [None, Some(44)],
        }));
        {
            // A root without an install record is at user scope: nothing is read or done.
            let dir = StateDir::new(root);
            let lock = StateLock::acquire(root, "test", "0").unwrap();
            let none = StepAccount::for_mounts_with(&as_account, &dir, &lock, &writable, &reads);
            assert!(none.unwrap().is_none());
            assert_eq!(as_account.lookups(), 0);
        }
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        // An account that gives a child no other user changes nothing.
        let standin = recording(None);
        let none = StepAccount::for_mounts_with(&standin, &dir, &lock, &writable, &reads);
        assert!(none.unwrap().is_none());
        assert_eq!(standin.acts(), vec![]);

        let step = StepAccount::for_mounts_with(&as_account, &dir, &lock, &writable, &reads)
            .unwrap()
            .unwrap();
        assert!(root.join("models/out").is_dir() && root.join("work/out").is_dir());
        assert_eq!(
            as_account.acts(),
            mounts_plan(dir.root(), &writable, &reads)
        );
        assert_eq!(step.user().as_deref(), Some("7:8"));
        assert_eq!(step.group_ids(), [44]);
        step.give_back().unwrap();
        assert_eq!(
            as_account.acts()[3..],
            [
                FolderAct::GiveBack {
                    path: root.join("models/out")
                },
                // In `models/`: shared again at once, for an engine that runs.
                FolderAct::Share {
                    path: root.join("models/out")
                },
                FolderAct::GiveBack {
                    path: root.join("work/out")
                },
            ]
        );
    }

    /// A-F19-37 (D-F19-75): what was in a `container` step's writable folder before the step
    /// passes the owner check; an entry another account owns that appears afterwards fails it,
    /// and one that is a hard link is taken out while the file it names stays under its other
    /// name. Linux and macOS, on a folder of the test's own, against an account of another id:
    /// to that account everything the test makes is another account's.
    #[cfg(unix)]
    #[test]
    fn a_container_steps_folder_holds_what_was_there_and_what_the_account_made() {
        use std::os::unix::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        let mine = std::fs::metadata(root).unwrap().uid();
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let writable = [folder("work/out")];
        std::fs::create_dir_all(root.join("work/out/kept")).unwrap();
        std::fs::write(root.join("work/out/kept/there"), "before").unwrap();
        let recording = |uid: u32| RecordingAccount {
            account: Some(Account {
                name: "engines".to_owned(),
                uid,
                gid: uid,
                sid: None,
            }),
            starts: Some(RunAs {
                uid,
                gid: uid,
                name: "engines",
                groups: [None; 2],
            }),
            ..RecordingAccount::default()
        };

        let another = recording(mine.wrapping_add(1));
        let step = StepAccount::for_mounts_with(&another, &dir, &lock, &writable, &[])
            .unwrap()
            .unwrap();
        // What was there before the step is Fire's: it passes, and nothing is taken out.
        assert!(step.made_by_it().unwrap());
        assert!(step.give_back_checked().unwrap());
        // What appears afterwards and is not the account's fails the check.
        std::fs::write(root.join("secret"), "kept elsewhere").unwrap();
        std::fs::hard_link(root.join("secret"), root.join("work/out/linked")).unwrap();
        std::fs::write(root.join("work/out/kept/new"), "one name").unwrap();
        assert!(!step.made_by_it().unwrap());
        assert!(
            root.join("work/out/linked").exists(),
            "a look takes nothing out"
        );
        assert!(!step.give_back_checked().unwrap());
        // The hard link is gone from the folder, and the file it named is where it was.
        assert!(!root.join("work/out/linked").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("secret")).unwrap(),
            "kept elsewhere"
        );
        // An entry with no other name is left where it is, and still fails the check; what
        // was there before is untouched.
        assert!(root.join("work/out/kept/new").is_file());
        assert!(root.join("work/out/kept/there").is_file());
        assert!(!step.made_by_it().unwrap());

        // To an account of the test's own id, what the test makes in the folder is its own.
        let own = recording(mine);
        let step = StepAccount::for_mounts_with(&own, &dir, &lock, &writable, &[])
            .unwrap()
            .unwrap();
        std::fs::write(root.join("work/out/made"), "by the account").unwrap();
        assert!(step.made_by_it().unwrap());
        assert!(step.give_back_checked().unwrap());
        assert!(root.join("work/out/made").is_file());
    }

    /// A-F19-37 (D-F19-75, D-F19-76): a writable folder that lies in another, or is named twice,
    /// is given back by one walk — the outer folder's. Walked again it would be found holding
    /// what that walk had just made the administrator's, and a container's own output would be
    /// refused: what a run of a real container with a nested writable mount showed.
    #[test]
    fn a_writable_folder_inside_another_is_given_back_by_the_outer_folders_walk() {
        let at = |rel: &str| Path::new("/var/lib/ever-fire").join(rel);
        assert_eq!(
            outermost(vec![
                at("envs/out/child"),
                at("envs/out"),
                at("models/out"),
                at("envs/out"),
                at("envs/outside"),
            ]),
            vec![at("envs/out"), at("envs/outside"), at("models/out")]
        );

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fire_state::layout::init_guarded(
            root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        // The account is the test's own where owners are read, so that what the test writes is
        // the account's.
        #[cfg(unix)]
        let mine = {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(root).unwrap().uid()
        };
        #[cfg(not(unix))]
        let mine = 7;
        let recording = RecordingAccount {
            account: Some(Account {
                name: "engines".to_owned(),
                uid: mine,
                gid: mine,
                sid: None,
            }),
            starts: Some(RunAs {
                uid: mine,
                gid: mine,
                name: "engines",
                groups: [None; 2],
            }),
            ..RecordingAccount::default()
        };
        let dir = StateDir::new(root);
        let lock = StateLock::acquire(root, "test", "0").unwrap();
        let writable = [
            folder("work/out"),
            folder("work/out/child"),
            folder("work/out"),
        ];
        let step = StepAccount::for_mounts_with(&recording, &dir, &lock, &writable, &[])
            .unwrap()
            .unwrap();
        std::fs::write(root.join("work/out/child/made"), "by the container").unwrap();
        assert!(step.give_back_checked().unwrap());
        let given_back: Vec<FolderAct> = recording
            .acts()
            .into_iter()
            .filter(|act| matches!(act, FolderAct::GiveBack { .. }))
            .collect();
        assert_eq!(
            given_back,
            [FolderAct::GiveBack {
                path: root.join("work/out")
            }]
        );
    }

    /// A-F19-39 (D-F10-113): a refusal to set a child's groups is let through only where the
    /// start changes nothing of who the child is — the same user and group, real and in
    /// effect, and no group to give.
    #[test]
    fn a_start_changes_nothing_only_as_the_same_user_and_group_with_no_group_to_give() {
        let own = RunAs {
            uid: 1000,
            gid: 1000,
            name: "engines",
            groups: [None; 2],
        };
        assert!(own.changes_nothing_for((1000, 1000), (1000, 1000)));
        // Another user or another group, real or in effect, is a change.
        for (user, group) in [
            ((0, 0), (1000, 1000)),
            ((1000, 0), (1000, 1000)),
            ((0, 1000), (1000, 1000)),
            ((1000, 1000), (0, 0)),
            ((1000, 1000), (1000, 0)),
            ((1000, 1000), (0, 1000)),
        ] {
            assert!(!own.changes_nothing_for(user, group), "{user:?} {group:?}");
        }
        // A group to give is a change, even as the same user and group.
        for groups in [[Some(44), None], [None, Some(44)], [Some(109), Some(44)]] {
            let given = RunAs { groups, ..own };
            assert!(
                !given.changes_nothing_for((1000, 1000), (1000, 1000)),
                "{groups:?}"
            );
        }
        // The administrator starting an engine as the account: everything changes.
        let engines = RunAs {
            uid: 998,
            gid: 998,
            ..own
        };
        assert!(!engines.changes_nothing_for((0, 0), (0, 0)));
    }

    /// A-F19-29 (D-F19-67): what each act of a plan is on Windows — nothing for `Seal` and for
    /// the root's own `Pass`, whose list is checked at every open; a grant of the table's rights
    /// for the others, inherited only where a folder's are; the give-back a walk.
    #[test]
    fn each_act_of_the_plan_is_an_access_list_entry_on_windows() {
        let root = Path::new(r"C:\ProgramData\Ever\Fire");
        let at = |rel: &str| root.join(rel);
        let key = folder("services/7/upstream.key");
        let acts = plan(
            root,
            &folder("services/7"),
            System::Windows,
            Some(&key),
            None,
        );
        let entries: Vec<WindowsEntry> = acts.iter().flat_map(windows_entries).collect();
        let grant = |rel: &str, rights: u32, inherit: bool| WindowsEntry::Grant {
            path: at(rel),
            rights,
            inherit,
        };
        assert_eq!(
            entries,
            vec![
                grant("services", rights::PASS, false),
                grant("services/7", rights::PASS, false),
                grant("services/7/home", rights::MODIFY, true),
                grant("services/7/tmp", rights::MODIFY, true),
                grant("services/7/upstream.key", rights::READ_WRITE, false),
                grant("engines", rights::READ_RUN, true),
                grant("models", rights::READ_RUN, true),
            ]
        );
        // The root itself is named by no entry: its own list keeps its two owners.
        assert!(!entries.iter().any(|entry| matches!(
            entry,
            WindowsEntry::Grant { path, .. } if path == root
        )));
        assert_eq!(
            windows_entries(&FolderAct::GiveBack {
                path: root.to_path_buf()
            }),
            vec![WindowsEntry::GiveBack {
                path: root.to_path_buf()
            }]
        );
        // The masks are the system's: modify holds read and run, never the list or the owner.
        assert_eq!(rights::MODIFY & rights::READ_RUN, rights::READ_RUN);
        assert_eq!(
            rights::MODIFY & (0x0004_0000 | 0x0008_0000),
            0,
            "WRITE_DAC, WRITE_OWNER"
        );
        assert_eq!(
            rights::PASS & 0x0000_0001,
            0,
            "a folder passed is never listed"
        );
    }

    /// A-F19-30 (D-F19-68): the service-for-user logon's buffer — the structure's place first,
    /// then the account's name and its domain in UTF-16 without an end, each length in bytes.
    #[test]
    fn the_logons_buffer_holds_the_two_names_after_the_structure() {
        for header in [40, 24] {
            let logon = s4u_logon(header, "EverFireEngine", "EXAMPLE-PC").unwrap();
            assert_eq!(logon.user, (header, 28));
            assert_eq!(logon.domain, (header + 28, 20));
            assert_eq!(logon.bytes.len(), header + 48);
            assert!(logon.bytes[..header].iter().all(|byte| *byte == 0));
            let text = |(at, length): (usize, u16)| {
                let units: Vec<u16> = logon.bytes[at..at + usize::from(length)]
                    .chunks(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                String::from_utf16(&units).unwrap()
            };
            assert_eq!(text(logon.user), "EverFireEngine");
            assert_eq!(text(logon.domain), "EXAMPLE-PC");
        }
        assert!(s4u_logon(40, &"x".repeat(40_000), "d").is_none());
    }

    /// On a folder of the test's own, as its own account: the acts set the modes D-F19-62 says;
    /// the owner and group are the test's own, which the system lets any account give itself.
    // One root, acted on in the order a start and an uninstall act on it.
    #[allow(clippy::too_many_lines)]
    #[cfg(unix)]
    #[test]
    fn the_acts_set_the_modes_the_plan_says_on_a_folder_of_the_tests_own() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let mine = std::fs::metadata(root).unwrap();
        let account = Account {
            name: "test".to_owned(),
            uid: mine.uid(),
            gid: mine.gid(),
            sid: None,
        };
        let mode = |path: &Path| std::fs::symlink_metadata(path).unwrap().mode() & 0o7777;
        let set = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        for folder in ["services/3/home", "engines/e/bin", "models"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join("config.json"), "{}").unwrap();
        set(&root.join("config.json"), 0o644);
        std::fs::write(root.join("models/m.gguf"), "m").unwrap();
        set(&root.join("models/m.gguf"), 0o600);
        std::fs::write(root.join("engines/e/bin/run"), "#!").unwrap();
        set(&root.join("engines/e/bin/run"), 0o755);

        let acts = plan(root, &folder("services/3"), System::HOST, None, None);
        for act in &acts {
            if matches!(act, FolderAct::Own { path, .. } if !path.exists()) {
                continue;
            }
            SystemAccount.apply(root, act, &account).unwrap();
        }
        assert_eq!(mode(root), 0o710);
        assert_eq!(mode(&root.join("services")), 0o710);
        assert_eq!(mode(&root.join("services/3")), 0o710);
        assert_eq!(mode(&root.join("services/3/home")), 0o700);
        assert_eq!(mode(&root.join("config.json")), 0o640, "others lose read");
        assert_eq!(mode(&root.join("models/m.gguf")), 0o640);
        assert_eq!(mode(&root.join("engines/e/bin/run")), 0o750);
        assert_eq!(mode(&root.join("engines/e/bin")) & 0o070, 0o050);

        // A-F19-42 (D-F19-79): a model's blob as the store keeps it, handed to the engine by
        // the start — shared, the two folders above it passed, and the blob beside it as it was.
        std::fs::create_dir_all(root.join("store/blobs")).unwrap();
        set(&root.join("store"), 0o700);
        set(&root.join("store/blobs"), 0o700);
        for (blob, as_made) in [("aa11", 0o600), ("bb22", 0o600), ("cc33", 0o644)] {
            let blob = root.join("store/blobs").join(blob);
            std::fs::write(&blob, "a model").unwrap();
            set(&blob, as_made);
        }
        for act in reads_plan(root, &[folder("store/blobs/aa11")]).unwrap() {
            SystemAccount.apply(root, &act, &account).unwrap();
        }
        assert_eq!(mode(&root.join("store")), 0o710);
        assert_eq!(mode(&root.join("store/blobs")), 0o710);
        assert_eq!(mode(&root.join("store/blobs/aa11")), 0o640);
        assert_eq!(mode(&root.join("store/blobs/bb22")), 0o600);
        assert_eq!(
            mode(&root.join("store/blobs/cc33")),
            0o640,
            "others lose read"
        );
        // A folder the store built is handed over as a tree: one share reaches the folders and
        // the files in it, and the folder beside it is as it was.
        for built in ["store/folders/f1/unet", "store/folders/f2"] {
            std::fs::create_dir_all(root.join(built)).unwrap();
        }
        for (path, as_made) in [
            ("store/folders", 0o700),
            ("store/folders/f1", 0o700),
            ("store/folders/f1/unet", 0o700),
            ("store/folders/f2", 0o700),
        ] {
            set(&root.join(path), as_made);
        }
        std::fs::write(root.join("store/folders/f1/unet/weights"), "w").unwrap();
        set(&root.join("store/folders/f1/unet/weights"), 0o400);
        for act in reads_plan(root, &[folder("store/folders/f1")]).unwrap() {
            SystemAccount.apply(root, &act, &account).unwrap();
        }
        assert_eq!(mode(&root.join("store/folders")), 0o710);
        assert_eq!(mode(&root.join("store/folders/f1")), 0o750);
        assert_eq!(mode(&root.join("store/folders/f1/unet")), 0o750);
        assert_eq!(mode(&root.join("store/folders/f1/unet/weights")), 0o440);
        assert_eq!(mode(&root.join("store/folders/f2")), 0o700);
        // What is not there: its folder has nothing to seal and the path nothing to share,
        // and passing a folder that is not there says so, which the supervisor passes over.
        let absent = reads_plan(root, &[folder("envs/cc33")]).unwrap();
        let said: Vec<Option<io::ErrorKind>> = absent
            .iter()
            .map(|act| {
                SystemAccount
                    .apply(root, act, &account)
                    .err()
                    .map(|error| error.kind())
            })
            .collect();
        assert_eq!(said, [None, Some(io::ErrorKind::NotFound), None]);

        let given_back = SystemAccount.apply(
            root,
            &FolderAct::GiveBack {
                path: root.to_path_buf(),
            },
            &account,
        );
        match given_back {
            Ok(()) => {
                assert_eq!(mode(root), 0o700);
                assert_eq!(mode(&root.join("models/m.gguf")), 0o600);
                // What a start shared out of the store is taken away with the rest (D-F19-79):
                // the two folders the administrator's alone again, and the blob with them.
                let group = |path: &Path| std::fs::symlink_metadata(path).unwrap().gid();
                for (path, as_given_back) in [
                    ("store", 0o700),
                    ("store/blobs", 0o700),
                    ("store/blobs/aa11", 0o600),
                ] {
                    assert_eq!(mode(&root.join(path)), as_given_back, "{path}");
                    assert_eq!(group(&root.join(path)), 0, "{path}");
                }
            }
            // Giving to the administrator needs one; as anyone else the system refuses.
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}"),
        }
    }
}
