//! Game folders through the Storage Access Framework: the user picks each
//! folder once in the system's picker and the app keeps read access to it,
//! with no storage permission. The work is done in `TesseraActivity`
//! (`java/`); this calls it over JNI.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jni::objects::{JObject, JString, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use slint::android::AndroidApp;
use tessera_app::save_transfer::{SaveFile, SaveFolder, SaveFolderPicker};
use tessera_app::library::StorageAccess;
use tessera_app::{FoundFile, GameFolders, ReadSeek};

pub struct SafFolders {
    app: AndroidApp,
    /// `foldersVersion()` at the last listing; `None` before the first.
    listed_version: Mutex<Option<i32>>,
    /// `biosVersion()` when the BIOS folders were last listed.
    listed_bios: Mutex<Option<i32>>,
}

impl SafFolders {
    pub fn new(app: AndroidApp) -> Self {
        Self {
            app,
            listed_version: Mutex::new(None),
            listed_bios: Mutex::new(None),
        }
    }

    fn with_activity<T>(
        &self,
        what: &str,
        f: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
    ) -> Option<T> {
        with_activity(&self.app, what, f)
    }

    fn version(&self) -> Option<i32> {
        self.with_activity("foldersVersion", |env, activity| {
            env.call_method(activity, jni_str!("foldersVersion"), jni_sig!("()I"), &[])?
                .i()
        })
    }

    /// The folders' tree document ids.
    fn ids(&self) -> Vec<String> {
        let text = self.with_activity("folderNames", |env, activity| {
            let s = env
                .call_method(activity, jni_str!("folderNames"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        text.unwrap_or_default().lines().map(str::to_string).collect()
    }

    /// The document at `location`, opened to read.
    fn file(&self, location: &str) -> io::Result<File> {
        let fd = self
            .with_activity("openFile", |env, activity| {
                let uri = env.new_string(location)?;
                env.call_method(
                    activity,
                    jni_str!("openFile"),
                    jni_sig!("(Ljava/lang/String;)I"),
                    &[JValue::Object(&uri)],
                )?
                .i()
            })
            .unwrap_or(-1);
        if fd < 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the document can't be opened",
            ));
        }
        // Safety: `openFile` hands over a detached descriptor that nothing
        // else owns.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

impl GameFolders for SafFolders {
    // One call lists everything: no progress to show.
    fn list(&self, _progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
        // Read the version first: a change during the listing shows next time.
        *self.listed_version.lock().unwrap() = self.version();
        let depth = tessera_app::library::DEPTH as i32;
        // Folders another system's games go in, as `folder_key` has them.
        // And Tessera's own, which holds saves.
        let skip = tessera_app::library::OTHER_SYSTEMS.join("\n") + "\ntessera";
        let systems: Vec<&str> = tessera_app::library::system_folders().collect();
        let systems = systems.join("\n");
        let text = self.with_activity("listFiles", |env, activity| {
            let skip = env.new_string(&skip)?;
            let systems = env.new_string(&systems)?;
            let s = env
                .call_method(
                    activity,
                    jni_str!("listFiles"),
                    jni_sig!("(ILjava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Int(depth), JValue::Object(&skip), JValue::Object(&systems)],
                )?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        found_files(&text.unwrap_or_default())
    }

    fn list_firmware(&self) -> Option<Vec<FoundFile>> {
        let version = self.with_activity("biosVersion", |env, activity| {
            env.call_method(activity, jni_str!("biosVersion"), jni_sig!("()I"), &[])?.i()
        });
        // Once for each time the app starts, and when a folder is picked.
        let mut listed = self.listed_bios.lock().unwrap();
        if version.is_none() || *listed == version {
            return None;
        }
        *listed = version;
        drop(listed);
        let start = std::time::Instant::now();
        let depth = tessera_app::library::DEPTH as i32;
        let text = self.with_activity("listFirmware", |env, activity| {
            let s = env
                .call_method(activity, jni_str!("listFirmware"), jni_sig!("(I)Ljava/lang/String;"), &[JValue::Int(depth)])?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        let files = found_files(&text?);
        if !files.is_empty() {
            log::info!("BIOS folders: {} files in {:.2}s", files.len(), start.elapsed().as_secs_f32());
        }
        Some(files)
    }

    fn read(&self, location: &str) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        self.file(location)?.read_to_end(&mut data)?;
        Ok(data)
    }

    fn open(&self, location: &str) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(io::BufReader::new(self.file(location)?)))
    }

    fn changed(&self) -> bool {
        match *self.listed_version.lock().unwrap() {
            None => true,
            listed => self.version() != listed,
        }
    }

    fn leave(&self) {
        *self.listed_version.lock().unwrap() = self.version();
    }

    fn folder_count(&self) -> usize {
        self.with_activity("folderCount", |env, activity| {
            env.call_method(activity, jni_str!("folderCount"), jni_sig!("()I"), &[])?
                .i()
        })
        .unwrap_or(0)
        .max(0) as usize
    }

    fn can_add(&self) -> bool {
        true
    }

    fn add_folder(&self) {
        self.with_activity("pickFolder", |env, activity| {
            env.call_method(activity, jni_str!("pickFolder"), jni_sig!("()V"), &[])
                .map(drop)
        });
    }

    fn can_add_firmware(&self) -> bool {
        true
    }

    fn add_firmware_folder(&self) {
        self.with_activity("pickBiosFolder", |env, activity| {
            env.call_method(activity, jni_str!("pickBiosFolder"), jni_sig!("()V"), &[])
                .map(drop)
        });
    }

    fn firmware(&self) -> Vec<bool> {
        let kinds = self.with_activity("folderKinds", |env, activity| {
            let s = env
                .call_method(activity, jni_str!("folderKinds"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        kinds.unwrap_or_default().chars().map(|c| c == 'B').collect()
    }

    fn names(&self) -> Vec<String> {
        self.ids().iter().map(|id| folder_label(id)).collect()
    }

    fn paths(&self) -> Vec<PathBuf> {
        self.ids().iter().filter_map(|id| folder_path(id)).collect()
    }

    fn picked(&self) -> Vec<(PathBuf, bool)> {
        let firmware = self.firmware();
        let of = |i: usize| firmware.get(i).copied().unwrap_or(false);
        self.ids().iter().enumerate().filter_map(|(i, id)| Some((folder_path(id)?, of(i)))).collect()
    }

    fn volumes(&self) -> Vec<PathBuf> {
        let text = self.with_activity("volumes", |env, activity| {
            let s = env
                .call_method(activity, jni_str!("volumes"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        text.unwrap_or_default().lines().map(PathBuf::from).collect()
    }

    fn storage(&self) -> StorageAccess {
        let access = self.with_activity("storageAccess", |env, activity| {
            env.call_method(activity, jni_str!("storageAccess"), jni_sig!("()I"), &[])?
                .i()
        });
        match access {
            Some(2) => StorageAccess::Granted,
            Some(1) => StorageAccess::Ask,
            _ => StorageAccess::No,
        }
    }

    fn ask_storage(&self) {
        self.with_activity("askStorageAccess", |env, activity| {
            env.call_method(activity, jni_str!("askStorageAccess"), jni_sig!("()V"), &[])
                .map(drop)
        });
    }

    fn remove(&self, index: usize) {
        self.with_activity("removeFolder", |env, activity| {
            env.call_method(activity, jni_str!("removeFolder"), jni_sig!("(I)V"), &[JValue::Int(index as i32)])
                .map(drop)
        });
    }
}

/// `listFiles`' lines as files.
fn found_files(text: &str) -> Vec<FoundFile> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(FoundFile {
                name: fields.next()?.to_string(),
                folder: fields.next()?.to_string(),
                location: fields.next()?.to_string(),
                size: fields.next()?.parse().ok()?,
                modified: fields.next()?.parse().ok()?,
            })
        })
        .collect()
}

/// Run `f` with a JNI environment and `TesseraActivity`. Java exceptions are
/// logged and cleared; any error gives `None`.
pub(crate) fn with_activity<T>(
    app: &AndroidApp,
    what: &str,
    f: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    let vm = JavaVM::singleton().unwrap_or_else(|_| unsafe {
        // Safety: android-activity's pointer to the process's VM.
        JavaVM::from_raw(app.vm_as_ptr().cast())
    });
    let result = vm.attach_current_thread(|env| -> jni::errors::Result<T> {
        let raw: jni::sys::jobject = app.activity_as_ptr().cast();
        // Safety: android-activity holds this global reference for as
        // long as the activity, which outlives this call.
        let activity = unsafe { env.as_cast_raw::<JObject>(&raw)? };
        let result = f(env, &activity);
        if env.exception_check() {
            env.exception_describe();
            env.exception_clear();
        }
        result
    });
    result.map_err(|e| log::warn!("{what}: {e}")).ok()
}

/// A folder's tree document id as people know it: "primary:ROMs/gb" is
/// "Internal storage/ROMs/gb", "1234-ABCD:Games" is "SD card/Games".
fn folder_label(id: &str) -> String {
    match id.split_once(':') {
        Some(("primary", path)) => format!("Internal storage/{path}"),
        Some((_, path)) => format!("SD card/{path}"),
        None => id.to_string(),
    }
}

/// Where a tree document id's folder is: "primary:ROMs" is
/// `/storage/emulated/0/ROMs`, "1234-ABCD:Games" is
/// `/storage/1234-ABCD/Games`. `None` for a provider's that isn't storage.
fn folder_path(id: &str) -> Option<PathBuf> {
    let (volume, path) = id.split_once(':')?;
    let volume = match volume {
        "primary" => "emulated/0",
        // A volume's id is its file system's: 1234-ABCD, or a longer UUID.
        v if v.contains('-') && v.chars().all(|c| c.is_ascii_hexdigit() || c == '-') => v,
        _ => return None,
    };
    Some(Path::new("/storage").join(volume).join(path))
}

/// `takeSaveFolder()`: the saves folder picked, or empty.
fn take_save_folder(app: &AndroidApp) -> String {
    with_activity(app, "takeSaveFolder", |env, activity| {
        let s = env.call_method(activity, jni_str!("takeSaveFolder"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        env.cast_local::<JString>(s)?.try_to_string(env)
    })
    .unwrap_or_default()
}

/// `listSaveFolder(tree)`: its files, a line each; empty if it can't be read.
fn list_save_folder(app: &AndroidApp, tree: &str) -> String {
    with_activity(app, "listSaveFolder", |env, activity| {
        let tree = env.new_string(tree)?;
        let s = env
            .call_method(
                activity,
                jni_str!("listSaveFolder"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(&tree)],
            )?
            .l()?;
        env.cast_local::<JString>(s)?.try_to_string(env)
    })
    .unwrap_or_default()
}

/// Android's folder picker for another emulator's saves folder.
pub struct SafSavePicker {
    app: AndroidApp,
}

impl SafSavePicker {
    pub fn new(app: AndroidApp) -> Self {
        Self { app }
    }
}

impl SaveFolderPicker for SafSavePicker {
    fn ask(&self, retroarch: bool) {
        with_activity(&self.app, "pickSaveFolder", |env, activity| {
            env.call_method(activity, jni_str!("pickSaveFolder"), jni_sig!("(Z)V"), &[retroarch.into()]).map(drop)
        });
    }

    fn picked(&self) -> Option<Box<dyn SaveFolder>> {
        let picked = take_save_folder(&self.app);
        let (tree, id) = picked.split_once('\t')?;
        Some(Box::new(SafSaveFolder {
            app: self.app.clone(),
            tree: tree.to_string(),
            name: folder_label(id),
            path: folder_path(id),
        }))
    }
}

/// A saves folder picked through the Storage Access Framework.
struct SafSaveFolder {
    app: AndroidApp,
    /// The tree's URI.
    tree: String,
    name: String,
    path: Option<PathBuf>,
}

impl SaveFolder for SafSaveFolder {
    fn path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn list(&self) -> io::Result<Vec<SaveFile>> {
        let text = list_save_folder(&self.app, &self.tree);
        Ok(text
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let (name, folder, location) = (fields.next()?, fields.next()?, fields.next()?);
                let modified: u64 = fields.nth(1)?.parse().ok()?;
                Some(SaveFile {
                    folder: folder.to_string(),
                    name: name.to_string(),
                    modified: modified / 1000,
                    location: location.to_string(),
                })
            })
            .collect())
    }

    fn read(&self, file: &SaveFile) -> io::Result<Vec<u8>> {
        let fd = with_activity(&self.app, "openFile", |env, activity| {
            let uri = env.new_string(&file.location)?;
            env.call_method(activity, jni_str!("openFile"), jni_sig!("(Ljava/lang/String;)I"), &[JValue::Object(&uri)])?
                .i()
        })
        .unwrap_or(-1);
        if fd < 0 {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("{} can't be opened", file.name)));
        }
        // Safety: `openFile` hands over a detached descriptor that nothing
        // else owns.
        let mut data = Vec::new();
        unsafe { File::from_raw_fd(fd) }.read_to_end(&mut data)?;
        Ok(data)
    }

    fn write(&self, name: &str, data: &[u8]) -> io::Result<()> {
        let fd = with_activity(&self.app, "createFile", |env, activity| {
            let tree = env.new_string(&self.tree)?;
            let name = env.new_string(name)?;
            env.call_method(
                activity,
                jni_str!("createFile"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)I"),
                &[JValue::Object(&tree), JValue::Object(&name)],
            )?
            .i()
        })
        .unwrap_or(-1);
        if fd < 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{name} can't be written there")));
        }
        // Safety: `createFile` hands over a detached descriptor that nothing
        // else owns.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(data)?;
        file.sync_all()
    }
}
