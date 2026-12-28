// SPDX-License-Identifier: Apache-2.0
//! Windows: the acts, through handles (spec F19, D-F19-77).
//!
//! Nothing is looked at by its path and then changed by its path: a folder the engines'
//! account may modify can hold a junction, which any account may make, and whatever runs as
//! the account could put one where an entry was between the look and the change. The service
//! would then change the access list, or the owner, of what the junction names.
//!
//! So an act opens what it changes as itself — a link or a junction is opened, never followed
//! — from the handle of the folder that holds it and by its one name; reads what it is, its
//! owner and its access list from the handle; and writes them through the handle, for that one
//! entry. The system is never asked to pass a folder's list on to what is below it: its own
//! passing-on walks by path. Fire passes it on itself, entry by entry, down the handles it
//! holds, and never below a link or a junction ([`below`]).
//!
//! The top of an act is reached the same way: the state root is opened once, and every name
//! from it down to the top is opened from the folder before it, none of them followed
//! ([`Place`]). Only the root itself is opened by its path: the folders above it are the
//! administrator's. As a second look, the final path the system gives each handle must be that
//! of the folder it was opened from, joined with its name.
//!
//! What an act writes is decided here and made in [`lists`](super::lists); the calls
//! themselves are `os::windows`'s.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::lists::{self, List, Security, Sid, control};
use super::{FolderAct, WindowsEntry, rights, windows_entries};
use crate::os::windows as os;

/// How deep a tree is walked: one handle is held for each folder on the way down, and a tree
/// of the account's making may be as deep as the account likes. Deeper is an error, and
/// nothing below is changed.
const MOST_DEPTH: usize = 256;

/// What an entry is opened for.
mod access {
    /// To pass through a folder on the way and ask what it is (`FILE_TRAVERSE`,
    /// `FILE_READ_ATTRIBUTES`).
    pub(super) const PASS: u32 = 0x0000_00A0;
    /// To read its owner and its access list and write the list (`READ_CONTROL`,
    /// `WRITE_DAC`), and ask what it is.
    pub(super) const CHANGE: u32 = 0x0006_0080;
    /// To change its owner or its label as well (`WRITE_OWNER`).
    pub(super) const TAKE: u32 = CHANGE | 0x0008_0000;
}

/// The parts of an entry's security an act reads or writes (`OWNER_SECURITY_INFORMATION`,
/// `DACL_SECURITY_INFORMATION`, `LABEL_SECURITY_INFORMATION`).
mod part {
    /// The owner.
    pub(super) const OWNER: u32 = 0x1;
    /// The access list.
    pub(super) const LIST: u32 = 0x4;
    /// The integrity label.
    pub(super) const LABEL: u32 = 0x10;
}

/// Where an act is with an entry when it says so to what watches it: nothing, but in the
/// tests, which change the machine at that moment as something running as the account could.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moment {
    /// The entry is opened and what it is has been read; nothing of it is changed yet.
    Looked,
    /// A give-back has read the entry and seen to its owner — written it, where it was the
    /// account's — and has not yet written its list.
    OwnerSeenTo,
    /// A give-back has written the entry's list, and has not yet read the entry again.
    ListWritten,
}

/// What watches an act: told each moment, and the path of the entry it is about.
type Watch<'a> = &'a mut dyn FnMut(Moment, &Path);
/// What a walk does with each entry it meets, which is at the path it is handed; it may tell
/// of a moment of its own.
type Each<'a> = &'a mut dyn FnMut(&Held, &Path, &mut dyn FnMut(Moment, &Path)) -> io::Result<()>;

/// Whether `rights` are more than reading, running and passing through: whether they let the
/// account write the entry, or change its list or its owner. Such rights are never given to a
/// file with more than one name (D-F19-77); reading and running are.
const fn more_than_reading(rights: u32) -> bool {
    rights & !rights::READ_RUN != 0
}

/// How often a give-back writes an entry and reads it again before it gives up: a process of
/// the account that keeps changing the entry under it is not waited on for ever.
const ROUNDS: usize = 3;

/// Whether `error` says the entry is not there.
fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// An entry opened as itself, with what the system says of it through the handle.
struct Held {
    file: File,
    /// Whether it is a folder — a junction is one, and is a link.
    folder: bool,
    /// Whether it is a link, a junction or another reparse point: never opened below, and
    /// never given to the account.
    link: bool,
    /// Whether it is a file with more than one name: what is written to it is written to the
    /// file wherever its other name is, which may be outside the tree an act is for.
    linked: bool,
    /// The final path the system gave the handle when it was opened.
    at: PathBuf,
}

impl Held {
    fn of(file: File) -> io::Result<Self> {
        use std::os::windows::fs::MetadataExt;

        /// A folder's attribute, and a reparse point's (`FILE_ATTRIBUTE_DIRECTORY`,
        /// `FILE_ATTRIBUTE_REPARSE_POINT`).
        const FOLDER: u32 = 0x10;
        const REPARSE_POINT: u32 = 0x400;
        let attributes = file.metadata()?.file_attributes();
        let at = os::final_path(&file)?;
        let folder = attributes & FOLDER != 0;
        let linked = !folder && os::names_of(&file)? > 1;
        Ok(Self {
            file,
            folder,
            link: attributes & REPARSE_POINT != 0,
            linked,
            at,
        })
    }

    /// Whether it is a folder that is opened below.
    const fn plain_folder(&self) -> bool {
        self.folder && !self.link
    }

    /// Where this folder is now: the final path the system gives its handle, which follows
    /// the folder when it is renamed.
    fn now_at(&self) -> io::Result<PathBuf> {
        os::final_path(&self.file)
    }

    /// `name` in this folder, opened as itself from this folder's handle.
    fn inside(&self, name: &OsStr, access: u32, folder_first: bool) -> io::Result<Self> {
        self.inside_at(&self.now_at()?, name, access, folder_first)
    }

    /// [`inside`](Self::inside), for a folder that is at `here`. The final path of what was
    /// opened must be the folder's joined with its name: an entry the system places anywhere
    /// else — or one that was asked for by another name than its own — is refused.
    fn inside_at(
        &self,
        here: &Path,
        name: &OsStr,
        access: u32,
        folder_first: bool,
    ) -> io::Result<Self> {
        let held = Self::of(os::open_in(&self.file, name, access, folder_first)?)?;
        let expected = here.join(name);
        let same =
            held.at.to_string_lossy().to_lowercase() == expected.to_string_lossy().to_lowercase();
        if !same {
            return Err(io::Error::other(format!(
                "{}: the system places it elsewhere than in its folder under its name",
                expected.display()
            )));
        }
        Ok(held)
    }

    /// The parts `parts` of its security, read through its handle.
    fn security(&self, parts: u32) -> io::Result<Security> {
        Security::read(&os::security_of(&self.file, parts)?).ok_or_else(|| {
            io::Error::other(format!(
                "{}: its security is not in the system's documented shape",
                self.at.display()
            ))
        })
    }

    /// Makes `list` its access list, through its handle: of this entry and of nothing below
    /// it. `keep`: the control bits that stay as they are ([`lists::list_descriptor`]).
    fn set_list(&self, list: &List, keep: u16) -> io::Result<()> {
        let descriptor = lists::list_descriptor(list, keep).ok_or_else(|| {
            io::Error::other(format!(
                "{}: its access list would be longer than a list can be",
                self.at.display()
            ))
        })?;
        os::set_security(&self.file, part::LIST, &descriptor)
    }
}

/// Where the top of an act is: the folder that holds it — reached from the state root's own
/// handle one name at a time, no name on the way followed — and its name there. The state
/// root itself is held by nothing, and is opened by its path.
struct Place {
    holder: Option<Held>,
    name: OsString,
}

impl Place {
    /// The place of `path` under the state root `root`. `Err`: `path` is not a plain path
    /// under `root`; a name on the way is a link, a junction or no folder; or one is not there
    /// (which [`gone`] says).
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
        let passed = |held: Held| {
            if held.link {
                Err(on_the_way("a link"))
            } else if held.folder {
                Ok(held)
            } else {
                Err(on_the_way("no folder"))
            }
        };
        let mut holder = passed(Held::of(os::open_as_itself(root, access::PASS)?)?)?;
        for name in names {
            holder = passed(holder.inside(name, access::PASS, true)?)?;
        }
        Ok(Self {
            holder: Some(holder),
            name: last.to_owned(),
        })
    }

    /// The top, opened as itself for `access`: a link or a junction there is opened, not
    /// followed, and said ([`Held::link`]).
    fn opened(&self, access: u32) -> io::Result<Held> {
        match &self.holder {
            Some(holder) => holder.inside(&self.name, access, true),
            None => Held::of(os::open_as_itself(Path::new(&self.name), access)?),
        }
    }
}

/// Calls `each` on everything under `folder`, which is at `path`: each entry as it was opened
/// from the handle of the folder that holds it, once `watch` was told it was looked at. A
/// folder is listed after `each` has seen it, so what `each` did to it holds while it is read;
/// a link or a junction is handed to `each` and never opened below. An entry that has gone
/// since its folder was listed is passed over.
fn below(
    folder: &Held,
    path: &Path,
    depth: usize,
    access: u32,
    watch: Watch<'_>,
    each: Each<'_>,
) -> io::Result<()> {
    if depth > MOST_DEPTH {
        return Err(io::Error::other(format!(
            "{} is deeper than Fire walks a tree",
            path.display()
        )));
    }
    // Where the folder is as it is listed: it may have been renamed since it was opened, and
    // what is in it is in it all the same.
    let here = folder.now_at()?;
    for (name, folder_first) in os::names_in(&folder.file)? {
        let met = match folder.inside_at(&here, &name, access, folder_first) {
            Ok(met) => met,
            Err(error) if gone(&error) => continue,
            Err(error) => return Err(error),
        };
        let at = path.join(&name);
        watch(Moment::Looked, &at);
        each(&met, &at, watch)?;
        if met.plain_folder() {
            below(&met, &at, depth + 1, access, watch, each)?;
        }
    }
    Ok(())
}

/// Gives `sid` the rights `rights` on one entry, as an entry of the access list of its own
/// (D-F19-67), passed on to what is made in it where `pass_on` says so. An entry that has no
/// access list lets everybody do everything already, and is left so; one whose list says it
/// already is not written.
fn give(entry: &Held, sid: &Sid, rights: u32, pass_on: bool) -> io::Result<()> {
    let security = entry.security(part::LIST)?;
    let Some(list) = &security.list else {
        return Ok(());
    };
    let granted = list.granted(sid, rights, pass_on);
    if granted != *list {
        entry.set_list(&granted, security.control)?;
    }
    Ok(())
}

/// One grant of the plan (D-F19-67): the top of it, which a link or a junction is `never`,
/// and — where what is in a folder gets the rights too — every entry under it, each through
/// its own handle and none below a link or a junction, which is left as it is.
///
/// A right that lets the account write, or change an entry's list or owner, is never given to
/// a file with more than one name: its other name may lie outside the tree, in a folder of
/// somebody else's, and whoever may write a folder the walk goes through can make such a name
/// there for a file it could never write. Where the top is one, such a grant is refused; met on
/// a walk, the file is left as it is. Reading and running are given all the same: the store's
/// built folders and a model's links are made of such names, and an engine must open them.
fn grant(
    root: &Path,
    path: &Path,
    sid: &Sid,
    (rights, pass_on): (u32, bool),
    never: &'static str,
    watch: Watch<'_>,
) -> io::Result<()> {
    let top = Place::of(root, path)?.opened(access::CHANGE)?;
    if top.link {
        return Err(io::Error::other(never));
    }
    let more = more_than_reading(rights);
    if top.linked && more {
        return Err(io::Error::other(
            "a file with another name is never given to the account",
        ));
    }
    // Which of the store's files a file with more than one name may be: read once, when one is
    // met (D-F19-81).
    let mut store: Option<BTreeSet<(u64, [u8; 16])>> = None;
    let mut of_the_store = |entry: &Held| -> io::Result<bool> {
        if store.is_none() {
            store = Some(store_files(root)?);
        }
        let identity = os::identity_of(&entry.file)?;
        Ok(store
            .as_ref()
            .is_some_and(|files| files.contains(&identity)))
    };
    // A file with more than one name is read only when it is one of the store's files.
    if top.linked && !of_the_store(&top)? {
        return Err(io::Error::other(
            "a file with another name that is none of the store's is never given to the account",
        ));
    }
    watch(Moment::Looked, path);
    let pass_on = pass_on && top.folder;
    give(&top, sid, rights, pass_on)?;
    if pass_on {
        let each: Each<'_> = &mut |entry, _, _| {
            if entry.link || (entry.linked && (more || !of_the_store(entry)?)) {
                return Ok(());
            }
            give(entry, sid, rights, entry.folder)
        };
        below(&top, path, 1, access::CHANGE, watch, each)?;
    }
    Ok(())
}

/// The store's verified files, each by which file it is ([`os::identity_of`]): `store/blobs/`
/// reached from the state root as an act's top is, and each entry read through its own handle.
/// None: the root has no store yet. Only the store writes there, so the account cannot make a
/// file one of them (D-F19-81).
fn store_files(root: &Path) -> io::Result<BTreeSet<(u64, [u8; 16])>> {
    let mut files = BTreeSet::new();
    let blobs = root.join("store").join("blobs");
    let folder = match Place::of(root, &blobs).and_then(|place| place.opened(access::PASS)) {
        Ok(folder) if folder.plain_folder() => folder,
        Ok(_) => return Ok(files),
        Err(error) if gone(&error) => return Ok(files),
        Err(error) => return Err(error),
    };
    let here = folder.now_at()?;
    for (name, _) in os::names_in(&folder.file)? {
        let blob = match folder.inside_at(&here, &name, access::PASS, false) {
            Ok(blob) => blob,
            Err(error) if gone(&error) => continue,
            Err(error) => return Err(error),
        };
        if !blob.folder && !blob.link {
            files.insert(os::identity_of(&blob.file)?);
        }
    }
    Ok(files)
}

/// Whose a tree is once it is given back: who owns what the account owned, and the only ones
/// its access lists name.
pub(super) struct Owners {
    /// Who owns what the account owned.
    pub(super) owner: Sid,
    /// The only ones an entry's access list names afterwards.
    pub(super) listed: Vec<Sid>,
}

impl Owners {
    /// The two owners of a system root (D-F19-65): what the account owned is the
    /// Administrators group's, and a list names the system's own account and that group.
    fn of_a_system_root() -> io::Result<Self> {
        let known = |text: &str| {
            Sid::from_text(text).ok_or_else(|| io::Error::other("an identifier is not one"))
        };
        Ok(Self {
            owner: known(lists::ADMINISTRATORS)?,
            listed: vec![known(lists::SYSTEM)?, known(lists::ADMINISTRATORS)?],
        })
    }
}

/// Gives one entry back: what the account owns is the owners', and its access list is the
/// owners' alone, with nothing passed on to it from above.
///
/// The owner first: an owner may always write its entry's list, so while the account owns the
/// entry a list written now could be written over. The list is then replaced whole, not
/// cleared of the account's entries: the account owned the entry, or held the right to write
/// its list, and may have put anybody in it — a group it is in, or everybody.
///
/// Neither write is decided by a read made while the account may still change the entry: its
/// owner can rewrite the list at any moment, and where it holds full control without owning
/// the entry it can take the entry. So the owner is written when it is the account's, the list
/// is written always, and the entry is read again: it is given back only by a read that finds
/// the owner not the account's and the list the owners', with nothing from above. Otherwise it
/// is done again, [`ROUNDS`] times at most, and then it is an error that names the entry.
fn take(
    entry: &Held,
    path: &Path,
    account: &Sid,
    owners: &Owners,
    tell: &mut dyn FnMut(Moment, &Path),
) -> io::Result<()> {
    let list = List::of_owners(&owners.listed, entry.folder);
    for _ in 0..ROUNDS {
        let found = entry.security(part::OWNER)?;
        if found.owner.as_ref() == Some(account) {
            os::set_security(
                &entry.file,
                part::OWNER,
                &lists::owner_descriptor(&owners.owner),
            )?;
        }
        tell(Moment::OwnerSeenTo, path);
        entry.set_list(&list, control::PROTECTED)?;
        tell(Moment::ListWritten, path);
        let left = entry.security(part::OWNER | part::LIST)?;
        let given_back = left.owner.as_ref() != Some(account)
            && left.list.as_ref() == Some(&list)
            && left.protected()
            && left.control & control::INHERITS == 0;
        if given_back {
            return Ok(());
        }
    }
    Err(io::Error::other(format!(
        "{}: it was the account's again each time it was given back, and is not given back",
        path.display()
    )))
}

/// Gives back the tree at `path` (D-F19-67, D-F19-77): its top and every entry under it, each
/// through its own handle. A folder is the owners' again before it is listed, so nothing that
/// runs as the account can add to the tree behind the walk. A link or a junction is given back
/// itself, and never opened below. What is not there has nothing to give back.
///
/// A file with more than one name — the top or one met below it — is given back only when it
/// is the account's own or one of the store's files; any other is a file elsewhere, whose owner
/// and list are left exactly as they are (D-F19-84).
fn give_back(
    root: &Path,
    path: &Path,
    account: &Sid,
    owners: &Owners,
    watch: Watch<'_>,
) -> io::Result<()> {
    let top = match Place::of(root, path).and_then(|place| place.opened(access::TAKE)) {
        Ok(top) => top,
        Err(error) if gone(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    watch(Moment::Looked, path);
    // Which of the store's files a file with more than one name may be: read once, when one is
    // met and is not the account's.
    let mut store: Option<BTreeSet<(u64, [u8; 16])>> = None;
    let mut to_take = |entry: &Held| -> io::Result<bool> {
        if !entry.linked || entry.security(part::OWNER)?.owner.as_ref() == Some(account) {
            return Ok(true);
        }
        if store.is_none() {
            store = Some(store_files(root)?);
        }
        let identity = os::identity_of(&entry.file)?;
        Ok(store
            .as_ref()
            .is_some_and(|files| files.contains(&identity)))
    };
    if to_take(&top)? {
        take(&top, path, account, owners, watch)?;
    }
    if top.plain_folder() {
        let each: Each<'_> = &mut |entry, at, tell| {
            if !to_take(entry)? {
                return Ok(());
            }
            take(entry, at, account, owners, tell)
        };
        below(&top, path, 1, access::TAKE, watch, each)?;
    }
    Ok(())
}

/// Carries out one act of the plan for the account whose identifier the system writes as
/// `sid`, under the state root `root` (D-F19-67, D-F19-77).
pub(super) fn apply(root: &Path, act: &FolderAct, sid: &str) -> io::Result<()> {
    let sid = Sid::from_text(sid)
        .ok_or_else(|| io::Error::other("the account's identifier is not one"))?;
    apply_with(
        root,
        act,
        &sid,
        &Owners::of_a_system_root()?,
        &mut |_: Moment, _: &Path| {},
    )
}

/// [`apply`], giving a tree back to `owners` and telling `watch` each [`Moment`] of each
/// entry. Whatever is done to the path at one of them changes nothing of what the act
/// changes: the tests put a junction there.
fn apply_with(
    root: &Path,
    act: &FolderAct,
    account: &Sid,
    owners: &Owners,
    watch: Watch<'_>,
) -> io::Result<()> {
    for entry in windows_entries(act) {
        match entry {
            WindowsEntry::Grant {
                path,
                rights,
                inherit,
            } => {
                let never = if rights == rights::PASS {
                    "a link is never passed through"
                } else {
                    "a link is never given to the account"
                };
                // What the store holds is read, and never run: a file of it is given reading
                // alone (D-F19-79).
                let of_the_store = path
                    .strip_prefix(root)
                    .is_ok_and(|under| under.starts_with(super::STORE));
                let rights = if rights == rights::READ_RUN && of_the_store {
                    rights::READ
                } else {
                    rights
                };
                match grant(root, &path, account, (rights, inherit), never, watch) {
                    // A tree that is not there has nothing to share.
                    Err(error) if gone(&error) && matches!(act, FolderAct::Share { .. }) => {}
                    other => other?,
                }
            }
            WindowsEntry::GiveBack { path } => give_back(root, &path, account, owners, watch)?,
        }
    }
    Ok(())
}

/// Which part of readying a step's folder met a refusal: what the folder then lacks (spec
/// F10, D-F10-87).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Its access list.
    List,
    /// Its label.
    Label,
}

/// Makes one entry of a step's folder its owners' alone, and low: the access list of a folder
/// of `owners`' own, with nothing passed on to it from above, then the low label — for which
/// the entry is opened once more, since the right to set a label may have come with the list
/// just written.
fn low(entry: &Held, owners: &[Sid], stage: &mut Stage) -> io::Result<()> {
    *stage = Stage::List;
    entry.set_list(&List::of_owners(owners, entry.folder), control::PROTECTED)?;
    *stage = Stage::Label;
    let label = lists::low_label_descriptor(entry.folder)
        .ok_or_else(|| io::Error::other("the low label could not be made"))?;
    let again = os::opened_again(&entry.file, access::TAKE)?;
    os::set_security(&again, part::LABEL, &label)
}

/// Readies the step's folder `folder` under the state root `root` for a program at low
/// integrity that runs as `user`, whose identifier the system writes so (spec F10, D-F10-86;
/// F19, D-F19-68, D-F19-77): the folder and everything it already holds get the access list of
/// a folder of `user`'s own — `user`, the system's own account and the Administrators group,
/// nobody else, nothing from above — and the low label. Each through its own handle, reached
/// from the root as an act's top is, and never below a link or a junction, which is left as
/// it is; so is a file with more than one name, whose other name may be anywhere on the volume.
/// `Err`: where it stopped, and why.
pub(crate) fn confine(root: &Path, folder: &Path, user: &str) -> Result<(), (Stage, io::Error)> {
    confine_with(root, folder, user, &mut |_: Moment, _: &Path| {})
}

/// [`confine`], telling `watch` each [`Moment`] of each entry: the tests put a junction there.
fn confine_with(
    root: &Path,
    folder: &Path,
    user: &str,
    watch: Watch<'_>,
) -> Result<(), (Stage, io::Error)> {
    let mut stage = Stage::List;
    let done = (|| {
        let known = |text: &str| {
            Sid::from_text(text).ok_or_else(|| io::Error::other("an identifier is not one"))
        };
        let owners = [
            known(user)?,
            known(lists::SYSTEM)?,
            known(lists::ADMINISTRATORS)?,
        ];
        let top = Place::of(root, folder)?.opened(access::CHANGE)?;
        if !top.plain_folder() {
            return Err(io::Error::other(
                "a step's folder is a folder, and never a link",
            ));
        }
        watch(Moment::Looked, folder);
        low(&top, &owners, &mut stage)?;
        let each: Each<'_> = &mut |entry, _, _| {
            if entry.link || entry.linked {
                return Ok(());
            }
            low(entry, &owners, &mut stage)
        };
        below(&top, folder, 1, access::CHANGE, watch, each)
    })();
    done.map_err(|error| (stage, error))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    //! Each act is tried on folders of the test's own, with a junction put where an entry was
    //! between the act's look at it and its change (D-F19-77): what the junction names must
    //! stay as it is, and what was opened must be what is changed. A junction needs no
    //! administrator, and neither does an access list on one's own folder; the account is an
    //! identifier no machine has, which a list may name all the same.
    //!
    //! Giving an entry to the Administrators group needs an administrator: as anyone else the
    //! tree is given back to the test's own account, which the system lets any account do,
    //! and what that leaves unproven is said where it is.

    use std::fs;
    use std::path::{Path, PathBuf};

    use super::super::{FolderAct, WindowsEntry, rights, windows_entries};
    use super::{
        Held, Moment, Owners, Place, Stage, access, apply_with, confine, gone, lists, os, part,
    };
    use crate::account::lists::Sid;

    /// An account no machine has.
    const ACCOUNT: &str = "S-1-5-21-1111111111-2222222222-3333333333-1500";

    /// The security of what is at `path` itself — a junction's own, never what it names — as
    /// one line: its access list, and its owner and its label where asked.
    fn security(path: &Path, parts: u32) -> String {
        let itself = os::open_as_itself(path, access::CHANGE).unwrap();
        lists::described(&os::security_of(&itself, parts).unwrap()).unwrap()
    }

    fn list(path: &Path) -> String {
        security(path, part::LIST)
    }

    /// A state root of the test's for the acts, and beside it what must stay as it is: a
    /// folder with a folder and a file in it.
    struct World {
        _temp: tempfile::TempDir,
        /// The state root the acts are tried under.
        root: PathBuf,
        /// The folder a junction is made to name.
        kept: PathBuf,
        /// What it and what it holds said of themselves when they were made.
        kept_as_made: Vec<(PathBuf, String)>,
        /// The account the acts are tried for.
        account: Sid,
        /// The test's own account.
        me: Sid,
        /// Whose a tree is once it is given back.
        owners: Owners,
        /// Whether the test may give an entry to the Administrators group.
        administrator: bool,
    }

    impl World {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("root");
            let kept = temp.path().join("elsewhere");
            fs::create_dir(&root).unwrap();
            fs::create_dir_all(kept.join("home")).unwrap();
            fs::write(kept.join("kept"), "not the account's").unwrap();
            fs::write(kept.join("home/made"), "nor this").unwrap();
            let kept_as_made = [
                kept.clone(),
                kept.join("home"),
                kept.join("kept"),
                kept.join("home/made"),
            ]
            .into_iter()
            .map(|path| {
                let said = security(&path, part::OWNER | part::LIST);
                (path, said)
            })
            .collect();
            let me = Sid::from_text(&os::testing::own_identifier()).unwrap();
            let administrator = os::testing::among_administrators();
            let known = |text: &str| Sid::from_text(text).unwrap();
            // The test's own account stays in the list, so that the test can still reach,
            // and at its end remove, what it gave back.
            let owners = Owners {
                owner: if administrator {
                    known(lists::ADMINISTRATORS)
                } else {
                    me.clone()
                },
                listed: vec![
                    known(lists::SYSTEM),
                    known(lists::ADMINISTRATORS),
                    me.clone(),
                ],
            };
            println!(
                "the acts are tried for {ACCOUNT}; the test is {}, an administrator: \
                 {administrator}",
                me.text()
            );
            Self {
                _temp: temp,
                root,
                kept,
                kept_as_made,
                account: known(ACCOUNT),
                me,
                owners,
                administrator,
            }
        }

        /// What a junction was made to name is as it was made: its owner and its list, and
        /// those of what it holds.
        fn kept_as_it_was(&self) {
            for (path, said) in &self.kept_as_made {
                assert_eq!(
                    &security(path, part::OWNER | part::LIST),
                    said,
                    "{}",
                    path.display()
                );
            }
        }

        fn apply(&self, act: &FolderAct) -> std::io::Result<()> {
            apply_with(
                &self.root,
                act,
                &self.account,
                &self.owners,
                &mut |_: Moment, _: &Path| {},
            )
        }

        /// The account's entry of `rights`, as a list says it.
        fn entry(rights: u32, pass_on: bool) -> String {
            let flags = if pass_on { "OICI" } else { "" };
            format!("(A;{flags};{rights:#x};;;{ACCOUNT})")
        }

        /// The list of an entry that was given back: the owners', and nobody else's.
        fn given_back(&self, folder: bool) -> String {
            let flags = if folder { "OICI" } else { "" };
            format!(
                "D:P(A;{flags};0x1f01ff;;;S-1-5-18)(A;{flags};0x1f01ff;;;S-1-5-32-544)\
                 (A;{flags};0x1f01ff;;;{})",
                self.me.text()
            )
        }
    }

    /// Puts a junction to `to` where `entry` is and keeps what was there beside it, under
    /// another name: what a process of the account's does between a look and a change.
    fn swap(entry: &Path, to: &Path) -> PathBuf {
        let mut moved = entry.as_os_str().to_owned();
        moved.push(".moved");
        let moved = PathBuf::from(moved);
        fs::rename(entry, &moved).unwrap();
        os::testing::make_junction(entry, to).unwrap();
        moved
    }

    /// Carries `act` out with `entry` swapped for a junction to `to` between the look at it
    /// and the change, and answers where what was at `entry` is now.
    fn with_a_swap(world: &World, act: &FolderAct, entry: &Path, to: &Path) -> PathBuf {
        let mut moved = None;
        apply_with(
            &world.root,
            act,
            &world.account,
            &world.owners,
            &mut |moment: Moment, path: &Path| {
                if moment == Moment::Looked && path == entry && moved.is_none() {
                    moved = Some(swap(entry, to));
                }
            },
        )
        .unwrap();
        moved.expect("the act was at the entry between its look and its change")
    }

    /// `Seal` and the root's own `Pass` are nothing on Windows, whatever stands there.
    #[test]
    fn seal_and_the_roots_pass_change_nothing() {
        let world = World::new();
        let before = list(&world.root);
        os::testing::make_junction(&world.root.join("services"), &world.kept).unwrap();
        for act in [
            FolderAct::Seal {
                folder: world.root.clone(),
            },
            FolderAct::Seal {
                folder: world.root.join("services"),
            },
            FolderAct::Pass {
                path: world.root.clone(),
                root: true,
            },
        ] {
            assert_eq!(windows_entries(&act), Vec::<WindowsEntry>::new());
            world.apply(&act).unwrap();
        }
        assert_eq!(list(&world.root), before);
        world.kept_as_it_was();
    }

    /// `Pass` lets the account through what it opened, never through what a junction put in
    /// its place names; a junction that stands there is refused. The entry is for that folder
    /// alone: what is in it gets nothing.
    #[test]
    fn pass_changes_what_it_opened_and_never_what_a_junction_names() {
        let world = World::new();
        let path = world.root.join("services");
        fs::create_dir_all(path.join("7")).unwrap();
        let inside_before = list(&path.join("7"));
        let act = FolderAct::Pass {
            path: path.clone(),
            root: false,
        };
        let moved = with_a_swap(&world, &act, &path, &world.kept);
        world.kept_as_it_was();
        assert!(
            list(&moved).starts_with(&format!("D:AI{}(A;", World::entry(rights::PASS, false))),
            "{}",
            list(&moved)
        );
        assert_eq!(list(&moved.join("7")), inside_before);
        let refused = world.apply(&act).unwrap_err();
        assert!(
            refused.to_string().contains("never passed through"),
            "{refused}"
        );
        world.kept_as_it_was();
    }

    /// `Own` gives the account what it opened and what is in it — each entry through its own
    /// handle, the walk going on below the folder it opened — never what a junction put in
    /// its place names; a junction that stands there is refused, and so is one where the
    /// secret's file should be.
    #[test]
    fn own_gives_what_it_opened_and_never_what_a_junction_names() {
        let world = World::new();
        let path = world.root.join("home");
        fs::create_dir_all(path.join("made")).unwrap();
        fs::write(path.join("made/file"), "x").unwrap();
        let act = FolderAct::Own {
            path: path.clone(),
            mode: 0o700,
        };
        let moved = with_a_swap(&world, &act, &path, &world.kept);
        world.kept_as_it_was();
        let folders = format!("D:AI{}(A;", World::entry(rights::MODIFY, true));
        let files = format!("D:AI{}(A;", World::entry(rights::MODIFY, false));
        assert!(list(&moved).starts_with(&folders), "{}", list(&moved));
        assert!(list(&moved.join("made")).starts_with(&folders));
        assert!(list(&moved.join("made/file")).starts_with(&files));
        let refused = world.apply(&act).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("a link is never given to the account")
        );
        world.kept_as_it_was();

        // The secret's file: read and write, for the file alone.
        let key = world.root.join("upstream.key");
        fs::write(&key, "secret").unwrap();
        let own_key = FolderAct::Own {
            path: key.clone(),
            mode: 0o600,
        };
        world.apply(&own_key).unwrap();
        assert!(
            list(&key).starts_with(&format!(
                "D:AI{}(A;",
                World::entry(rights::READ_WRITE, false)
            )),
            "{}",
            list(&key)
        );
        fs::remove_file(&key).unwrap();
        os::testing::make_junction(&key, &world.kept).unwrap();
        assert!(world.apply(&own_key).is_err(), "a junction is refused");
        world.kept_as_it_was();
    }

    /// `Share` shares what it opened and goes on below it, never below what a junction put in
    /// a folder's place names; a junction that stands in the tree is left as it is, and so
    /// is what it names. A tree that is not there has nothing to share; a top that is a
    /// junction is refused.
    #[test]
    fn share_changes_what_it_opened_and_never_what_a_junction_names() {
        let world = World::new();
        let top = world.root.join("models");
        let inner = top.join("box");
        fs::create_dir_all(&inner).unwrap();
        fs::write(inner.join("m.gguf"), "a model").unwrap();
        let act = FolderAct::Share { path: top.clone() };
        let moved = with_a_swap(&world, &act, &inner, &world.kept);
        world.kept_as_it_was();
        let folders = format!("D:AI{}(A;", World::entry(rights::READ_RUN, true));
        let files = format!("D:AI{}(A;", World::entry(rights::READ_RUN, false));
        assert!(list(&top).starts_with(&folders), "{}", list(&top));
        // What was opened is shared, and so is what is in it: the walk went on through the
        // handle it held, not through the name.
        assert!(list(&moved).starts_with(&folders));
        assert!(list(&moved.join("m.gguf")).starts_with(&files));
        // The junction now stands in the tree at the look: it is left as it is.
        let junction = list(&inner);
        world.apply(&act).unwrap();
        world.kept_as_it_was();
        assert_eq!(list(&inner), junction, "the junction's own list");

        world
            .apply(&FolderAct::Share {
                path: world.root.join("absent"),
            })
            .unwrap();
        world
            .apply(&FolderAct::Share {
                path: world.root.join("absent/deeper"),
            })
            .unwrap();
        let refused = world.apply(&FolderAct::Share {
            path: inner.clone(),
        });
        assert!(refused.is_err(), "a junction is never shared");
        world.kept_as_it_was();
    }

    /// `GiveBack` gives back what it opened, never what a junction put in an entry's place
    /// names: every entry of the tree is its owners' alone afterwards — the account's entries
    /// gone, and with them any that whoever could write the list had put there — and nothing
    /// is passed on to it from above. A junction that stands in the tree is given back
    /// itself, and never opened below.
    #[test]
    fn give_back_changes_what_it_opened_and_never_what_a_junction_names() {
        let world = World::new();
        let top = world.root.join("step");
        let inner = top.join("home");
        let made = inner.join("made");
        fs::create_dir_all(&inner).unwrap();
        fs::write(&made, "by the account").unwrap();
        // The tree is the account's, as a step's folder is while its program runs.
        world
            .apply(&FolderAct::Own {
                path: top.clone(),
                mode: 0o700,
            })
            .unwrap();
        assert!(list(&made).contains(ACCOUNT));
        // What an account that may write a list can do with it: everybody is let in.
        let everybody = Sid::from_text("S-1-1-0").unwrap();
        let held = Held::of(os::open_as_itself(&inner, access::CHANGE).unwrap()).unwrap();
        let read = held.security(part::LIST).unwrap();
        held.set_list(
            &read.list.unwrap().granted(&everybody, lists::FULL, true),
            read.control,
        )
        .unwrap();
        drop(held);
        assert!(list(&inner).contains("(A;OICI;0x1f01ff;;;S-1-1-0)"));

        let act = FolderAct::GiveBack { path: top.clone() };
        let moved = with_a_swap(&world, &act, &inner, &world.kept);
        world.kept_as_it_was();
        assert_eq!(list(&top), world.given_back(true));
        assert_eq!(list(&moved), world.given_back(true));
        assert_eq!(list(&moved.join("made")), world.given_back(false));
        // The junction now stands in the tree at the look: its own list is the owners', and
        // what it names is as it was.
        world.apply(&act).unwrap();
        world.kept_as_it_was();
        assert_eq!(list(&inner), world.given_back(true), "the junction itself");
        // A tree that is not there has nothing to give back.
        world
            .apply(&FolderAct::GiveBack {
                path: world.root.join("absent"),
            })
            .unwrap();
    }

    /// What the account owns is the owners' once it is given back. The tree is the test's own
    /// account's, which the acts are tried for here: as an administrator it becomes the
    /// Administrators group's; as anyone else the system lets an account give only to itself,
    /// so the owner is written and stays, and the change itself is proven where the test is
    /// an administrator.
    #[test]
    fn what_the_account_owns_is_given_to_the_owners() {
        let world = World::new();
        let top = world.root.join("step");
        let made = top.join("made");
        fs::create_dir(&top).unwrap();
        fs::write(&made, "by the account").unwrap();
        let owner_of = |path: &Path| {
            Held::of(os::open_as_itself(path, access::CHANGE).unwrap())
                .unwrap()
                .security(part::OWNER)
                .unwrap()
                .owner
                .unwrap()
                .text()
        };
        let me = world.me.text();
        if owner_of(&made) != me {
            // An administrator's files are the group's on some machines: made the test's own.
            for path in [&top, &made] {
                let held = Held::of(os::open_as_itself(path, access::TAKE).unwrap()).unwrap();
                os::set_security(&held.file, part::OWNER, &lists::owner_descriptor(&world.me))
                    .unwrap();
            }
        }
        assert_eq!(owner_of(&made), me);
        let act = FolderAct::GiveBack { path: top.clone() };
        let given_back = apply_with(
            &world.root,
            &act,
            &world.me,
            &world.owners,
            &mut |_: Moment, _: &Path| {},
        );
        if world.administrator {
            given_back.unwrap();
            for path in [&top, &made] {
                assert_eq!(owner_of(path), lists::ADMINISTRATORS, "{}", path.display());
            }
            assert_eq!(list(&made), world.given_back(false));
        } else {
            // The system lets an account give an entry only to itself: the owner is written
            // and the entry is the account's still, each time it is read again. The give-back
            // says so and fails; it never says an entry is given back that the account owns.
            let refused = given_back.unwrap_err();
            assert!(
                refused.to_string().contains("is not given back"),
                "{refused}"
            );
            assert_eq!(owner_of(&top), me);
            // Its list was written all the same.
            assert_eq!(list(&top), world.given_back(true));
            println!(
                "giving to the Administrators group needs an administrator: as the test's \
                 own account the give-back refuses to call the entry given back"
            );
        }
    }

    /// A-F19-47 (D-F19-84): a give-back leaves a file with more than one name as it is unless
    /// it is the account's own or one of the store's — as the top and below it. A file
    /// elsewhere of somebody else's keeps its owner and its list; a blob of the store given back
    /// by its built folder's name is the owners'; the account's own file with another name, as
    /// the top, is taken.
    #[test]
    fn a_give_back_takes_a_file_with_another_name_only_when_it_is_the_accounts_or_the_stores() {
        let world = World::new();
        let elsewhere = world.kept.join("kept");
        // Somebody else's, named where a step's folder was: the top is left as it is.
        fs::create_dir_all(world.root.join("tmp")).unwrap();
        let top = world.root.join("tmp/run_1-5");
        fs::hard_link(&elsewhere, &top).unwrap();
        world
            .apply(&FolderAct::GiveBack { path: top.clone() })
            .unwrap();
        world.kept_as_it_was();
        // Met below the top: left as it is, and what is beside it given back.
        let step = world.root.join("tmp/run_1-4");
        fs::create_dir_all(&step).unwrap();
        fs::write(step.join("own"), "one name").unwrap();
        fs::hard_link(&elsewhere, step.join("linked")).unwrap();
        world
            .apply(&FolderAct::GiveBack { path: step.clone() })
            .unwrap();
        world.kept_as_it_was();
        assert_eq!(list(&step.join("own")), world.given_back(false));

        // A blob of the store, given back by its built folder's name as the top.
        let blobs = world.root.join("store/blobs");
        let built = world.root.join("store/folders/f1");
        fs::create_dir_all(&blobs).unwrap();
        fs::create_dir_all(&built).unwrap();
        fs::write(blobs.join("aa11"), "a model").unwrap();
        fs::hard_link(blobs.join("aa11"), built.join("weights")).unwrap();
        world
            .apply(&FolderAct::GiveBack {
                path: built.join("weights"),
            })
            .unwrap();
        assert_eq!(list(&blobs.join("aa11")), world.given_back(false));

        // The account's own file with another name, as the top: taken. The acts are tried for
        // the test's own account here, which the file is made to be.
        let its_own = world.root.join("tmp/its-own");
        fs::write(&its_own, "the account's").unwrap();
        let held = Held::of(os::open_as_itself(&its_own, access::TAKE).unwrap()).unwrap();
        os::set_security(&held.file, part::OWNER, &lists::owner_descriptor(&world.me)).unwrap();
        drop(held);
        let named_again = world.root.join("tmp/run_1-6");
        fs::hard_link(&its_own, &named_again).unwrap();
        let given_back = apply_with(
            &world.root,
            &FolderAct::GiveBack { path: named_again },
            &world.me,
            &world.owners,
            &mut |_: Moment, _: &Path| {},
        );
        if world.administrator {
            given_back.unwrap();
        } else {
            // As in `what_the_account_owns_is_given_to_the_owners`: the test's own account can
            // give an entry only to itself, and the give-back says it is not given back.
            let refused = given_back.unwrap_err();
            assert!(
                refused.to_string().contains("is not given back"),
                "{refused}"
            );
        }
        // Taken either way: its list is the owners'.
        assert_eq!(list(&its_own), world.given_back(false));
    }

    /// The top of an act is reached from the state root one name at a time, and no name on
    /// the way is followed: with a junction one level above a top every act is refused, and
    /// what the junction leads to is as it was. A top outside the state root is refused too.
    #[test]
    fn a_junction_above_the_top_of_an_act_is_never_passed_through() {
        let world = World::new();
        os::testing::make_junction(&world.root.join("services"), &world.kept).unwrap();
        let top = world.root.join("services/home");
        assert!(
            top.join("made").is_file(),
            "by its path the junction leads there"
        );
        for act in [
            FolderAct::Pass {
                path: top.clone(),
                root: false,
            },
            FolderAct::Own {
                path: top.clone(),
                mode: 0o700,
            },
            FolderAct::Own {
                path: top.join("made"),
                mode: 0o600,
            },
            FolderAct::Share { path: top.clone() },
            FolderAct::GiveBack { path: top.clone() },
        ] {
            let refused = world.apply(&act).unwrap_err();
            assert!(
                refused.to_string().contains("a folder above it is a link"),
                "{act:?}: {refused}"
            );
            world.kept_as_it_was();
        }
        let refused = confine(&world.root, &top, &world.me.text()).unwrap_err();
        assert!(
            refused
                .1
                .to_string()
                .contains("a folder above it is a link")
        );
        world.kept_as_it_was();
        // A file on the way is no folder.
        fs::write(world.root.join("file"), "x").unwrap();
        let refused = world
            .apply(&FolderAct::Own {
                path: world.root.join("file/home"),
                mode: 0o700,
            })
            .unwrap_err();
        assert!(
            refused.to_string().contains("no folder") || gone(&refused),
            "{refused}"
        );
        // What is not under the state root is no act's to change.
        for outside in [world.kept.join("home"), world.root.join("../elsewhere")] {
            let refused = world
                .apply(&FolderAct::Own {
                    path: outside,
                    mode: 0o700,
                })
                .unwrap_err();
            assert!(
                refused
                    .to_string()
                    .contains("not a path under the state root"),
                "{refused}"
            );
        }
        world.kept_as_it_was();
    }

    /// The second look: the final path of what was opened must be its folder's, joined with
    /// its name. A folder renamed after it was opened is still the folder, and what is in it
    /// is opened from it all the same; an entry asked for by a name that is not its own — the
    /// short name the system keeps beside a long one, where the volume keeps them — is refused,
    /// and so is one held to be where it is not.
    #[test]
    fn an_entry_the_system_places_elsewhere_is_refused() {
        let world = World::new();
        let folder = world.root.join("services");
        fs::create_dir_all(folder.join("7")).unwrap();
        let held = Held::of(os::open_as_itself(&folder, access::PASS).unwrap()).unwrap();
        assert!(held.inside("7".as_ref(), access::PASS, true).is_ok());
        fs::rename(&folder, world.root.join("renamed")).unwrap();
        assert!(
            held.inside("7".as_ref(), access::PASS, true).is_ok(),
            "what is in a renamed folder is in it all the same"
        );
        // Held to be where it was before it was renamed, it is refused.
        let refused = held
            .inside_at(&folder, "7".as_ref(), access::PASS, true)
            .err()
            .expect("the folder is elsewhere now");
        assert!(
            refused.to_string().contains("places it elsewhere"),
            "{refused}"
        );
        let root = Held::of(os::open_as_itself(&world.root, access::PASS).unwrap()).unwrap();
        // The short name of a long one, where the volume keeps short names.
        fs::create_dir(world.root.join("a long folder name")).unwrap();
        if world.root.join("ALONGF~1").is_dir() {
            let refused = root
                .inside("ALONGF~1".as_ref(), access::PASS, true)
                .err()
                .expect("a name that is not the entry's own");
            assert!(
                refused.to_string().contains("places it elsewhere"),
                "{refused}"
            );
        } else {
            println!("this volume keeps no short names: nothing to ask for by one");
        }
        // One name, and nothing else, is ever opened from a folder.
        for not_one in ["renamed\\7", "renamed/7", "..", ".", "", "renamed:stream"] {
            assert!(
                root.inside(not_one.as_ref(), access::PASS, true).is_err(),
                "{not_one}"
            );
        }
        // An entry is opened as what it is, whatever it was tried as first.
        fs::write(world.root.join("file"), "x").unwrap();
        for folder_first in [true, false] {
            let file = root
                .inside("file".as_ref(), access::CHANGE, folder_first)
                .unwrap();
            assert!(!file.folder && !file.link);
            let folder = root
                .inside("renamed".as_ref(), access::CHANGE, folder_first)
                .unwrap();
            assert!(folder.plain_folder());
        }
        let absent = root.inside("absent".as_ref(), access::PASS, true).err();
        assert!(absent.is_some_and(|error| gone(&error)));
    }

    /// D-F19-77's question, answered by the system: a list set through a folder's handle is
    /// that folder's alone — nothing is passed on to what the folder already holds, to a
    /// junction in it, or through one. Only what is made in the folder afterwards gets the
    /// entry, from the system, as it is made.
    #[test]
    fn a_list_set_through_a_handle_is_passed_on_to_nothing() {
        let world = World::new();
        let top = world.root.join("engines");
        fs::create_dir_all(top.join("e/bin")).unwrap();
        fs::write(top.join("e/bin/run"), "#!").unwrap();
        os::testing::make_junction(&top.join("j"), &world.kept).unwrap();
        let below = [top.join("e"), top.join("e/bin"), top.join("e/bin/run")];
        let before: Vec<String> = below.iter().map(|path| list(path)).collect();
        let junction = list(&top.join("j"));
        // The top alone, as the first step of a grant does it.
        let held = Held::of(os::open_as_itself(&top, access::CHANGE).unwrap()).unwrap();
        super::give(&held, &world.account, rights::READ_RUN, true).unwrap();
        drop(held);
        assert!(list(&top).contains(&World::entry(rights::READ_RUN, true)));
        let after: Vec<String> = below.iter().map(|path| list(path)).collect();
        assert_eq!(after, before, "nothing below was changed");
        assert_eq!(list(&top.join("j")), junction);
        world.kept_as_it_was();
        // Made afterwards, in the folder: the system gives it the entry as it makes it.
        fs::write(top.join("new"), "x").unwrap();
        let inherited = format!("(A;ID;{:#x};;;{ACCOUNT})", rights::READ_RUN);
        assert!(
            list(&top.join("new")).contains(&inherited),
            "{}",
            list(&top.join("new"))
        );
        // The whole grant: each entry through its own handle, the junction left as it is.
        world
            .apply(&FolderAct::Share { path: top.clone() })
            .unwrap();
        for path in &below {
            assert!(list(path).contains(ACCOUNT), "{}", path.display());
        }
        assert_eq!(list(&top.join("j")), junction);
        world.kept_as_it_was();
        // Done again, nothing is written: the lists are as they were.
        let once: Vec<String> = below.iter().map(|path| list(path)).collect();
        world
            .apply(&FolderAct::Share { path: top.clone() })
            .unwrap();
        let twice: Vec<String> = below.iter().map(|path| list(path)).collect();
        assert_eq!(once, twice);
    }

    /// What is written is what the system reads: its own description of a folder that was
    /// granted and of one that was given back, and what a descriptor said of inheritance is
    /// kept by a grant.
    #[test]
    fn the_system_describes_what_was_written_as_what_was_meant() {
        let world = World::new();
        let folder = world.root.join("engines");
        fs::create_dir(&folder).unwrap();
        let described = |path: &Path| {
            os::testing::described(
                &os::open_as_itself(path, access::CHANGE).unwrap(),
                part::LIST,
            )
        };
        let before = described(&folder);
        assert!(before.starts_with("D:AI("), "{before}");
        world
            .apply(&FolderAct::Share {
                path: folder.clone(),
            })
            .unwrap();
        assert_eq!(
            described(&folder),
            before.replacen("D:AI", &format!("D:AI(A;OICI;0x1200a9;;;{ACCOUNT})"), 1)
        );
        world
            .apply(&FolderAct::GiveBack {
                path: folder.clone(),
            })
            .unwrap();
        assert_eq!(
            described(&folder),
            format!(
                "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{})",
                world.me.text()
            )
        );
        // Given back again, it is as it should be already, and stays so.
        world
            .apply(&FolderAct::GiveBack {
                path: folder.clone(),
            })
            .unwrap();
        assert_eq!(list(&folder), world.given_back(true));
    }

    /// The plan of an instance, act by act, on a root of the test's own: what each folder's
    /// list says of the account afterwards, and that giving the root back leaves none of it.
    #[test]
    fn the_acts_set_the_lists_the_plan_says_on_a_root_of_the_tests_own() {
        use fire_state::RelPath;

        use crate::env::System;

        let world = World::new();
        let root = &world.root;
        for folder in [
            "services/3/home/AppData",
            "services/3/tmp",
            "engines/e/bin",
            "models",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("config.json"), "{}").unwrap();
        fs::write(root.join("services/3/service.json"), "{}").unwrap();
        fs::write(root.join("services/3/upstream.key"), "k").unwrap();
        fs::write(root.join("models/m.gguf"), "m").unwrap();
        fs::write(root.join("engines/e/bin/run"), "#!").unwrap();
        let untouched = [
            root.clone(),
            root.join("config.json"),
            root.join("services/3/service.json"),
        ];
        let before: Vec<String> = untouched.iter().map(|path| list(path)).collect();

        let key = RelPath::new("services/3/upstream.key").unwrap();
        let instance = RelPath::new("services/3").unwrap();
        for act in super::super::plan(root, &instance, System::Windows, Some(&key), None) {
            world.apply(&act).unwrap();
        }
        let has = |rel: &str, rights: u32, pass_on: bool| {
            let said = list(&root.join(rel));
            assert!(
                said.starts_with(&format!("D:AI{}(A;", World::entry(rights, pass_on))),
                "{rel}: {said}"
            );
        };
        has("services", rights::PASS, false);
        has("services/3", rights::PASS, false);
        has("services/3/home", rights::MODIFY, true);
        has("services/3/home/AppData", rights::MODIFY, true);
        has("services/3/tmp", rights::MODIFY, true);
        has("services/3/upstream.key", rights::READ_WRITE, false);
        has("engines", rights::READ_RUN, true);
        has("engines/e/bin/run", rights::READ_RUN, false);
        has("models/m.gguf", rights::READ_RUN, false);
        // The root's own list, the settings and Fire's records name the account nowhere.
        let after: Vec<String> = untouched.iter().map(|path| list(path)).collect();
        assert_eq!(after, before);

        world
            .apply(&FolderAct::GiveBack { path: root.clone() })
            .unwrap();
        for (rel, folder) in [
            ("", true),
            ("services/3/home/AppData", true),
            ("services/3/upstream.key", false),
            ("engines/e/bin/run", false),
            ("config.json", false),
        ] {
            assert_eq!(list(&root.join(rel)), world.given_back(folder), "{rel}");
        }
    }

    /// A-F19-42 (D-F19-79), through handles: what a start hands the engine to read — a model's
    /// blob as the store keeps it — is given to the account for reading, the two folders above
    /// it for passing through and nothing else, and the blob beside it is as it was.
    #[test]
    fn what_a_start_hands_the_engine_is_given_for_reading_and_nothing_beside_it() {
        use fire_state::RelPath;

        let world = World::new();
        let blobs = world.root.join("store/blobs");
        fs::create_dir_all(&blobs).unwrap();
        fs::write(blobs.join("aa11"), "a model").unwrap();
        fs::write(blobs.join("bb22"), "another").unwrap();
        let beside = list(&blobs.join("bb22"));
        let handed = [RelPath::new("store/blobs/aa11").unwrap()];
        for act in super::super::reads_plan(&world.root, &handed).unwrap() {
            world.apply(&act).unwrap();
        }
        let passed = format!("D:AI{}(A;", World::entry(rights::PASS, false));
        assert!(list(&world.root.join("store")).starts_with(&passed));
        assert!(list(&blobs).starts_with(&passed));
        // Reading, and not running: what the store holds is never a program.
        let read = format!("D:AI{}(A;", World::entry(rights::READ, false));
        assert!(
            list(&blobs.join("aa11")).starts_with(&read),
            "{}",
            list(&blobs.join("aa11"))
        );
        assert_eq!(list(&blobs.join("bb22")), beside);
        // A folder the store built is a tree, and its files are other names of blobs: one
        // share reaches the folders in it and its files — reading is given to a file with
        // more than one name, since nothing the account may write is walked by a share — and
        // the folder beside it is as it was.
        let built = world.root.join("store/folders/f1");
        fs::create_dir_all(built.join("unet")).unwrap();
        fs::create_dir_all(world.root.join("store/folders/f2")).unwrap();
        fs::hard_link(blobs.join("bb22"), built.join("unet/weights")).unwrap();
        let other = list(&world.root.join("store/folders/f2"));
        let handed = [RelPath::new("store/folders/f1").unwrap()];
        for act in super::super::reads_plan(&world.root, &handed).unwrap() {
            world.apply(&act).unwrap();
        }
        let read_tree = format!("D:AI{}(A;", World::entry(rights::READ, true));
        assert!(list(&built).starts_with(&read_tree), "{}", list(&built));
        assert!(list(&built.join("unet")).starts_with(&read_tree));
        assert!(list(&built.join("unet/weights")).starts_with(&read));
        assert!(
            list(&blobs.join("bb22")).starts_with(&read),
            "the blob is the same file"
        );
        assert_eq!(list(&world.root.join("store/folders/f2")), other);
        // A folder on the way that is not there is said as nothing found, which the
        // supervisor passes over; its share has nothing to share.
        let absent = [RelPath::new("envs/cc33").unwrap()];
        let said: Vec<Option<std::io::ErrorKind>> = super::super::reads_plan(&world.root, &absent)
            .unwrap()
            .iter()
            .map(|act| world.apply(act).err().map(|error| error.kind()))
            .collect();
        assert_eq!(said, [None, Some(std::io::ErrorKind::NotFound), None]);
    }

    /// Writes `list` — the entries a give-back leaves, and `also` allowed everything where one
    /// is named — on what is at `path`, as an account that may write the entry's list does.
    fn write_list(world: &World, path: &Path, also: Option<&Sid>) {
        let held = Held::of(os::open_as_itself(path, access::CHANGE).unwrap()).unwrap();
        let owners = lists::List::of_owners(&world.owners.listed, held.folder);
        let list = match also {
            Some(sid) => owners.granted(sid, lists::FULL, false),
            None => owners,
        };
        held.set_list(&list, lists::control::PROTECTED).unwrap();
    }

    /// A give-back decides nothing by a read made while the account may still change the entry. The
    /// list is written whatever was read — an entry that showed the owners' list at the look, and
    /// the account's again a moment later, is the owners' afterwards — and the entry is read again:
    /// one changed after it was written is written once more, and one changed every time is an
    /// error that names it, never a give-back.
    #[test]
    fn a_give_back_writes_the_list_whatever_it_read_and_reads_it_again() {
        let world = World::new();
        let top = world.root.join("step");
        let made = top.join("made");
        fs::create_dir(&top).unwrap();
        fs::write(&made, "by the account").unwrap();
        let act = FolderAct::GiveBack { path: top.clone() };

        // At the look the entry shows exactly the list a give-back leaves; once its owner has
        // been seen to, it names the account again.
        let mut flipped = 0;
        apply_with(
            &world.root,
            &act,
            &world.account,
            &world.owners,
            &mut |moment: Moment, path: &Path| {
                if path != made {
                    return;
                }
                match moment {
                    Moment::Looked => write_list(&world, &made, None),
                    Moment::OwnerSeenTo => {
                        flipped += 1;
                        write_list(&world, &made, Some(&world.account));
                    }
                    Moment::ListWritten => {}
                }
            },
        )
        .unwrap();
        assert_eq!(flipped, 1, "one round was enough");
        assert_eq!(list(&made), world.given_back(false));

        // Changed once after its list was written: read again, found the account's, and
        // written once more.
        let mut after = 0;
        apply_with(
            &world.root,
            &act,
            &world.account,
            &world.owners,
            &mut |moment: Moment, path: &Path| {
                if path == made && moment == Moment::ListWritten {
                    after += 1;
                    if after == 1 {
                        write_list(&world, &made, Some(&world.account));
                    }
                }
            },
        )
        .unwrap();
        assert_eq!(after, 2, "it was written a second time");
        assert_eq!(list(&made), world.given_back(false));

        // Changed every time: after three rounds it is an error that names the entry.
        let mut rounds = 0;
        let refused = apply_with(
            &world.root,
            &act,
            &world.account,
            &world.owners,
            &mut |moment: Moment, path: &Path| {
                if path == made && moment == Moment::ListWritten {
                    rounds += 1;
                    write_list(&world, &made, Some(&world.account));
                }
            },
        )
        .unwrap_err();
        assert_eq!(rounds, super::ROUNDS);
        assert!(
            refused.to_string().contains("is not given back")
                && refused.to_string().contains("made"),
            "{refused}"
        );
    }

    /// An entry the account does not own at the look, and takes before its list is written — it
    /// may, where it holds every right on it — is given back all the same: read again, it is the
    /// account's, and its owner is written in the next round. Taking an entry and giving it to the
    /// Administrators group both need an administrator.
    #[test]
    fn an_entry_the_account_takes_while_it_is_given_back_is_given_back() {
        let world = World::new();
        if !world.administrator {
            println!(
                "an entry is given away only by an administrator: nothing is tried, and this \
                 is owed to a Windows machine"
            );
            return;
        }
        let top = world.root.join("step");
        let made = top.join("made");
        fs::create_dir(&top).unwrap();
        fs::write(&made, "made by Fire").unwrap();
        let owner = |path: &Path, sid: &Sid| {
            let held = Held::of(os::open_as_itself(path, access::TAKE).unwrap()).unwrap();
            os::set_security(&held.file, part::OWNER, &lists::owner_descriptor(sid)).unwrap();
        };
        let owner_of = |path: &Path| {
            Held::of(os::open_as_itself(path, access::CHANGE).unwrap())
                .unwrap()
                .security(part::OWNER)
                .unwrap()
                .owner
                .unwrap()
                .text()
        };
        // Fire's: the Administrators group's, as what the service makes is.
        owner(&made, &world.owners.owner);
        let mut taken = 0;
        apply_with(
            &world.root,
            &FolderAct::GiveBack { path: top.clone() },
            &world.me,
            &world.owners,
            &mut |moment: Moment, path: &Path| {
                if path == made && moment == Moment::OwnerSeenTo && taken == 0 {
                    taken += 1;
                    // The account takes the entry, and as its owner will write its list.
                    owner(&made, &world.me);
                }
            },
        )
        .unwrap();
        assert_eq!(taken, 1);
        assert_eq!(owner_of(&made), lists::ADMINISTRATORS);
        assert_eq!(list(&made), world.given_back(false));
    }

    /// A right that lets the account write, or change a list or an owner, is never given to a file
    /// with more than one name, whose other name may lie outside the tree — whoever may write a
    /// folder a walk goes through can make such a name there. Met on the walk of an `Own` it gets
    /// nothing; where the top of an `Own` is one, the act is refused; a step's folder made low
    /// leaves it as it is. The file elsewhere keeps its list through all three, and through a share
    /// for reading too, being none of the store's files (D-F19-81).
    #[test]
    fn a_file_with_another_name_is_never_given_more_than_reading() {
        let world = World::new();
        let elsewhere = world.kept.join("kept");
        let home = world.root.join("home");
        fs::create_dir(&home).unwrap();
        fs::write(home.join("own"), "x").unwrap();
        fs::hard_link(&elsewhere, home.join("linked")).unwrap();
        world
            .apply(&FolderAct::Own {
                path: home.clone(),
                mode: 0o700,
            })
            .unwrap();
        assert!(list(&home.join("own")).contains(ACCOUNT));
        assert!(!list(&home.join("linked")).contains(ACCOUNT));
        world.kept_as_it_was();
        // As the top of an act that gives writing: refused.
        let key = world.root.join("upstream.key");
        fs::hard_link(&elsewhere, &key).unwrap();
        let refused = world
            .apply(&FolderAct::Own {
                path: key,
                mode: 0o600,
            })
            .unwrap_err();
        assert!(
            refused.to_string().contains("a file with another name"),
            "{refused}"
        );
        world.kept_as_it_was();
        // In a step's folder made low: left as it is, with what is beside it made low.
        let step = world.root.join("tmp/run_1-4");
        fs::create_dir_all(&step).unwrap();
        fs::write(step.join("own"), "x").unwrap();
        fs::hard_link(&elsewhere, step.join("linked")).unwrap();
        confine(&world.root, &step, &world.me.text()).unwrap();
        assert!(security(&step.join("own"), part::LABEL).contains("S-1-16-4096"));
        world.kept_as_it_was();
        assert!(!security(&elsewhere, part::LIST | part::LABEL).contains("S-1-16-4096"));
        // In a tree shared for reading it gets nothing either, being none of the store's files
        // (D-F19-81, A-F19-45): the file elsewhere keeps its list.
        let models = world.root.join("models");
        fs::create_dir(&models).unwrap();
        fs::hard_link(&elsewhere, models.join("linked")).unwrap();
        world
            .apply(&FolderAct::Share {
                path: models.clone(),
            })
            .unwrap();
        assert!(!list(&models.join("linked")).contains(ACCOUNT));
        world.kept_as_it_was();
    }

    /// A step's folder is made low through handles as an act is carried out: with a folder in
    /// it swapped for a junction between the look and the change, what was opened is what is
    /// made low, the walk goes on below it, and what the junction names is as it was. The
    /// folder itself swapped at its own look: what was opened is made low, and what the
    /// junction names is as it was.
    #[test]
    fn a_steps_folder_is_made_low_through_what_was_opened_and_never_what_a_junction_names() {
        let world = World::new();
        let me = world.me.text();
        let both = part::LIST | part::LABEL;
        for swapped in ["tmp/run_1-4/home", "tmp/run_1-4"] {
            let folder = world.root.join("tmp/run_1-4");
            let entry = world.root.join(swapped);
            fs::create_dir_all(folder.join("home")).unwrap();
            fs::write(folder.join("home/made"), "x").unwrap();
            let mut moved = None;
            super::confine_with(
                &world.root,
                &folder,
                &me,
                &mut |moment: Moment, path: &Path| {
                    if moment == Moment::Looked && path == entry && moved.is_none() {
                        moved = Some(swap(&entry, &world.kept));
                    }
                },
            )
            .unwrap();
            let moved = moved.expect("the walk was at the entry between its look and its change");
            world.kept_as_it_was();
            assert!(security(&moved, both).ends_with("S:(ML;OICI;0x1;;;S-1-16-4096)"));
            let made = if swapped.ends_with("home") {
                moved.join("made")
            } else {
                moved.join("home/made")
            };
            assert!(
                security(&made, both).ends_with("S:(ML;;0x1;;;S-1-16-4096)"),
                "the walk went on below what it opened"
            );
            // The junction stands where the entry was; cleared away for the next round.
            fs::remove_dir(&entry).unwrap();
            fs::remove_dir_all(world.root.join("tmp")).unwrap();
        }
    }

    /// A-F19-45 (D-F19-81): in a tree shared for reading, a file with more than one name is
    /// read only when it is one of the store's files — a built folder's file, a model's link —
    /// and gets nothing when it is any other file, which keeps its list wherever its other name
    /// is. A file with one name is shared as before.
    #[test]
    fn a_file_with_another_name_is_read_only_when_it_is_one_of_the_stores() {
        use fire_state::RelPath;

        let world = World::new();
        let blobs = world.root.join("store/blobs");
        fs::create_dir_all(&blobs).unwrap();
        fs::write(blobs.join("aa11"), "a model").unwrap();
        let models = world.root.join("models");
        fs::create_dir_all(models.join("linked")).unwrap();
        fs::hard_link(blobs.join("aa11"), models.join("linked/model.bin")).unwrap();
        fs::hard_link(world.kept.join("kept"), models.join("linked/elsewhere")).unwrap();
        fs::write(models.join("linked/own"), "one name").unwrap();
        world
            .apply(&FolderAct::Share {
                path: models.clone(),
            })
            .unwrap();
        let read = World::entry(rights::READ_RUN, false);
        assert!(list(&models.join("linked/model.bin")).contains(&read));
        assert!(list(&blobs.join("aa11")).contains(&read), "the same file");
        assert!(list(&models.join("linked/own")).contains(&read));
        assert!(!list(&models.join("linked/elsewhere")).contains(ACCOUNT));
        world.kept_as_it_was();

        // A built folder of the store, handed over by a start: read through each of its files.
        let built = world.root.join("store/folders/f1");
        fs::create_dir_all(built.join("unet")).unwrap();
        fs::write(blobs.join("bb22"), "weights").unwrap();
        fs::hard_link(blobs.join("bb22"), built.join("unet/weights")).unwrap();
        let handed = [RelPath::new("store/folders/f1").unwrap()];
        for act in super::super::reads_plan(&world.root, &handed).unwrap() {
            world.apply(&act).unwrap();
        }
        let store_read = World::entry(rights::READ, false);
        assert!(list(&built.join("unet/weights")).contains(&store_read));
        // A file of somebody else's, linked as the top of a share: refused, and kept as it was.
        fs::hard_link(world.kept.join("kept"), world.root.join("envs-file")).unwrap();
        let refused = world
            .apply(&FolderAct::Share {
                path: world.root.join("envs-file"),
            })
            .unwrap_err();
        assert!(
            refused.to_string().contains("none of the store's"),
            "{refused}"
        );
        world.kept_as_it_was();
    }

    /// A walk goes 256 folders deep and no deeper: a deeper tree is an error, and the act
    /// says where.
    #[test]
    fn a_tree_deeper_than_fire_walks_is_an_error() {
        let world = World::new();
        let top = world.root.join("deep");
        let mut deepest = top.clone();
        // The top, and one folder short of as many below it as a walk goes: the last of them
        // is still listed.
        for _ in 1..super::MOST_DEPTH {
            deepest.push("d");
        }
        fs::create_dir_all(&deepest).unwrap();
        let act = FolderAct::Share { path: top.clone() };
        world.apply(&act).unwrap();
        assert!(list(&deepest).contains(ACCOUNT));
        // One folder more, and the walk would have to list below the last it goes to.
        fs::create_dir(deepest.join("d")).unwrap();
        let refused = world.apply(&act).unwrap_err();
        assert!(
            refused.to_string().contains("deeper than Fire walks"),
            "{refused}"
        );
    }

    /// A step's folder made ready for a program at low integrity (F10 D-F10-86; F19
    /// D-F19-68): the folder and what it holds are their owners' alone and low, each through
    /// its own handle; a junction in it is left as it is, and so is what it names; a junction
    /// where the folder should be is refused. What the system reads of the folder's list is
    /// the list of a folder of the account's own.
    #[test]
    fn a_steps_folder_is_made_its_owners_alone_and_low_with_what_it_holds() {
        let world = World::new();
        let me = world.me.text();
        let folder = world.root.join("tmp/run_1-4");
        fs::create_dir_all(folder.join("home/AppData")).unwrap();
        fs::write(folder.join("home/made"), "x").unwrap();
        os::testing::make_junction(&folder.join("j"), &world.kept).unwrap();
        let junction = security(&folder.join("j"), part::LIST | part::LABEL);
        confine(&world.root, &folder, &me).unwrap();
        let said = |folder: bool| {
            let flags = if folder { "OICI" } else { "" };
            format!(
                "D:P(A;{flags};0x1f01ff;;;{me})(A;{flags};0x1f01ff;;;S-1-5-18)\
                 (A;{flags};0x1f01ff;;;S-1-5-32-544)S:(ML;{flags};0x1;;;S-1-16-4096)"
            )
        };
        let both = part::LIST | part::LABEL;
        assert_eq!(security(&folder, both), said(true));
        assert_eq!(security(&folder.join("home"), both), said(true));
        assert_eq!(security(&folder.join("home/AppData"), both), said(true));
        assert_eq!(security(&folder.join("home/made"), both), said(false));
        assert_eq!(security(&folder.join("j"), both), junction);
        world.kept_as_it_was();
        assert_eq!(
            os::testing::described(
                &os::open_as_itself(&folder, access::CHANGE).unwrap(),
                part::LIST
            ),
            crate::confine::own_list(&me)
        );
        // Made afterwards: the system gives it the list and the label as it makes it.
        fs::write(folder.join("new"), "x").unwrap();
        assert!(
            security(&folder.join("new"), both).ends_with("S:(ML;ID;0x1;;;S-1-16-4096)"),
            "{}",
            security(&folder.join("new"), both)
        );
        // A junction where the folder should be, and a file, are refused.
        let refused = confine(&world.root, &folder.join("j"), &me).unwrap_err();
        assert_eq!(refused.0, Stage::List);
        fs::write(world.root.join("tmp/file"), "x").unwrap();
        assert!(confine(&world.root, &world.root.join("tmp/file"), &me).is_err());
        world.kept_as_it_was();
        // The place of the root itself is the root.
        assert!(
            Place::of(&world.root, &world.root)
                .unwrap()
                .holder
                .is_none()
        );
    }
}
