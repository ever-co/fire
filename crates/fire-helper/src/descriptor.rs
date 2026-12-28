// SPDX-License-Identifier: Apache-2.0
//! What a Windows security descriptor says of who may change a file or folder, read from the
//! text Windows gives it (spec F01, D-F01-62; spec F17, D-F17-88). Text alone: nothing here asks
//! the system, so every system's tests read it.

/// The service that owns Windows' own files.
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// Whether `account` is the machine's administrators: SYSTEM, the Administrators group, the
/// built-in administrator, or the service that installs Windows. Each as the text's short name
/// or its identifier.
pub(crate) fn administrators(account: &str) -> bool {
    let built_in_administrator = account.starts_with("S-1-5-21-") && account.ends_with("-500");
    built_in_administrator
        || matches!(
            account,
            "SY" | "BA" | "LA" | "S-1-5-18" | "S-1-5-32-544" | TRUSTED_INSTALLER
        )
}

/// The account that owns what `descriptor` is of.
pub(crate) fn owner(descriptor: &str) -> Option<&str> {
    let rest = descriptor.strip_prefix("O:")?;
    // The next part begins with its letter and a colon; no account's name holds a colon.
    let end = rest
        .find(':')
        .map_or(rest.len(), |colon| colon.saturating_sub(1));
    Some(&rest[..end]).filter(|owner| !owner.is_empty())
}

/// What something on the way to a program is, and so which rights replace the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// The program, or the folder it lies in: whoever writes there decides what is started.
    ProgramOrItsFolder,
    /// A folder further up: whoever may delete or rename what is in it, or the folder itself.
    Above,
}

impl Place {
    /// To delete it, to change its access list, or its owner; every right; every writing right.
    const TAKES_OVER: u32 = 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x1000_0000 | 0x4000_0000;
    /// To delete what is in a folder.
    const DELETES_WITHIN: u32 = 0x40;
    /// To write a file or add to it; of a folder, to add a file or a folder.
    const WRITES: u32 = 0x2 | 0x4;

    const fn rights(self) -> u32 {
        match self {
            Self::ProgramOrItsFolder => Self::TAKES_OVER | Self::DELETES_WITHIN | Self::WRITES,
            Self::Above => Self::TAKES_OVER | Self::DELETES_WITHIN,
        }
    }
}

/// Why an account other than the administrators' could replace the program, as the descriptor of
/// `place` says it, or `None` when none could.
pub(crate) fn replaceable(descriptor: &str, place: Place) -> Option<&'static str> {
    if !owner(descriptor).is_some_and(administrators) {
        return Some("is not the administrators'");
    }
    let written = "may be changed by an account that is no administrator";
    let Some(entries) = entries(descriptor) else {
        return Some(written);
    };
    entries
        .iter()
        .any(|entry| {
            !entry.only_below
                && !administrators(entry.account)
                && entry.rights & place.rights() != 0
        })
        .then_some(written)
}

/// A state root's grants, including those inherited only by its children, must all be for
/// SYSTEM or the Administrators group. At least one must apply to the root itself.
pub(crate) fn owners_only(descriptor: &str) -> bool {
    let Some(entries) = entries(descriptor) else {
        return false;
    };
    entries.iter().any(|entry| !entry.only_below)
        && entries
            .iter()
            .all(|entry| matches!(entry.account, "SY" | "BA" | "S-1-5-18" | "S-1-5-32-544"))
}

/// The ledger is readable by everyone, but only administrators may change it. Include grants
/// that apply to children alone: the next ledger file will inherit them (D-F01-62).
pub(crate) fn helper_writers_only(descriptor: &str) -> bool {
    if !owner(descriptor).is_some_and(administrators) {
        return false;
    }
    let Some(entries) = entries(descriptor) else {
        return false;
    };
    let read_execute = right("GR") | right("GX") | right("FR") | right("FX");
    entries
        .iter()
        .any(|entry| !entry.only_below && administrators(entry.account))
        && entries.iter().all(|entry| {
            entry.rights != u32::MAX
                && (administrators(entry.account) || entry.rights & !read_execute == 0)
        })
}

/// One entry of an access list that allows something.
struct Entry<'a> {
    rights: u32,
    account: &'a str,
    only_below: bool,
}

/// The allowing entries of the access list. `None`: there is no list, which allows everything to
/// everybody. A right that is not known counts as every right.
fn entries(descriptor: &str) -> Option<Vec<Entry<'_>>> {
    let (_, list) = descriptor.trim().split_once("D:")?;
    let mut list = list;
    while let Some(rest) = list
        .strip_prefix('P')
        .or_else(|| list.strip_prefix("AI"))
        .or_else(|| list.strip_prefix("AR"))
    {
        list = rest;
    }
    let mut entries = Vec::new();
    while !list.is_empty() {
        // A conditional entry may contain parentheses. Keep the whole condition in its own
        // entry, and conservatively count its grant whether or not its condition is true.
        let body = list.strip_prefix('(')?;
        let mut depth = 1;
        let end = body.find(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth == 0
        })?;
        let entry = &body[..end];
        list = &body[end + 1..];
        let fields: Vec<_> = entry.splitn(7, ';').collect();
        let [kind, flags, rights, _, _, account, ..] = fields.as_slice() else {
            return None;
        };
        match *kind {
            "A" | "OA" | "XA" | "ZA" => entries.push(Entry {
                rights: rights_of(rights),
                account,
                only_below: pairs(flags).any(|flag| flag == "IO"),
            }),
            "D" | "OD" | "XD" | "ZD" => {}
            _ => return None,
        }
    }
    Some(entries)
}

/// `text` two letters at a time.
fn pairs(text: &str) -> impl Iterator<Item = &str> {
    (0..text.len())
        .step_by(2)
        .map(|at| text.get(at..at + 2).unwrap_or_default())
}

/// The rights as the access mask they stand for: a number, or pairs of letters.
fn rights_of(text: &str) -> u32 {
    if text.is_empty() {
        return u32::MAX;
    }
    if let Some(number) = text.strip_prefix("0x") {
        return u32::from_str_radix(number, 16).unwrap_or(u32::MAX);
    }
    pairs(text).fold(0, |rights, pair| rights | right(pair))
}

/// One right by the two letters the descriptor language gives it.
fn right(pair: &str) -> u32 {
    match pair {
        "GA" => 0x1000_0000,
        "GX" => 0x2000_0000,
        "GW" => 0x4000_0000,
        "GR" => 0x8000_0000,
        "SD" => 0x1_0000,
        "RC" => 0x2_0000,
        "WD" => 0x4_0000,
        "WO" => 0x8_0000,
        "FA" => 0x1F_01FF,
        "FR" => 0x12_0089,
        "FW" => 0x12_0116,
        "FX" => 0x12_00A0,
        "CC" => 0x1,
        "DC" => 0x2,
        "LC" => 0x4,
        "SW" => 0x8,
        "RP" => 0x10,
        "WP" => 0x20,
        "DT" => 0x40,
        "LO" => 0x80,
        "CR" => 0x100,
        _ => u32::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Windows gives them for its own folders.
    const DRIVE: &str = "O:S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464G:SY\
        D:PAI(A;OICIIO;GA;;;CO)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)\
        (A;CI;LC;;;BU)(A;CIIO;DC;;;BU)(A;OICIIO;SDGXGWGR;;;AU)(A;;LC;;;AU)";
    const PROGRAMS: &str = "O:S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464G:SY\
        D:PAI(A;OICIIO;GA;;;CO)(A;;0x1301bf;;;SY)(A;;0x1301bf;;;BA)(A;OICIIO;GXGR;;;BU)\
        (A;;0x1200a9;;;BU)(A;;0x1200a9;;;AC)(A;;0x1200a9;;;S-1-15-2-2)";
    const MACHINE_DATA: &str = "O:SYG:SYD:PAI(A;OICIIO;GA;;;CO)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)\
        (A;OICI;0x1200a9;;;BU)(A;CI;DCLCRPCR;;;BU)";

    #[test]
    fn the_owner_is_read_with_its_short_name_or_its_identifier() {
        assert_eq!(owner("O:BAG:SYD:P(A;;FA;;;SY)"), Some("BA"));
        assert_eq!(
            owner("O:S-1-5-21-1-2-3-1001G:BAD:"),
            Some("S-1-5-21-1-2-3-1001")
        );
        assert_eq!(owner("O:SY"), Some("SY"));
        assert_eq!(owner("G:SYD:P(A;;FA;;;SY)"), None);
        assert_eq!(owner(""), None);
        for yes in ["SY", "BA", "LA", "S-1-5-32-544", "S-1-5-21-1-2-3-500"] {
            assert!(administrators(yes), "{yes}");
        }
        for no in [
            "BU",
            "AU",
            "WD",
            "CO",
            "S-1-5-21-1-2-3-1500",
            "S-1-5-21-1-2-3-1001",
            "",
        ] {
            assert!(!administrators(no), "{no}");
        }
    }

    #[test]
    fn a_program_below_windows_own_folders_is_the_administrators() {
        assert_eq!(replaceable(DRIVE, Place::Above), None);
        assert_eq!(replaceable(PROGRAMS, Place::Above), None);
        assert_eq!(replaceable(PROGRAMS, Place::ProgramOrItsFolder), None);
        // Everybody may add a file to the machine's data folder, and nobody may take one away.
        assert_eq!(replaceable(MACHINE_DATA, Place::Above), None);
        assert!(replaceable(MACHINE_DATA, Place::ProgramOrItsFolder).is_some());
        assert!(replaceable(DRIVE, Place::ProgramOrItsFolder).is_some());
    }

    #[test]
    fn a_machine_root_counts_object_conditional_and_inherited_only_grants() {
        let owners = "O:SYD:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)";
        assert!(owners_only(owners));
        for extra in [
            "(OA;;FA;;;BU)",
            "(XA;;FR;;;BU;(Member_of {SID(BA)}))",
            "(ZA;;FA;;;WD;(x))",
            "(A;OICIIO;FA;;;BU)",
            "(unknown;;FA;;;BU)",
            "(A;;FA)",
            "(A;;FA;;;BU",
        ] {
            assert!(!owners_only(&format!("{owners}{extra}")), "{extra}");
        }
        assert!(!owners_only("O:SYD:(A;OICIIO;FA;;;BA)"));
    }

    #[test]
    fn the_helper_checks_the_grants_left_after_replacing_those_for_the_named_accounts() {
        let folder = "O:BAG:SYD:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)";
        assert!(helper_writers_only(folder));
        assert!(helper_writers_only(
            "O:SYD:AI(A;ID;FA;;;S-1-5-32-544)(A;ID;FA;;;SY)(A;ID;FRFX;;;BU)"
        ));
        assert!(helper_writers_only(&format!("{folder}(A;;GRGX;;;AU)")));
        // /grant:r names BA, SY and BU. An unrelated explicit grant can still be there.
        for extra in [
            "(A;;0x1301bf;;;S-1-5-21-1-2-3-1001)",
            "(A;OICIIO;FW;;;AU)",
            "(A;;WD;;;WD)",
            "(A;;0x100;;;AU)",
            "(OA;;GW;;;BU)",
            "(XA;;FA;;;AU;(Member_of {SID(BA)}))",
            "(A;;??;;;AU)",
            "(unknown;;FR;;;BU)",
        ] {
            assert!(!helper_writers_only(&format!("{folder}{extra}")), "{extra}");
        }
        for invalid in [
            "O:BUD:P(A;;FA;;;BA)",
            "O:SYD:(A;OICIIO;FA;;;BA)",
            "O:SYD:NO_ACCESS_CONTROL",
            "O:SYD:",
            "",
        ] {
            assert!(!helper_writers_only(invalid), "{invalid}");
        }
    }

    #[test]
    fn what_another_account_owns_or_may_change_is_not() {
        for other in [
            "O:S-1-5-21-1-2-3-1001G:SYD:P(A;;FA;;;SY)(A;;FA;;;BA)",
            "O:BAG:SYD:P(A;;FA;;;SY)(A;;FA;;;S-1-5-21-1-2-3-1001)",
            "O:BAG:SYD:AI(A;OICIID;0x1301bf;;;AU)",
            "O:BAG:SYD:P(A;;SD;;;BU)",
            "O:BAG:SYD:P(A;;GRWD;;;BU)",
            "O:BAG:SYD:P(XA;;FA;;;WD;(Member_of {SID(BA)}))",
            "O:BAG:SYD:P(A;;??;;;BU)",
            "O:BAG:SYD:P(OA;;GW;;;BU)",
            "O:BAG:SYD:P(A;;;;;BU)",
            "O:BAG:SYD:P(unknown;;FA;;;BU)",
            "O:BAG:SYD:P(A;;FA)",
            "O:BAG:SYD:PNO_ACCESS_CONTROL",
            "O:BAG:SYD:NO_ACCESS_CONTROL",
            "O:BAG:SY",
            "",
        ] {
            assert!(replaceable(other, Place::Above).is_some(), "{other}");
            assert!(
                replaceable(other, Place::ProgramOrItsFolder).is_some(),
                "{other}"
            );
        }
        // Denied, or only to be read and started.
        let read = "O:BAG:SYD:P(D;;FA;;;WD)(A;;FA;;;SY)(A;;FRFX;;;BU)(A;;0x1200a9;;;AU)";
        assert_eq!(replaceable(read, Place::ProgramOrItsFolder), None);
    }
}
