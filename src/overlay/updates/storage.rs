//! All children are single components opened relative to held directory
//! handles. Revalidate staged bytes on installation and before relaunch.
use super::{ASSET, Cancel, Package, Result, version};
use std::{
    ffi::{OsStr, OsString, c_void},
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
        STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND, UNICODE_STRING,
    },
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const BLOCKED: &str = "Check local folder access and free space.";
const UNSAFE: &str = "Use a local profile without admin rights.";
const PREFERENCE: &str = "Cannot save or read update settings.";
const PREF: &str = "automatic-v1.json";
const OPT_IN: &[u8] = b"{\"automatic\":true}\n";

// ABI subset of the Windows SDK. The existing windows-sys features omit
// Shell, FileSystem and WDK. All NT file operations here are synchronous.
#[repr(C)]
struct Attributes {
    length: u32,
    root: HANDLE,
    name: *const UNICODE_STRING,
    flags: u32,
    security: *const c_void,
    quality: *const c_void,
}
#[repr(C)]
#[derive(Default)]
struct IoStatus {
    status: usize,
    information: usize,
}
#[repr(C)]
#[derive(Default)]
struct StandardInfo {
    allocation: i64,
    size: i64,
    links: u32,
    deleting: u8,
    directory: u8,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFolderPathW(
        hwnd: HANDLE,
        folder: i32,
        token: HANDLE,
        flags: u32,
        path: *mut u16,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileInformationByHandleEx(file: HANDLE, class: i32, info: *mut c_void, len: u32) -> i32;
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        file: *mut HANDLE,
        access: u32,
        attributes: *const Attributes,
        status: *mut IoStatus,
        allocation: *const i64,
        file_attributes: u32,
        share: u32,
        disposition: u32,
        options: u32,
        ea: *const c_void,
        ea_length: u32,
    ) -> i32;
    fn NtSetInformationFile(
        file: HANDLE,
        status: *mut IoStatus,
        info: *const c_void,
        len: u32,
        class: i32,
    ) -> i32;
}

fn standard_user() -> bool {
    let mut token = null_mut();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut read = 0;
    let size = size_of::<TOKEN_ELEVATION>() as u32;
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size,
            &mut read,
        );
        CloseHandle(token);
        ok != 0 && read == size && elevation.TokenIsElevated == 0
    }
}

const OPEN: u32 = 1;
const CREATE: u32 = 2;
const OPEN_IF: u32 = 3;
const DIRECTORY: u32 = 1;
const NON_DIRECTORY: u32 = 64;
const READ_ATTRIBUTES: u32 = 128;
const TRAVERSE: u32 = 32;
const DELETE: u32 = 65536;
const SYNCHRONIZE: u32 = 0x100000;
const SYNCHRONOUS: u32 = 32;
const OPEN_REPARSE_POINT: u32 = 0x200000;
const REPARSE: u32 = 0x400;
const SHARE_READ_WRITE: u32 = 3;
const MISSING: &str = "Folder or file missing.";
const TAKEN: &str = "Name already in use.";

fn single_file(file: &File) -> Result<()> {
    let mut info = StandardInfo::default();
    // FileStandardInfo returns the link count of this exact open file.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            1,
            (&mut info as *mut StandardInfo).cast(),
            size_of::<StandardInfo>() as u32,
        )
    } == 0
        || info.links != 1
        || info.deleting != 0
        || info.directory != 0
    {
        return Err(BLOCKED);
    }
    Ok(())
}

fn child(parent: &File, name: &OsStr, disposition: u32, kind: u32, access: u32) -> Result<File> {
    let mut wide: Vec<u16> = name.encode_wide().collect();
    if wide.is_empty()
        || wide.len() > 255
        || wide.iter().any(|v| matches!(*v, 0 | 47 | 58 | 92))
        || matches!(wide.last(), Some(32 | 46))
    {
        return Err(UNSAFE);
    }
    let length = (wide.len() * 2) as u16;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: wide.as_mut_ptr(),
    };
    let attr = Attributes {
        length: size_of::<Attributes>() as u32,
        root: parent.as_raw_handle(),
        name: &name,
        flags: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: null(),
        quality: null(),
    };
    let mut raw = null_mut();
    // Keep parents open without delete sharing. Files are exclusive.
    let share = if kind == DIRECTORY {
        SHARE_READ_WRITE
    } else if access == DELETE || access == GENERIC_READ {
        // A running image may have outstanding readers. Deny writes and renames.
        1
    } else {
        0
    };
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            access | READ_ATTRIBUTES | SYNCHRONIZE,
            &attr,
            &mut IoStatus::default(),
            null(),
            0,
            share,
            disposition,
            kind | SYNCHRONOUS | OPEN_REPARSE_POINT,
            null(),
            0,
        )
    };
    match status {
        STATUS_OBJECT_NAME_NOT_FOUND => return Err(MISSING),
        STATUS_OBJECT_NAME_COLLISION => return Err(TAKEN),
        0 => (),
        _ => return Err(BLOCKED),
    }
    // A successful synchronous open transfers one owned handle.
    let file = unsafe { File::from_raw_handle(raw) };
    if file.metadata().map_err(|_| BLOCKED)?.file_attributes() & REPARSE != 0 {
        return Err(UNSAFE);
    }
    if kind == NON_DIRECTORY {
        single_file(&file)?;
    }
    Ok(file)
}

pub(super) struct Store(Vec<File>);
impl Store {
    pub(super) fn local() -> Result<Self> {
        if !super::allowed() || !standard_user() {
            return Err(UNSAFE);
        }
        // CSIDL_LOCAL_APPDATA, current user, without CSIDL_FLAG_CREATE.
        let mut path = [0u16; 260];
        if unsafe { SHGetFolderPathW(null_mut(), 28, null_mut(), 0, path.as_mut_ptr()) } != 0 {
            return Err(UNSAFE);
        }
        let end = path.iter().position(|n| *n == 0).ok_or(UNSAFE)?;
        Self::at(Path::new(&OsString::from_wide(&path[..end])))
    }

    #[cfg(test)]
    pub(super) fn fixture(path: &Path) -> Result<Self> {
        Self::at(path)
    }

    fn at(path: &Path) -> Result<Self> {
        let mut parts = path.components();
        let Some(Component::Prefix(p)) = parts.next() else {
            return Err(UNSAFE);
        };
        let Prefix::Disk(letter) = p.kind() else {
            return Err(UNSAFE);
        };
        if parts.next() != Some(Component::RootDir) || parts.as_path().as_os_str().is_empty() {
            return Err(UNSAFE);
        }
        let drive = [letter as u16, 58, 92, 0];
        if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
            return Err(UNSAFE);
        }
        let root = OpenOptions::new()
            .access_mode(READ_ATTRIBUTES | TRAVERSE)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(0x02000000 | OPEN_REPARSE_POINT)
            .open(OsString::from_wide(&drive[..3]))
            .map_err(|_| UNSAFE)?;
        if root.metadata().map_err(|_| UNSAFE)?.file_attributes() & REPARSE != 0 {
            return Err(UNSAFE);
        }
        let mut store = Self(vec![root]);
        for p in parts {
            let Component::Normal(name) = p else {
                return Err(UNSAFE);
            };
            store.descend(name, OPEN)?;
        }
        Ok(store)
    }
    fn parent(&self) -> &File {
        self.0.last().expect("root handle")
    }
    fn descend(&mut self, name: &OsStr, mode: u32) -> Result<()> {
        let dir = child(self.parent(), name, mode, DIRECTORY, TRAVERSE)?;
        self.0.push(dir);
        Ok(())
    }
    fn updates(&mut self, mode: u32) -> Result<()> {
        self.descend(OsStr::new("MightyRust"), mode)?;
        self.descend(OsStr::new("Updates"), mode)
    }
    fn marker(&self) -> Result<File> {
        let file = child(
            self.parent(),
            OsStr::new(PREF),
            OPEN,
            NON_DIRECTORY,
            GENERIC_READ | DELETE,
        )?;
        Self::validate_marker(&file)?;
        Ok(file)
    }
    fn validate_marker(file: &File) -> Result<()> {
        let mut buf = Vec::new();
        file.take(OPT_IN.len() as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|_| PREFERENCE)?;
        if buf != OPT_IN {
            return Err(PREFERENCE);
        }
        Ok(())
    }
    // Opting out leaves the Updates directory in place. Only initialize
    // startup checks on first use of a new update profile.
    pub(super) fn initial(mut self, cancel: &Cancel) -> Result<bool> {
        cancel.active()?;
        self.descend(OsStr::new("MightyRust"), OPEN_IF)?;
        match self.descend(OsStr::new("Updates"), CREATE) {
            Ok(()) => {
                self.0.pop();
                self.0.pop();
                self.set_automatic(true, cancel)?;
                Ok(true)
            }
            Err(TAKEN) => {
                self.0.pop();
                self.automatic()
            }
            Err(_) => Err(PREFERENCE),
        }
    }

    pub(super) fn automatic(mut self) -> Result<bool> {
        match self.updates(OPEN).and_then(|_| self.marker()) {
            Ok(_) => Ok(true),
            Err(MISSING) => Ok(false),
            Err(_) => Err(PREFERENCE),
        }
    }
    pub(super) fn set_automatic(mut self, on: bool, cancel: &Cancel) -> Result<()> {
        if on {
            return self.write_opt_in(cancel, |file| file.write_all(OPT_IN));
        }
        cancel.active()?;
        self.updates(OPEN).map_err(|_| PREFERENCE)?;
        let file = self.marker().map_err(|_| PREFERENCE)?;
        cancel.commit()?;
        remove_marker(&file)
    }

    pub(super) fn write_opt_in(
        mut self,
        cancel: &Cancel,
        write: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
    ) -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        cancel.active()?;
        self.updates(OPEN_IF).map_err(|_| PREFERENCE)?;
        // Never reuse or clean up a name left by a different attempt.
        for _ in 0..32 {
            cancel.active()?;
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("automatic-{}-{id}.tmp", std::process::id());
            let mut file = match child(
                self.parent(),
                OsStr::new(&name),
                CREATE,
                NON_DIRECTORY,
                GENERIC_READ | GENERIC_WRITE | DELETE,
            ) {
                Err(TAKEN) => continue,
                Ok(file) => file,
                Err(_) => return Err(PREFERENCE),
            };
            let result = (|| {
                write(&mut file)
                    .and_then(|_| file.flush())
                    .and_then(|_| file.sync_all())
                    .and_then(|_| file.rewind())
                    .map_err(|_| PREFERENCE)?;
                Self::validate_marker(&file)?;
                single_file(&file)?;
                cancel.commit()?;
                publish(&file, self.parent(), PREF).map_err(|_| PREFERENCE)
            })();
            if result.is_err() {
                // Best effort by handle only. A crash can leave an inert .tmp.
                let _ = remove_marker(&file);
            }
            return result;
        }
        Err(PREFERENCE)
    }
}

fn remove_marker(file: &File) -> Result<()> {
    single_file(file)?;
    // FileDispositionInformation on the validated marker or our own new file.
    let remove = 1u8;
    if unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut IoStatus::default(),
            (&remove as *const u8).cast(),
            1,
            13,
        )
    } != 0
    {
        return Err(PREFERENCE);
    }
    Ok(())
}

impl Store {
    pub(super) fn stage(
        mut self,
        p: &Package,
        cancel: &Cancel,
        #[cfg(test)] before_publish: impl FnOnce(),
    ) -> Result<String> {
        cancel.active()?;
        p.offer.verify(&p.bytes)?;
        let tag = &p.offer.tag;
        version(tag.strip_prefix('v').ok_or(UNSAFE)?)?;
        cancel.active()?;
        self.updates(OPEN_IF)?;
        // Never reuse even an empty or interrupted version folder.
        for n in 1..=100 {
            cancel.active()?;
            let name = if n == 1 {
                tag.clone()
            } else {
                format!("{tag}-{n}")
            };
            match self.descend(OsStr::new(&name), CREATE) {
                Err(TAKEN) => continue,
                result => result?,
            }
            cancel.active()?;
            let mut file = child(
                self.parent(),
                OsStr::new("download.part"),
                CREATE,
                NON_DIRECTORY,
                GENERIC_READ | GENERIC_WRITE | DELETE,
            )?;
            for chunk in p.bytes.chunks(64 * 1024) {
                cancel.active()?;
                file.write_all(chunk).map_err(|_| BLOCKED)?;
            }
            cancel.active()?;
            file.sync_all()
                .and_then(|_| file.rewind())
                .map_err(|_| BLOCKED)?;
            let check = super::transport::receive(&mut file, p.offer.size, cancel)?;
            p.offer.verify(&check)?;
            #[cfg(test)]
            before_publish();
            single_file(&file)?;
            // Only this new, locked .part can become the final name.
            // Interrupted attempts stay inert and are never resumed.
            cancel.commit()?;
            publish(&file, self.parent(), ASSET)?;
            return Ok(name);
        }
        Err("Too many copies. Check the Updates folder.")
    }
}

fn publish(file: &File, folder: &File, name: &str) -> Result<()> {
    // FILE_RENAME_INFORMATION. Never replace a destination in the held directory.
    const CAPACITY: usize = 255;
    let length = name.encode_utf16().count();
    if length == 0
        || length > CAPACITY
        || name.contains(['/', '\\', ':', '\0'])
        || name.ends_with(['.', ' '])
    {
        return Err(UNSAFE);
    }
    #[repr(C)]
    struct Rename {
        flags: u32,
        root: HANDLE,
        bytes: u32,
        name: [u16; CAPACITY],
    }
    let mut info = Rename {
        flags: 0,
        root: folder.as_raw_handle(),
        bytes: (length * 2) as u32,
        name: [0; CAPACITY],
    };
    for (out, ch) in info.name.iter_mut().zip(name.encode_utf16()) {
        *out = ch;
    }
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut IoStatus::default(),
            (&info as *const Rename).cast(),
            size_of::<Rename>() as u32,
            10,
        )
    };
    if status != 0 {
        return Err(BLOCKED);
    }
    Ok(())
}

// Keep the verified executable and every parent locked until CreateProcess
// has opened the new image. Only the running program's own path is eligible.
pub(in crate::overlay) struct Restart {
    _directory: Store,
    _image: File,
    path: std::path::PathBuf,
}
impl Restart {
    pub(in crate::overlay) fn launch(self) -> std::io::Result<()> {
        std::process::Command::new(&self.path).spawn()?;
        Ok(())
    }
}

const DENIED: &str = "Cannot replace this copy. Check folder permissions.";
const BACKUP: &str = "Update interrupted. Keep the .bak file.";

impl Store {
    pub(super) fn install(self, folder: &str, offer: &super::Offer) -> Result<Restart> {
        let path = std::env::current_exe().map_err(|_| DENIED)?;
        self.replace(folder, offer, &path)
    }

    pub(super) fn replace(
        mut self,
        folder: &str,
        offer: &super::Offer,
        path: &Path,
    ) -> Result<Restart> {
        if version(offer.tag.strip_prefix('v').ok_or(UNSAFE)?)? <= version(super::CURRENT)? {
            return Err(UNSAFE);
        }
        self.updates(OPEN)?;
        self.descend(OsStr::new(folder), OPEN)?;
        let source = child(
            self.parent(),
            OsStr::new(ASSET),
            OPEN,
            NON_DIRECTORY,
            GENERIC_READ,
        )?;
        let read_checked = |file: &File| {
            let bytes = super::transport::receive(file, offer.size, &Cancel::default())?;
            offer.verify(&bytes)?;
            Ok(bytes)
        };
        let bytes = read_checked(&source)?;
        let directory = Self::at(path.parent().ok_or(DENIED)?)?;
        let parent = directory.parent();
        let name = path.file_name().and_then(OsStr::to_str).ok_or(DENIED)?;
        if !name.to_ascii_lowercase().ends_with(".exe") {
            return Err(DENIED);
        }
        // The staging directory may be on a different drive. Write next to
        // the app so both renames are local, without overwriting other files.
        let id = std::process::id();
        let temp = format!("mighty-{id}.part");
        let backup = format!("mighty-{}-{id}.bak", super::CURRENT);
        let mut next = child(
            parent,
            OsStr::new(&temp),
            CREATE,
            NON_DIRECTORY,
            GENERIC_READ | GENERIC_WRITE | DELETE,
        )
        .map_err(|_| DENIED)?;
        let result = (|| {
            next.write_all(&bytes)
                .and_then(|_| next.sync_all())
                .and_then(|_| next.rewind())
                .map_err(|_| BLOCKED)?;
            read_checked(&next)?;
            single_file(&next)?;
            let old =
                child(parent, OsStr::new(name), OPEN, NON_DIRECTORY, DELETE).map_err(|_| DENIED)?;
            publish(&old, parent, &backup).map_err(|_| DENIED)?;
            if publish(&next, parent, name).is_err() {
                publish(&old, parent, name).map_err(|_| BACKUP)?;
                return Err(DENIED);
            }
            Ok(())
        })();
        if let Err(msg) = result {
            let _ = remove_marker(&next);
            return Err(msg);
        }
        drop(next);
        let image = child(parent, OsStr::new(name), OPEN, NON_DIRECTORY, GENERIC_READ)?;
        read_checked(&image)?;
        Ok(Restart {
            _directory: directory,
            _image: image,
            path: path.to_owned(),
        })
    }
}
