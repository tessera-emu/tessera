//! Game folders through the Storage Access Framework: the user picks each
//! folder once in the system's picker and the app keeps read access to it,
//! with no storage permission. The work is done in `TesseraActivity`
//! (`java/`); this calls it over JNI.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::sync::Mutex;

use jni::objects::{JObject, JString, JValue};
use jni::{Env, JavaVM, jni_sig, jni_str};
use slint::android::AndroidApp;
use tessera_app::{FoundFile, GameFolders};

pub struct SafFolders {
    app: AndroidApp,
    /// `foldersVersion()` at the last listing; `None` before the first.
    listed_version: Mutex<Option<i32>>,
}

impl SafFolders {
    pub fn new(app: AndroidApp) -> Self {
        Self {
            app,
            listed_version: Mutex::new(None),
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
}

impl GameFolders for SafFolders {
    // One call lists everything: no progress to show.
    fn list(&self, _progress: &mut dyn FnMut(&[FoundFile])) -> Vec<FoundFile> {
        // Read the version first: a change during the listing shows next time.
        *self.listed_version.lock().unwrap() = self.version();
        let depth = tessera_app::library::DEPTH as i32;
        // Folders another system's games go in, as `folder_key` has them.
        let skip = tessera_app::library::OTHER_SYSTEMS.join("\n");
        let text = self.with_activity("listFiles", |env, activity| {
            let skip = env.new_string(&skip)?;
            let s = env
                .call_method(
                    activity,
                    jni_str!("listFiles"),
                    jni_sig!("(ILjava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Int(depth), JValue::Object(&skip)],
                )?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        text.unwrap_or_default()
            .lines()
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

    fn read(&self, location: &str) -> io::Result<Vec<u8>> {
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
        let mut file = unsafe { File::from_raw_fd(fd) };
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        Ok(data)
    }

    fn changed(&self) -> bool {
        match *self.listed_version.lock().unwrap() {
            None => true,
            listed => self.version() != listed,
        }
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

    fn names(&self) -> Vec<String> {
        let text = self.with_activity("folderNames", |env, activity| {
            let s = env
                .call_method(activity, jni_str!("folderNames"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            env.cast_local::<JString>(s)?.try_to_string(env)
        });
        text.unwrap_or_default().lines().map(folder_label).collect()
    }

    fn remove(&self, index: usize) {
        self.with_activity("removeFolder", |env, activity| {
            env.call_method(activity, jni_str!("removeFolder"), jni_sig!("(I)V"), &[JValue::Int(index as i32)])
                .map(drop)
        });
    }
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
