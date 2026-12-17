//! An AppImage doesn't add itself to the desktop's app menu. Settings >
//! About offers to: it writes the channel's desktop entry into
//! `$XDG_DATA_HOME/applications` (`~/.local/share`), pointing at this
//! AppImage, and copies its icons into the user's hicolor theme. Choosing
//! again takes them out. Only shown when running from an AppImage (its
//! runtime sets `APPIMAGE` and `APPDIR`). When the AppImage an entry starts is
//! gone (moved or deleted), the next AppImage of the channel to start takes
//! the entry over, so opening a moved AppImage once mends the menu.

use std::path::{Path, PathBuf};

/// Where the app menu entry stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// No entry for this channel.
    Absent,
    /// An entry pointing at this AppImage.
    Added,
    /// An entry pointing at another copy (the AppImage moved, or another
    /// version added it).
    Elsewhere,
}

/// The running AppImage and the folder it's mounted at, if Tessera is
/// running from one.
fn appimage() -> Option<(PathBuf, PathBuf)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let dir = PathBuf::from(std::env::var_os("APPDIR")?);
    Some((image, dir))
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
fn data_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if Path::new(&d).is_absolute() => Some(PathBuf::from(d)),
        _ => Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")),
    }
}

/// The entry's marker: which AppImage it starts.
const MARKER: &str = "X-Tessera-AppImage=";

/// The menu entry's status at start, or None when not running from an
/// AppImage. An entry whose AppImage is gone (moved or deleted) is pointed
/// at this one first, so opening a moved AppImage once mends the menu.
pub fn status_at_start(app_id: &str) -> Option<Status> {
    let (image, dir) = appimage()?;
    let home = data_home()?;
    Some(mend(&home, app_id, &image, &dir))
}

/// The entry's status, after pointing it here if its AppImage is gone.
fn mend(home: &Path, app_id: &str, image: &Path, appdir: &Path) -> Status {
    let status = status_in(home, app_id, image);
    if status != Status::Elsewhere {
        return status;
    }
    match recorded(home, app_id) {
        Some(old) if !old.exists() => match add(home, app_id, image, appdir) {
            Ok(()) => {
                log::info!(
                    "app menu: its AppImage {} is gone; now it starts {}",
                    old.display(),
                    image.display()
                );
                refresh_caches(home);
                Status::Added
            }
            Err(e) => {
                log::warn!("app menu: couldn't point it at {}: {e}", image.display());
                status
            }
        },
        _ => status,
    }
}

/// The AppImage the entry says it starts.
fn recorded(home: &Path, app_id: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(entry_path(home, app_id)).ok()?;
    text.lines().find_map(|l| l.strip_prefix(MARKER)).map(PathBuf::from)
}

fn entry_path(home: &Path, app_id: &str) -> PathBuf {
    home.join("applications").join(format!("{app_id}.desktop"))
}

fn status_in(home: &Path, app_id: &str, image: &Path) -> Status {
    if !entry_path(home, app_id).is_file() {
        return Status::Absent;
    }
    match recorded(home, app_id) {
        Some(p) if p == image => Status::Added,
        _ => Status::Elsewhere,
    }
}

/// Add the entry (or point it at this AppImage), or take it out when it
/// already points here. Returns the new status.
pub fn toggle(app_id: &str) -> std::io::Result<Status> {
    let (image, dir) = appimage().ok_or_else(|| std::io::Error::other("not an AppImage"))?;
    let home = data_home().ok_or_else(|| std::io::Error::other("no home folder"))?;
    let status = if status_in(&home, app_id, &image) == Status::Added {
        remove(&home, app_id)?;
        Status::Absent
    } else {
        add(&home, app_id, &image, &dir)?;
        Status::Added
    };
    refresh_caches(&home);
    Ok(status)
}

fn add(home: &Path, app_id: &str, image: &Path, appdir: &Path) -> std::io::Result<()> {
    let template = std::fs::read_to_string(appdir.join(format!("{app_id}.desktop")))?;
    let entry = desktop_entry(&template, image);
    let path = entry_path(home, app_id);
    std::fs::create_dir_all(path.parent().unwrap())?;
    // Write then rename, so a menu never reads half an entry.
    let part = path.with_extension("desktop.part");
    std::fs::write(&part, entry)?;
    std::fs::rename(&part, &path)?;
    for (from, to) in icons(&appdir.join("usr/share/icons/hicolor"), home, app_id) {
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(&from, &to)?;
    }
    Ok(())
}

fn remove(home: &Path, app_id: &str) -> std::io::Result<()> {
    match std::fs::remove_file(entry_path(home, app_id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let theme = home.join("icons/hicolor");
    for size in std::fs::read_dir(&theme).into_iter().flatten().flatten() {
        for ext in ["png", "svg"] {
            let _ = std::fs::remove_file(size.path().join("apps").join(format!("{app_id}.{ext}")));
        }
    }
    Ok(())
}

/// The channel's icons in the AppImage, each with where it goes in the
/// user's theme.
fn icons(theme: &Path, home: &Path, app_id: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut found = Vec::new();
    for size in std::fs::read_dir(theme).into_iter().flatten().flatten() {
        for ext in ["png", "svg"] {
            let name = format!("{app_id}.{ext}");
            let from = size.path().join("apps").join(&name);
            if from.is_file() {
                let to = home.join("icons/hicolor").join(size.file_name()).join("apps").join(&name);
                found.push((from, to));
            }
        }
    }
    found
}

/// The AppImage's own desktop entry, made to start this AppImage: Exec
/// with its full path, TryExec so menus drop the entry if the file goes,
/// and the marker that says which AppImage it was.
fn desktop_entry(template: &str, image: &Path) -> String {
    let path = image.to_string_lossy();
    let mut out = String::new();
    let mut in_entry = false;
    for line in template.lines() {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        }
        if in_entry && (line.starts_with("TryExec=") || line.starts_with(MARKER)) {
            continue;
        }
        if in_entry && let Some(rest) = line.strip_prefix("Exec=") {
            // Keep the field codes (%f) after the command.
            let args = rest.split_once(' ').map_or("", |(_, a)| a);
            out.push_str(&format!("Exec={}", exec_quote(&path)));
            if !args.is_empty() {
                out.push(' ');
                out.push_str(args);
            }
            out.push('\n');
            out.push_str(&format!("TryExec={}\n", escape_string(&path)));
            out.push_str(&format!("{MARKER}{path}\n"));
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A path as one argument of Exec: in double quotes, with `"`, `` ` ``,
/// `$` and `\` escaped, then the whole value escaped as a desktop entry
/// string (so each backslash doubles).
fn exec_quote(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    escape_string(&quoted)
}

/// A desktop entry string value: backslashes doubled.
fn escape_string(s: &str) -> String {
    s.replace('\\', "\\\\")
}

/// Menus and icon themes notice new files on their own, but not always at
/// once; these make them look now where the tools exist.
fn refresh_caches(home: &Path) {
    let _ = std::process::Command::new("update-desktop-database")
        .arg("-q")
        .arg(home.join("applications"))
        .status();
    let _ = std::process::Command::new("gtk-update-icon-cache")
        .args(["-q", "-t"])
        .arg(home.join("icons/hicolor"))
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "[Desktop Entry]\nType=Application\nName=Tessera Dev\n\
        Exec=tessera-dev %f\nIcon=io.github.tessera_emu.Tessera.Dev\n\
        [Desktop Action Other]\nExec=other\n";

    #[test]
    fn the_entry_starts_this_appimage_and_keeps_the_field_code() {
        let entry = desktop_entry(TEMPLATE, Path::new("/home/me/Apps/Tessera Dev.AppImage"));
        assert!(entry.contains("Exec=\"/home/me/Apps/Tessera Dev.AppImage\" %f\n"), "{entry}");
        assert!(entry.contains("TryExec=/home/me/Apps/Tessera Dev.AppImage\n"));
        assert!(entry.contains("X-Tessera-AppImage=/home/me/Apps/Tessera Dev.AppImage\n"));
        // Other groups are left alone.
        assert!(entry.contains("[Desktop Action Other]\nExec=other\n"));
    }

    #[test]
    fn exec_quotes_what_the_shell_would_read() {
        assert_eq!(exec_quote("/a/$b\"c"), "\"/a/\\\\$b\\\\\"c\"");
    }

    #[test]
    fn adding_then_choosing_again_takes_it_out() {
        let root = std::env::temp_dir().join(format!("tessera-app-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, appdir) = (root.join("home"), root.join("appdir"));
        let id = "io.github.tessera_emu.Tessera.Dev";
        let icon_dir = appdir.join("usr/share/icons/hicolor/256x256/apps");
        std::fs::create_dir_all(&icon_dir).unwrap();
        std::fs::write(icon_dir.join(format!("{id}.png")), b"png").unwrap();
        std::fs::write(appdir.join(format!("{id}.desktop")), TEMPLATE).unwrap();
        let image = root.join("Tessera.AppImage");

        assert_eq!(status_in(&home, id, &image), Status::Absent);
        add(&home, id, &image, &appdir).unwrap();
        assert_eq!(status_in(&home, id, &image), Status::Added);
        assert!(home.join(format!("icons/hicolor/256x256/apps/{id}.png")).is_file());
        // Another copy sees the entry as pointing elsewhere.
        assert_eq!(status_in(&home, id, &root.join("moved.AppImage")), Status::Elsewhere);

        remove(&home, id).unwrap();
        assert_eq!(status_in(&home, id, &image), Status::Absent);
        assert!(!home.join(format!("icons/hicolor/256x256/apps/{id}.png")).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_moved_appimage_takes_over_the_entry_only_when_the_old_one_is_gone() {
        let root = std::env::temp_dir().join(format!("tessera-app-menu-mend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, appdir) = (root.join("home"), root.join("appdir"));
        let id = "io.github.tessera_emu.Tessera.Dev";
        std::fs::create_dir_all(&appdir).unwrap();
        std::fs::write(appdir.join(format!("{id}.desktop")), TEMPLATE).unwrap();
        let (old, new) = (root.join("old.AppImage"), root.join("new.AppImage"));
        std::fs::write(&old, b"").unwrap();
        add(&home, id, &old, &appdir).unwrap();

        // The old copy is still there: the entry stays with it.
        assert_eq!(mend(&home, id, &new, &appdir), Status::Elsewhere);
        assert_eq!(recorded(&home, id), Some(old.clone()));

        // It's gone: the copy that started takes the entry.
        std::fs::remove_file(&old).unwrap();
        assert_eq!(mend(&home, id, &new, &appdir), Status::Added);
        assert_eq!(recorded(&home, id), Some(new.clone()));

        // No entry: nothing is added on its own.
        remove(&home, id).unwrap();
        assert_eq!(mend(&home, id, &new, &appdir), Status::Absent);
        let _ = std::fs::remove_dir_all(&root);
    }
}
