//! Input from the platform, as the input codes the session understands:
//! `"Key:<SDL scancode name>"` for keyboards and `"Pad:<button>"` for
//! controllers (see `tessera_session::input`). The app turns them into menu
//! actions (`nav`) and controller state for the game (`InputMapper`).

/// What one controller holds.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pad {
    /// The same for as long as it's connected.
    pub id: i32,
    pub name: String,
    pub codes: Vec<String>,
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    pub triggers: (f32, f32),
}

/// One poll's worth of input.
#[derive(Debug, Default, Clone)]
pub struct InputFrame {
    /// Codes held now on anything, plus any pressed and released since the last poll
    /// (so a quick tap still counts once).
    pub codes: Vec<String>,
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    pub triggers: (f32, f32),
    /// Files dropped on the window since the last poll (desktop).
    pub dropped: Vec<std::path::PathBuf>,
    /// Controllers connected since the last poll, by name. Those already
    /// there when the app starts aren't reported.
    pub connected: Vec<String>,
    /// Controllers disconnected since the last poll, by name.
    pub disconnected: Vec<String>,
    /// The controllers connected now, by name, however long they've been.
    pub controllers: Vec<String>,
    /// Each of them by itself, for a game with more than one player.
    pub pads: Vec<Pad>,
    /// Fingers on the screen now, by an id each keeps while it's down, in
    /// physical pixels from the window's top left.
    pub touches: Vec<(u64, f32, f32)>,
    /// A finger went down since the last poll.
    pub touch_began: bool,
    /// Where the mouse is, in the same pixels, and whether its left button
    /// is down (desktop).
    pub mouse: Option<(f32, f32, bool)>,
    /// While the mouse is held ([`InputSource::hold_mouse`]), how far it
    /// went since the last poll, in logical pixels.
    pub mouse_moved: Option<(f32, f32)>,
}

/// A platform's keyboards and controllers.
pub trait InputSource {
    /// Called with the app's window once the skin is created, so the source
    /// can hook the window's raw events (desktop: winit key events).
    fn attach(&mut self, _window: &slint::Window) {}

    /// Everything held now. Called every few milliseconds.
    fn poll(&mut self) -> InputFrame;

    /// Keep the mouse in the window, unseen, for a game that moves a pointer
    /// of its own with it; or let it go. Called every poll.
    fn hold_mouse(&mut self, _window: &slint::Window, _hold: bool) {}

    /// Drive controller motors (0 = off, 1 = full). Called every poll.
    fn set_rumble(&mut self, _strength: f32) {}
}

/// No input: for platforms that don't have a source yet.
pub struct NoInput;

impl InputSource for NoInput {
    fn poll(&mut self) -> InputFrame {
        InputFrame::default()
    }
}
