//! Recordings of play, from the pause menu: the page that starts, stops,
//! plays and deletes them, and what shows over the game meanwhile. The
//! session does the recording ([`tessera_session::recording`]).

use tessera_session::{Movie, Recording};

use super::*;

/// "0:07", "12:30", "1:02:03".
fn clock(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What's over the game while it's recorded or played back, or "".
fn status(movie: Option<Movie>) -> String {
    match movie {
        None => String::new(),
        Some(Movie::Recording { at }) => format!("Recording {}", clock(at)),
        Some(Movie::Playing { at, of }) => format!("Playing back {} / {}", clock(at), clock(of)),
    }
}

/// Keep the skin's words over the game current.
pub fn show_status(st: &State, ui: &ComponentInstance) {
    let movie = st.session.as_ref().and_then(Session::movie);
    skin::set_if_changed(ui, "movie", Value::String(status(movie).into()));
    skin::set_if_changed(
        ui,
        "movie-recording",
        Value::Bool(matches!(movie, Some(Movie::Recording { .. }))),
    );
}

/// The pause menu's word beside Recordings.
pub fn menu_detail(st: &State) -> String {
    match st.session.as_ref().and_then(Session::movie) {
        Some(Movie::Recording { .. }) => "Recording".into(),
        Some(Movie::Playing { .. }) => "Playing back".into(),
        None => String::new(),
    }
}

/// The game's recordings as the page lists them: the newest first.
fn listed(st: &State) -> Vec<(u32, PathBuf)> {
    let mut all = st
        .session
        .as_ref()
        .map_or_else(Vec::new, |s| s.recordings());
    all.reverse();
    all
}

pub fn rows_len(st: &State) -> usize {
    listed(st).len() + 1
}

/// The page's rows, recording first, and the selected one's help.
// ponytail: reads every file (50 KB or so each) whenever the page is drawn;
// keep the lengths if someone makes hundreds of one game.
pub fn rows(st: &State) -> (Vec<Value>, String) {
    let Some(session) = &st.session else {
        return (Vec::new(), String::new());
    };
    let (label, value, mut help) = match session.movie() {
        None => (
            "Record from here",
            String::new(),
            "Keeps every button you press from here on, to watch the game again exactly as you played it. \
             Rewind, loading a state, Reset and cheats wait until you stop."
                .to_string(),
        ),
        Some(m @ Movie::Recording { .. }) => ("Stop recording", status(Some(m)), "Keeps the recording, and the game goes on.".into()),
        Some(m @ Movie::Playing { .. }) => ("Stop playing back", status(Some(m)), "Goes back to your own game, as you left it.".into()),
    };
    let mut rows = vec![skin::setting_row(label, &value, false)];
    let rate = session.info().frame_rate;
    for (i, (n, path)) in listed(st).iter().enumerate() {
        let made = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let when = made
            .and_then(|t| t.elapsed().ok())
            .map_or_else(String::new, |d| {
                format!(", {}", ago(d.as_secs()).to_lowercase())
            });
        let read = Recording::read(path);
        let value = match &read {
            Ok(r) => format!("{}{when}", clock((f64::from(r.frames()) / rate) as u32)),
            Err(_) => "Can't be played".into(),
        };
        rows.push(skin::setting_row(&format!("Recording {n}"), &value, false));
        if i + 1 == st.settings_item {
            help = match read {
                _ if st.confirm_delete => "Delete it? Press the button again.".into(),
                Ok(_) => "Plays it back. Your own game waits where you left it, and nothing in the recording is saved over it.".into(),
                Err(e) => format!("{}: {e}.", path.display()),
            };
        }
    }
    (rows, help)
}

/// A on row `i`: start or stop, or play one. Then the game goes on.
pub fn pick(st: &mut State, ui: &ComponentInstance, i: usize) {
    st.settings_item = i;
    st.confirm_delete = false;
    let file = i.checked_sub(1).and_then(|i| listed(st).into_iter().nth(i));
    let Some(session) = st.session.as_mut() else {
        return;
    };
    let result = match file {
        None if session.movie().is_some() => {
            session.stop_movie();
            return;
        }
        None => session.record(),
        Some((_, path)) => Recording::read(&path).and_then(|r| session.play(r)),
    };
    match result {
        Ok(()) => {
            st.settings_sub.clear();
            resume_game(st, ui);
        }
        Err(e) => toast(st, format!("Could not start: {e}")),
    }
}

/// X on row `i`, the second time: delete the recording.
pub fn delete(st: &mut State, i: usize) {
    let Some((n, path)) = i.checked_sub(1).and_then(|i| listed(st).into_iter().nth(i)) else {
        return;
    };
    match std::fs::remove_file(&path) {
        Ok(()) => toast(st, format!("Deleted recording {n}")),
        Err(e) => toast(st, format!("Could not delete it: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_shows_over_the_game() {
        assert_eq!(status(None), "");
        assert_eq!(status(Some(Movie::Recording { at: 7 })), "Recording 0:07");
        assert_eq!(
            status(Some(Movie::Playing { at: 61, of: 3723 })),
            "Playing back 1:01 / 1:02:03"
        );
    }
}
