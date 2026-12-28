// SPDX-License-Identifier: Apache-2.0
//! Windows' access lists, as the bytes the system keeps (spec F19, D-F19-77).
//!
//! The acts on the engines' account's folders read an entry's security through its handle and
//! write it back through the same handle, one entry at a time. What is written is made here,
//! from what was read: an identifier, an access list, a security descriptor and a folder's
//! listing are each a few fixed fields in a row, which the system documents and does not
//! change. Nothing in this file calls the system, so every function is tried on every system;
//! the Windows half tries the same bytes against the system itself.
//!
//! A value that does not have the documented shape is `None`, never a guess: an act then stops
//! and changes nothing.

/// The inheritance flags of an entry of a list.
pub(crate) mod flag {
    /// Files made in the folder get the entry (`OBJECT_INHERIT_ACE`).
    pub(crate) const FILES: u8 = 0x01;
    /// Folders made in the folder get the entry (`CONTAINER_INHERIT_ACE`).
    pub(crate) const FOLDERS: u8 = 0x02;
    /// The entry came from the folder above when this one was made (`INHERITED_ACE`).
    pub(crate) const INHERITED: u8 = 0x10;
}

/// The control bits of a security descriptor.
pub(crate) mod control {
    /// The descriptor holds an access list (`SE_DACL_PRESENT`).
    pub(crate) const LIST: u16 = 0x0004;
    /// The descriptor holds the list the integrity label is kept in (`SE_SACL_PRESENT`).
    pub(crate) const LABEL: u16 = 0x0010;
    /// Asked of the system with [`INHERITS`]: without it the system drops that bit
    /// (`SE_DACL_AUTO_INHERIT_REQ`).
    pub(crate) const INHERITS_ASKED: u16 = 0x0100;
    /// The list's inherited entries are kept by the system's own tools
    /// (`SE_DACL_AUTO_INHERITED`).
    pub(crate) const INHERITS: u16 = 0x0400;
    /// Nothing is inherited from above (`SE_DACL_PROTECTED`).
    pub(crate) const PROTECTED: u16 = 0x1000;
    /// Every part is at an offset inside the descriptor (`SE_SELF_RELATIVE`).
    pub(crate) const SELF_RELATIVE: u16 = 0x8000;
}

/// Every right on a file or a folder (`FILE_ALL_ACCESS`).
pub(crate) const FULL: u32 = 0x001F_01FF;
/// The system's own account.
pub(crate) const SYSTEM: &str = "S-1-5-18";
/// The Administrators group.
pub(crate) const ADMINISTRATORS: &str = "S-1-5-32-544";
/// The integrity level "low".
pub(crate) const LOW: &str = "S-1-16-4096";

/// An entry that allows (`ACCESS_ALLOWED_ACE_TYPE`).
const ALLOW: u8 = 0;
/// An entry that denies (`ACCESS_DENIED_ACE_TYPE`).
const DENY: u8 = 1;
/// An integrity label (`SYSTEM_MANDATORY_LABEL_ACE_TYPE`).
const LABEL: u8 = 0x11;
/// What a label refuses a program of a lower level: writing
/// (`SYSTEM_MANDATORY_LABEL_NO_WRITE_UP`).
const NO_WRITE_UP: u32 = 0x1;
/// The list's own revision, where no entry names an object type (`ACL_REVISION`).
const REVISION: u8 = 2;
/// The length of a descriptor's fixed part, and of a list's.
const DESCRIPTOR_HEAD: u8 = 20;
const LIST_HEAD: usize = 8;
/// Where a descriptor keeps the offsets of its owner, of the list its label is in and of its
/// access list.
const OWNER_AT: usize = 4;
const LABEL_AT: usize = 12;
const LIST_AT: usize = 16;

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([pair[0], pair[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

/// A security identifier, as the system keeps it: a revision, a count, an authority of six
/// bytes and that many numbers of four.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sid(Vec<u8>);

impl Sid {
    /// The identifier the system writes as `text` (`S-1-5-32-544`). `None`: not one.
    pub(crate) fn from_text(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        if !matches!(parts.next(), Some("S" | "s")) || parts.next() != Some("1") {
            return None;
        }
        let authority = parts.next()?;
        let authority = match authority.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok()?,
            None => authority.parse::<u64>().ok()?,
        };
        if authority >= 1 << 48 {
            return None;
        }
        let numbers = parts
            .map(|part| part.parse::<u32>().ok())
            .collect::<Option<Vec<u32>>>()?;
        let count = u8::try_from(numbers.len())
            .ok()
            .filter(|count| *count <= 15)?;
        let mut bytes = vec![1, count];
        bytes.extend_from_slice(&authority.to_be_bytes()[2..]);
        for number in numbers {
            bytes.extend_from_slice(&number.to_le_bytes());
        }
        Some(Self(bytes))
    }

    /// The identifier that starts `bytes`, however much comes after it.
    fn at_start_of(bytes: &[u8]) -> Option<Self> {
        if *bytes.first()? != 1 {
            return None;
        }
        let count = usize::from(*bytes.get(1)?);
        if count > 15 {
            return None;
        }
        bytes.get(..8 + 4 * count).map(|own| Self(own.to_vec()))
    }

    /// The identifier as the system writes it.
    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        use std::fmt::Write as _;

        let mut authority = [0_u8; 8];
        authority[2..].copy_from_slice(&self.0[2..8]);
        let mut text = format!("S-1-{}", u64::from_be_bytes(authority));
        for number in self.0[8..].as_chunks::<4>().0 {
            let _ = write!(text, "-{}", u32::from_le_bytes(*number));
        }
        text
    }
}

/// One entry of a list: its kind, its flags, and what follows them — for an entry that allows
/// or denies, the rights and the identifier they are given to or kept from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    kind: u8,
    flags: u8,
    body: Vec<u8>,
}

impl Entry {
    /// `rights` allowed to `sid`, passed on to what is made in a folder where `pass_on` says so.
    fn allow(sid: &Sid, rights: u32, pass_on: bool) -> Self {
        let mut body = rights.to_le_bytes().to_vec();
        body.extend_from_slice(&sid.0);
        Self {
            kind: ALLOW,
            flags: if pass_on {
                flag::FILES | flag::FOLDERS
            } else {
                0
            },
            body,
        }
    }

    /// Whether the entry came from the folder above.
    const fn inherited(&self) -> bool {
        self.flags & flag::INHERITED != 0
    }

    /// Whom an entry that allows or denies names, or the level a label gives.
    fn names(&self) -> Option<Sid> {
        if [ALLOW, DENY, LABEL].contains(&self.kind) {
            Sid::at_start_of(self.body.get(4..)?)
        } else {
            None
        }
    }
}

/// An access list: its revision and its entries, in the system's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct List {
    revision: u8,
    entries: Vec<Entry>,
}

impl List {
    /// The list `bytes` starts with.
    fn read(bytes: &[u8]) -> Option<Self> {
        let revision = *bytes.first()?;
        let size = usize::from(u16_at(bytes, 2)?);
        let count = u16_at(bytes, 4)?;
        let bytes = bytes.get(..size)?;
        let mut entries = Vec::new();
        let mut at = LIST_HEAD;
        for _ in 0..count {
            let size = usize::from(u16_at(bytes, at + 2)?);
            let entry = bytes.get(at..at.checked_add(size)?)?;
            entries.push(Entry {
                kind: *entry.first()?,
                flags: *entry.get(1)?,
                body: entry.get(4..)?.to_vec(),
            });
            at += size;
        }
        Some(Self { revision, entries })
    }

    /// The list as the system keeps it. `None`: longer than a list can be.
    fn bytes(&self) -> Option<Vec<u8>> {
        let mut bytes = vec![self.revision.max(REVISION), 0, 0, 0];
        bytes.extend_from_slice(&u16::try_from(self.entries.len()).ok()?.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        for entry in &self.entries {
            let size = u16::try_from(4 + entry.body.len()).ok()?;
            bytes.extend_from_slice(&[entry.kind, entry.flags]);
            bytes.extend_from_slice(&size.to_le_bytes());
            bytes.extend_from_slice(&entry.body);
        }
        let size = u16::try_from(bytes.len()).ok()?;
        bytes[2..4].copy_from_slice(&size.to_le_bytes());
        Some(bytes)
    }

    /// This list with `rights` allowed to `sid` as an entry of its own (D-F19-67): the entries
    /// of its own that already allowed `sid` anything are replaced, every other entry stays,
    /// and so does what came from above. The new entry stands where the system's order puts an
    /// entry that allows: after the entries of its own that deny.
    pub(crate) fn granted(&self, sid: &Sid, rights: u32, pass_on: bool) -> Self {
        let mut entries: Vec<Entry> = self
            .entries
            .iter()
            .filter(|entry| {
                entry.kind != ALLOW || entry.inherited() || entry.names().as_ref() != Some(sid)
            })
            .cloned()
            .collect();
        let at = entries
            .iter()
            .position(|entry| entry.inherited() || entry.kind != DENY)
            .unwrap_or(entries.len());
        entries.insert(at, Entry::allow(sid, rights, pass_on));
        Self {
            revision: self.revision,
            entries,
        }
    }

    /// The list of an entry that is its owners' alone (D-F19-77): every right for each of
    /// `owners`, passed on to what is made in it when it is a folder, and no other entry.
    pub(crate) fn of_owners(owners: &[Sid], folder: bool) -> Self {
        Self {
            revision: REVISION,
            entries: owners
                .iter()
                .map(|owner| Entry::allow(owner, FULL, folder))
                .collect(),
        }
    }
}

/// A part of a descriptor: where it starts, or that the descriptor has none.
enum Part<'a> {
    Absent,
    From(&'a [u8]),
}

/// The part of the descriptor `bytes` whose offset is kept at `at`. `None`: the offset is no
/// place in the descriptor.
fn part(bytes: &[u8], at: usize) -> Option<Part<'_>> {
    match usize::try_from(u32_at(bytes, at)?).ok()? {
        0 => Some(Part::Absent),
        offset if offset >= usize::from(DESCRIPTOR_HEAD) => Some(Part::From(bytes.get(offset..)?)),
        _ => None,
    }
}

/// What an act reads of an entry's security.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Security {
    /// The descriptor's control bits.
    pub(crate) control: u16,
    /// The owner, when it was asked for.
    pub(crate) owner: Option<Sid>,
    /// The access list. `None`: the entry has none, which lets everybody do everything.
    pub(crate) list: Option<List>,
}

impl Security {
    /// What the descriptor `bytes` says, which the system hands over with every part at an
    /// offset inside it.
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let control = u16_at(bytes, 2)?;
        if *bytes.first()? != 1 || control & control::SELF_RELATIVE == 0 {
            return None;
        }
        let owner = match part(bytes, OWNER_AT)? {
            Part::From(owner) => Some(Sid::at_start_of(owner)?),
            Part::Absent => None,
        };
        let list = match part(bytes, LIST_AT)? {
            Part::From(list) if control & control::LIST != 0 => Some(List::read(list)?),
            _ => None,
        };
        Some(Self {
            control,
            owner,
            list,
        })
    }

    /// Whether nothing is inherited from above.
    pub(crate) const fn protected(&self) -> bool {
        self.control & control::PROTECTED != 0
    }
}

/// A descriptor with the control bits `control`, and one part: `bytes`, whose offset is kept
/// at `at`.
fn descriptor_of(control: u16, at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut descriptor = vec![1, 0];
    descriptor.extend_from_slice(&(control::SELF_RELATIVE | control).to_le_bytes());
    descriptor.extend_from_slice(&[0; 16]);
    descriptor[at..at + 4].copy_from_slice(&u32::from(DESCRIPTOR_HEAD).to_le_bytes());
    descriptor.extend_from_slice(bytes);
    descriptor
}

/// A descriptor that holds `list` and nothing else, for the system to set an entry's access
/// list from. `keep` is the control of the entry as it was read: whether its list is
/// protected from what the folder above passes on, and whether the system's tools keep its
/// inherited entries, stay as they were. `None`: the list is longer than a list can be.
pub(crate) fn list_descriptor(list: &List, keep: u16) -> Option<Vec<u8>> {
    let mut control = control::LIST | (keep & control::PROTECTED);
    if keep & control::INHERITS != 0 {
        control |= control::INHERITS | control::INHERITS_ASKED;
    }
    Some(descriptor_of(control, LIST_AT, &list.bytes()?))
}

/// A descriptor that holds the owner `owner` and nothing else.
pub(crate) fn owner_descriptor(owner: &Sid) -> Vec<u8> {
    descriptor_of(0, OWNER_AT, &owner.0)
}

/// A descriptor that holds the label "low" and nothing else (spec F10, D-F10-68): a program
/// of a lower level may not write, and what is made in a folder gets the label too. `None`:
/// never, but as [`list_descriptor`] says it.
pub(crate) fn low_label_descriptor(folder: bool) -> Option<Vec<u8>> {
    let label = List {
        revision: REVISION,
        entries: vec![Entry {
            kind: LABEL,
            ..Entry::allow(&Sid::from_text(LOW)?, NO_WRITE_UP, folder)
        }],
    };
    Some(descriptor_of(control::LABEL, LABEL_AT, &label.bytes()?))
}

/// The names in one answer of the system's listing of a folder (its `FILE_FULL_DIR_INFO`
/// records, one after another), each with whether it is a folder — as the listing said, which
/// an act never trusts: what an entry is, is read from its own handle once it is opened.
/// `.` and `..` are left out. `None`: the answer does not have the documented shape.
pub(crate) fn listed(answer: &[u8]) -> Option<Vec<(Vec<u16>, bool)>> {
    /// Where a record keeps its attributes, the length of its name in bytes, and the name.
    const ATTRIBUTES: usize = 56;
    const NAME_BYTES: usize = 60;
    const NAME: usize = 68;
    /// A folder's attribute (`FILE_ATTRIBUTE_DIRECTORY`).
    const FOLDER: u32 = 0x10;
    const DOT: u16 = b'.' as u16;

    let mut names = Vec::new();
    let mut at = 0_usize;
    loop {
        let record = answer.get(at..)?;
        let next = usize::try_from(u32_at(record, 0)?).ok()?;
        let folder = u32_at(record, ATTRIBUTES)? & FOLDER != 0;
        let length = usize::try_from(u32_at(record, NAME_BYTES)?).ok()?;
        let name: Vec<u16> = record
            .get(NAME..NAME.checked_add(length)?)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        if name != [DOT] && name != [DOT, DOT] {
            names.push((name, folder));
        }
        if next == 0 {
            return Some(names);
        }
        at = at.checked_add(next)?;
    }
}

/// The descriptor `bytes` as one line, in the shape of the system's description language with
/// every identifier and every right as a number — its owner, its access list and its label,
/// each where the descriptor holds it: what a test compares.
#[cfg(test)]
pub(crate) fn described(bytes: &[u8]) -> Option<String> {
    use std::fmt::Write as _;

    let entries = |text: &mut String, list: &List| {
        for entry in &list.entries {
            let kind = match entry.kind {
                ALLOW => "A".to_owned(),
                DENY => "D".to_owned(),
                LABEL => "ML".to_owned(),
                other => format!("#{other}"),
            };
            let mut flags = String::new();
            for (bit, word) in [
                (flag::FILES, "OI"),
                (flag::FOLDERS, "CI"),
                (0x04, "NP"),
                (0x08, "IO"),
                (flag::INHERITED, "ID"),
            ] {
                if entry.flags & bit != 0 {
                    flags.push_str(word);
                }
            }
            let rights = u32_at(&entry.body, 0).unwrap_or_default();
            let names = entry
                .names()
                .map_or_else(|| "?".to_owned(), |sid| sid.text());
            let _ = write!(text, "({kind};{flags};{rights:#x};;;{names})");
        }
    };
    let security = Security::read(bytes)?;
    let mut text = String::new();
    if let Some(owner) = &security.owner {
        let _ = write!(text, "O:{}", owner.text());
    }
    match &security.list {
        None => text.push_str("D:NO_ACCESS_CONTROL"),
        Some(list) => {
            text.push_str("D:");
            if security.protected() {
                text.push('P');
            }
            if security.control & control::INHERITS != 0 {
                text.push_str("AI");
            }
            entries(&mut text, list);
        }
    }
    if security.control & control::LABEL != 0
        && let Part::From(label) = part(bytes, LABEL_AT)?
    {
        text.push_str("S:");
        entries(&mut text, &List::read(label)?);
    }
    Some(text)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A descriptor as the system handed one over for a folder in a temporary folder of a
    /// person's: the owner, then a list of three entries that came from above.
    fn handed_over() -> Vec<u8> {
        let mut bytes = vec![1, 0, 0x04, 0x84];
        bytes.extend_from_slice(&20_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&48_u32.to_le_bytes());
        let person = Sid::from_text("S-1-5-21-1-2-3-1001").unwrap();
        assert_eq!(person.0.len(), 28);
        bytes.extend_from_slice(&person.0);
        let from_above = |sid: &Sid| Entry {
            flags: 0x13,
            ..Entry::allow(sid, FULL, true)
        };
        let list = List {
            revision: 2,
            entries: vec![
                from_above(&Sid::from_text(SYSTEM).unwrap()),
                from_above(&Sid::from_text(ADMINISTRATORS).unwrap()),
                from_above(&person),
            ],
        };
        bytes.extend_from_slice(&list.bytes().unwrap());
        bytes
    }

    #[test]
    fn an_identifier_is_read_from_its_text_and_written_back() {
        let administrators = Sid::from_text(ADMINISTRATORS).unwrap();
        assert_eq!(
            administrators.0,
            [1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0]
        );
        for text in [
            SYSTEM,
            ADMINISTRATORS,
            LOW,
            "S-1-5-21-3623811015-3361044348-30300820-1013",
            "S-1-1-0",
        ] {
            assert_eq!(Sid::from_text(text).unwrap().text(), text);
        }
        // An authority too large for ten digits is written in hexadecimal by the system.
        assert_eq!(
            Sid::from_text("S-1-0x10000000000-7").unwrap().text(),
            "S-1-1099511627776-7"
        );
        for not_one in [
            "",
            "S-1",
            "S-2-5-18",
            "X-1-5-18",
            "S-1-5-x",
            "S-1-5--18",
            "S-1-5-4294967296",
            "S-1-281474976710656-1",
            "S-1-5-1-2-3-4-5-6-7-8-9-10-11-12-13-14-15-16",
        ] {
            assert!(Sid::from_text(not_one).is_none(), "{not_one}");
        }
    }

    #[test]
    fn a_descriptor_is_read_as_the_system_hands_it_over() {
        let whole = handed_over();
        assert_eq!(
            described(&whole).unwrap(),
            "O:S-1-5-21-1-2-3-1001D:AI(A;OICIID;0x1f01ff;;;S-1-5-18)\
             (A;OICIID;0x1f01ff;;;S-1-5-32-544)(A;OICIID;0x1f01ff;;;S-1-5-21-1-2-3-1001)"
        );
        assert!(!Security::read(&whole).unwrap().protected());
        // Cut anywhere, it is not a descriptor: nothing is guessed.
        for length in 0..whole.len() {
            assert!(Security::read(&whole[..length]).is_none(), "{length}");
        }
        // One that is not laid out in one piece is not read either.
        let mut absolute = whole.clone();
        absolute[3] = 0x04;
        assert!(Security::read(&absolute).is_none());
        // Without a list, everybody may do everything, and it is said so.
        let mut none = whole;
        none[2] = 0;
        assert_eq!(
            described(&none).unwrap(),
            "O:S-1-5-21-1-2-3-1001D:NO_ACCESS_CONTROL"
        );
    }

    #[test]
    fn a_grant_replaces_the_accounts_own_entries_and_keeps_every_other() {
        let account = Sid::from_text("S-1-5-21-9-9-9-1500").unwrap();
        let security = Security::read(&handed_over()).unwrap();
        let list = security.list.unwrap();
        let text = |list: &List| described(&list_descriptor(list, security.control).unwrap());
        let read_run = list.granted(&account, 0x0012_00A9, true);
        assert_eq!(
            text(&read_run).unwrap(),
            "D:AI(A;OICI;0x1200a9;;;S-1-5-21-9-9-9-1500)(A;OICIID;0x1f01ff;;;S-1-5-18)\
             (A;OICIID;0x1f01ff;;;S-1-5-32-544)(A;OICIID;0x1f01ff;;;S-1-5-21-1-2-3-1001)"
        );
        // Granted again, nothing changes; granted other rights, the entry is replaced.
        assert_eq!(read_run.granted(&account, 0x0012_00A9, true), read_run);
        let modify = read_run.granted(&account, 0x0013_01BF, false);
        assert_eq!(
            text(&modify).unwrap(),
            "D:AI(A;;0x1301bf;;;S-1-5-21-9-9-9-1500)(A;OICIID;0x1f01ff;;;S-1-5-18)\
             (A;OICIID;0x1f01ff;;;S-1-5-32-544)(A;OICIID;0x1f01ff;;;S-1-5-21-1-2-3-1001)"
        );
        // An entry of its own that denies stays first, and one for the account that came from
        // above stays where it is.
        let everyone = Sid::from_text("S-1-1-0").unwrap();
        let mut with_more = modify.clone();
        with_more.entries.insert(
            0,
            Entry {
                kind: DENY,
                ..Entry::allow(&everyone, 0x0001_0000, false)
            },
        );
        with_more.entries.push(Entry {
            flags: flag::INHERITED,
            ..Entry::allow(&account, FULL, false)
        });
        assert_eq!(
            text(&with_more.granted(&account, 0x0012_00A9, false)).unwrap(),
            "D:AI(D;;0x10000;;;S-1-1-0)(A;;0x1200a9;;;S-1-5-21-9-9-9-1500)\
             (A;OICIID;0x1f01ff;;;S-1-5-18)(A;OICIID;0x1f01ff;;;S-1-5-32-544)\
             (A;OICIID;0x1f01ff;;;S-1-5-21-1-2-3-1001)(A;ID;0x1f01ff;;;S-1-5-21-9-9-9-1500)"
        );
    }

    #[test]
    fn a_descriptor_made_for_the_system_reads_back_as_what_was_asked() {
        let owners = [
            Sid::from_text(SYSTEM).unwrap(),
            Sid::from_text(ADMINISTRATORS).unwrap(),
        ];
        for (folder, text) in [
            (
                true,
                "D:P(A;OICI;0x1f01ff;;;S-1-5-18)(A;OICI;0x1f01ff;;;S-1-5-32-544)",
            ),
            (
                false,
                "D:P(A;;0x1f01ff;;;S-1-5-18)(A;;0x1f01ff;;;S-1-5-32-544)",
            ),
        ] {
            let made =
                list_descriptor(&List::of_owners(&owners, folder), control::PROTECTED).unwrap();
            assert_eq!(described(&made).unwrap(), text);
        }
        // What the entry said of inheritance is kept, and the bit the system would drop is
        // asked for with it.
        let read = Security::read(&handed_over()).unwrap();
        let again = list_descriptor(read.list.as_ref().unwrap(), read.control).unwrap();
        assert_eq!(u16_at(&again, 2), Some(0x8504));
        assert_eq!(
            Security::read(&again).unwrap().list,
            read.list,
            "the list is the one read"
        );
        let plain = list_descriptor(read.list.as_ref().unwrap(), 0).unwrap();
        assert_eq!(u16_at(&plain, 2), Some(0x8004));
        // An owner alone.
        assert_eq!(
            described(&owner_descriptor(&owners[1])).unwrap(),
            "O:S-1-5-32-544D:NO_ACCESS_CONTROL"
        );
        // The label, for a folder and for a file.
        for (folder, text) in [
            (true, "D:NO_ACCESS_CONTROLS:(ML;OICI;0x1;;;S-1-16-4096)"),
            (false, "D:NO_ACCESS_CONTROLS:(ML;;0x1;;;S-1-16-4096)"),
        ] {
            let made = low_label_descriptor(folder).unwrap();
            assert_eq!(described(&made).unwrap(), text);
        }
        // A list longer than a list can be is not made.
        let many = List {
            revision: 2,
            entries: vec![Entry::allow(&owners[0], FULL, false); 4000],
        };
        assert!(list_descriptor(&many, 0).is_none());
    }

    #[test]
    fn a_listing_gives_its_names_and_which_of_them_are_folders() {
        let record = |name: &str, attributes: u32, last: bool| {
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let mut bytes = vec![0_u8; 68];
            bytes[56..60].copy_from_slice(&attributes.to_le_bytes());
            bytes[60..64].copy_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(&units);
            while !bytes.len().is_multiple_of(8) {
                bytes.push(0);
            }
            if !last {
                let next = u32::try_from(bytes.len()).unwrap();
                bytes[..4].copy_from_slice(&next.to_le_bytes());
            }
            bytes
        };
        let answer: Vec<u8> = [
            record(".", 0x10, false),
            record("..", 0x10, false),
            record("home", 0x10, false),
            record("a junction", 0x410, false),
            record("m.gguf", 0x20, true),
        ]
        .concat();
        let names: Vec<(String, bool)> = listed(&answer)
            .unwrap()
            .into_iter()
            .map(|(name, folder)| (String::from_utf16(&name).unwrap(), folder))
            .collect();
        assert_eq!(
            names,
            [
                ("home".to_owned(), true),
                ("a junction".to_owned(), true),
                ("m.gguf".to_owned(), false)
            ]
        );
        for length in 0..answer.len() - 12 {
            assert!(listed(&answer[..length]).is_none(), "{length}");
        }
    }
}
