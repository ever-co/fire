// SPDX-License-Identifier: Apache-2.0
//! Resolve an opaque selection against fresh removable-media inventory, never a caller's path.
use crate::{Error, LIMIT, MIN, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Drive {
    pub id: String,
    pub name: String,
    pub capacity: u64,
    pub confirmation: String,
    #[serde(skip)]
    path: String,
    #[serde(skip)]
    number: u64,
}

fn entry(path: String, number: u64, name: &str, capacity: u64, identity: &str) -> Option<Drive> {
    if identity.trim().is_empty()
        || !(MIN..LIMIT).contains(&capacity)
        || !capacity.is_multiple_of(512)
    {
        return None;
    }
    let id = crate::lower_hex(&Sha256::digest(format!(
        "{path}\0{number}\0{capacity}\0{identity}"
    )));
    let confirmation = format!("ERASE {}", id[..8].to_ascii_uppercase());
    Some(Drive {
        id,
        name: name.trim().replace(char::is_control, " "),
        capacity,
        confirmation,
        path,
        number,
    })
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        path::Path,
    };

    fn attr(dir: &Path, key: &str) -> Option<String> {
        fs::read_to_string(dir.join(key))
            .ok()
            .map(|s| s.trim().to_owned())
    }
    fn check(dir: &Path, mounts: &str, swap: &str) -> Option<Drive> {
        let real = dir.canonicalize().ok()?;
        let name = dir.file_name()?.to_str()?;
        if !name.starts_with("sd")
            || !name[2..].bytes().all(|b| b.is_ascii_lowercase())
            || attr(dir, "removable")? != "1"
            || attr(dir, "ro")? != "0"
            || attr(dir, "queue/logical_block_size")? != "512"
        {
            return None;
        }
        let usb = real
            .ancestors()
            .find(|p| p.join("idVendor").is_file() && p.join("idProduct").is_file())?;
        let seq = attr(dir, "diskseq")?;
        if seq.parse::<u64>().ok()? == 0 {
            return None;
        }
        let mut nodes = vec![dir.to_owned()];
        for child in fs::read_dir(dir).ok()? {
            let path = child.ok()?.path();
            if path.join("partition").is_file() {
                nodes.push(path);
            }
        }
        for node in nodes {
            let dev = attr(&node, "dev")?;
            if mounts
                .lines()
                .any(|line| line.split_ascii_whitespace().nth(2) == Some(dev.as_str()))
                || fs::read_dir(node.join("holders")).ok()?.next().is_some()
                || swap.lines().any(|line| {
                    line.split_ascii_whitespace()
                        .next()
                        .is_some_and(|p| p.starts_with(&format!("/dev/{name}")))
                })
            {
                return None;
            }
        }
        let capacity = attr(dir, "size")?.parse::<u64>().ok()?.checked_mul(512)?;
        let display = format!(
            "{} {} ({name})",
            attr(dir, "device/vendor")?,
            attr(dir, "device/model")?
        );
        let id = format!(
            "{}:{seq}:{}:{}",
            real.display(),
            attr(usb, "idVendor")?,
            attr(usb, "idProduct")?
        );
        let dev = attr(dir, "dev")?;
        let (major, minor) = dev.split_once(':')?;
        let number = libc::makedev(major.parse().ok()?, minor.parse().ok()?);
        entry(format!("/dev/{name}"), number, &display, capacity, &id)
    }
    #[test]
    fn fake_sysfs_rejects_mounted_swap_held_fixed_and_replaced_disks() {
        let temp = tempfile::tempdir().unwrap();
        let usb = temp.path();
        let disk = usb.join("sdb");
        for name in ["queue", "device", "holders", "sdb1/holders"] {
            fs::create_dir_all(disk.join(name)).unwrap();
        }
        for (key, value) in [
            ("idVendor", "1234"),
            ("idProduct", "abcd"),
            ("sdb/dev", "8:16"),
            ("sdb/removable", "1"),
            ("sdb/ro", "0"),
            ("sdb/diskseq", "41"),
            ("sdb/queue/logical_block_size", "512"),
            ("sdb/size", "31250000"),
            ("sdb/device/vendor", "Test"),
            ("sdb/device/model", "Stick"),
            ("sdb/sdb1/partition", "1"),
            ("sdb/sdb1/dev", "8:17"),
        ] {
            fs::write(usb.join(key), value).unwrap();
        }
        let first = check(&disk, "", "").unwrap();
        assert_eq!(first.capacity, MIN);
        assert!(check(&disk, "15 9 8:17 / / rw - ext4 /dev/sdb1 rw", "").is_none());
        assert!(check(&disk, "", "/dev/sdb1 partition 512 0 -2").is_none());
        fs::write(disk.join("diskseq"), "42").unwrap();
        assert_ne!(check(&disk, "", "").unwrap().id, first.id);
        for (key, bad, good) in [
            ("removable", "0", "1"),
            ("ro", "1", "0"),
            ("queue/logical_block_size", "4096", "512"),
        ] {
            fs::write(disk.join(key), bad).unwrap();
            assert!(check(&disk, "", "").is_none());
            fs::write(disk.join(key), good).unwrap();
        }
        fs::write(disk.join("sdb1/holders/dm-0"), "").unwrap();
        assert!(check(&disk, "", "").is_none());
    }
    pub(super) fn list() -> Result<Vec<Drive>> {
        let mounts = fs::read_to_string("/proc/self/mountinfo")?;
        let swaps = fs::read_to_string("/proc/swaps")?;
        Ok(fs::read_dir("/sys/block")?
            .filter_map(|d| check(&d.ok()?.path(), &mounts, &swaps))
            .collect())
    }
    pub(super) fn open(d: &Drive) -> Result<File> {
        let mut file = File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_EXCL | libc::O_SYNC)
            .open(&d.path)?;
        let meta = file.metadata()?;
        use std::io::{Seek, SeekFrom};
        if !meta.file_type().is_block_device()
            || meta.rdev() != d.number
            || rustix::fs::ioctl_blksszget(&file)? != 512
            || file.seek(SeekFrom::End(0))? != d.capacity
        {
            return Err(Error::other("USB device identity changed"));
        }
        Ok(file)
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::{
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        process::Command,
    };
    #[derive(serde::Deserialize)]
    struct Disk {
        number: u32,
        name: String,
        size: u64,
        identity: String,
    }
    // A fixed query. No target, user text, or path is interpolated into PowerShell.
    const INVENTORY: &str = r#"
        $env:PSModulePath="$PSHOME\Modules"
        $ErrorActionPreference='Stop'
        [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
        $removable=@(Get-CimInstance -ClassName Win32_DiskDrive | Where-Object {
          $_.Capabilities -contains 7
        } | Select-Object -ExpandProperty Index)
        $items=@(Get-Disk | Where-Object {
          ($removable -contains $_.Number) -and $_.BusType -eq 'USB' -and
          !$_.IsBoot -and !$_.IsSystem -and !$_.IsReadOnly -and !$_.IsClustered -and
          !$_.IsOffline -and $_.LogicalSectorSize -eq 512 -and $_.SerialNumber -and $_.UniqueId
        } | ForEach-Object {
          $disk=$_
          $parts=@()
          if ($disk.NumberOfPartitions -gt 0) { $parts=@(Get-Partition -DiskNumber $disk.Number) }
          if ($parts.Count -eq $disk.NumberOfPartitions -and !($parts | Where-Object {
              $_.IsBoot -or $_.IsSystem -or ([string]$_.DriveLetter -match '[A-Za-z]') -or
              ($_.AccessPaths | Where-Object { $_ -notlike '\\?\Volume{*' })
          })) {
            @{number=$disk.Number; name="$($disk.FriendlyName) (Disk $($disk.Number))"; size=$disk.Size; identity="$($disk.UniqueId)|$($disk.SerialNumber)|$($disk.Path)"}
          }
        })
        ConvertTo-Json -Compress -InputObject $items
    "#;
    pub(super) fn list() -> Result<Vec<Drive>> {
        // Creator may be elevated. An inherited SystemRoot or search path
        // does not establish where the operating system installed PowerShell.
        let system = windows_registry::LOCAL_MACHINE
            .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .and_then(|key| key.get_string("SystemRoot"))
            .map(std::path::PathBuf::from)
            .map_err(|_| Error::other("Cannot read the registered Windows directory"))?;
        if !system.is_absolute()
            || !matches!(system.components().next(), Some(std::path::Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        {
            return Err(Error::other("Invalid Windows directory"));
        }
        let exe = system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let answer = Command::new(exe)
            .env("SystemRoot", &system)
            .env("windir", &system)
            .env_remove("PSModulePath")
            .args(["-NonInteractive", "-NoProfile", "-Command", INVENTORY])
            .creation_flags(0x08000000)
            .output()?;
        if !answer.status.success() {
            return Err(Error::other(
                "Windows could not enumerate eligible USB media",
            ));
        }
        let disks: Vec<Disk> = serde_json::from_slice(&answer.stdout).map_err(Error::other)?;
        Ok(disks
            .into_iter()
            .filter_map(|d| {
                entry(
                    format!(r"\\.\PhysicalDrive{}", d.number),
                    d.number.into(),
                    &d.name,
                    d.size,
                    &d.identity,
                )
            })
            .collect())
    }
    pub(super) fn open(d: &Drive) -> Result<File> {
        File::options()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(0x80000000)
            .open(&d.path)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    use super::*;
    pub(super) fn list() -> Result<Vec<Drive>> {
        Ok(vec![])
    }
    pub(super) fn open(_: &Drive) -> Result<File> {
        Err(Error::other("Use a new image file on this system"))
    }
}

pub fn drives() -> Result<Vec<Drive>> {
    system::list()
}

pub(crate) fn resolve(
    list: Vec<Drive>,
    id: &str,
    confirmation: &str,
    backup: bool,
) -> Result<Drive> {
    let d = list
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| Error::other("USB device changed or is in use. Refresh the list"))?;
    if !backup || confirmation != d.confirmation {
        return Err(Error::other(
            "Confirm a backup and enter the exact erase phrase",
        ));
    }
    Ok(d)
}

pub(crate) fn open(d: &Drive) -> Result<File> {
    let verify = || -> Result<()> {
        if !drives()?.contains(d) {
            return Err(Error::other(
                "USB identity or availability changed. Select the device again",
            ));
        }
        Ok(())
    };
    verify()?;
    let file = system::open(d)?;
    verify()?;
    Ok(file)
}

#[test]
fn confirmation_bound_to_inserted_device() {
    let a = entry("probe".into(), 1, "sample", MIN, "original").unwrap();
    let b = entry("probe".into(), 1, "sample", MIN, "reinserted").unwrap();
    assert!(resolve(vec![a.clone()], &a.id, &a.confirmation, false).is_err());
    assert!(resolve(vec![a.clone()], &a.id, "ERASE", true).is_err());
    assert!(resolve(vec![b], &a.id, &a.confirmation, true).is_err());
    assert!(resolve(vec![a.clone()], &a.id, &a.confirmation, true).is_ok());
}
