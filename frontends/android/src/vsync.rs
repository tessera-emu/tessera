//! Display vsync from the Android Choreographer, for locking emulation to
//! the display.
//!
//! The Choreographer calls back through the looper of the thread that asked
//! for it. Slint's event loop polls the activity's looper and treats such
//! callbacks as errors, so the Choreographer lives on a thread of its own:
//! it waits in its looper, and each frame callback hands the vsync time to
//! the app (which asks Slint for a redraw) and posts the next callback while
//! frames are wanted.
//!
//! One thread per process, started on first use and kept across activity
//! restarts; it sleeps in its looper when no game runs.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ndk::looper::{ForeignLooper, ThreadLooper};
use tessera_app::VsyncSource;

type Callback = Box<dyn Fn(Duration) + Send>;

struct Inner {
    /// Frames are wanted: keep posting frame callbacks.
    running: AtomicBool,
    /// A frame callback is posted and hasn't run yet.
    posted: AtomicBool,
    callback: Mutex<Option<Callback>>,
    /// The vsync thread's looper, to wake it when frames are wanted again.
    looper: OnceLock<ForeignLooper>,
}

/// The process's Choreographer thread, as a [`VsyncSource`].
pub struct Choreographer {
    inner: Arc<Inner>,
}

impl Choreographer {
    /// The process's Choreographer, started on first use.
    pub fn get() -> Arc<Self> {
        static THIS: OnceLock<Arc<Choreographer>> = OnceLock::new();
        THIS.get_or_init(|| {
            let inner = Arc::new(Inner {
                running: AtomicBool::new(false),
                posted: AtomicBool::new(false),
                callback: Mutex::new(None),
                looper: OnceLock::new(),
            });
            let thread_inner = inner.clone();
            if let Err(e) = std::thread::Builder::new()
                .name("tessera vsync".into())
                .spawn(move || run(thread_inner))
            {
                log::error!("vsync thread: {e}");
            }
            Arc::new(Self { inner })
        })
        .clone()
    }
}

impl VsyncSource for Choreographer {
    fn start(&self, on_vsync: Callback) {
        *self
            .inner
            .callback
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(on_vsync);
        self.inner.running.store(true, Ordering::Release);
        if let Some(looper) = self.inner.looper.get() {
            looper.wake();
        }
    }

    fn stop(&self) {
        self.inner.running.store(false, Ordering::Release);
        *self
            .inner
            .callback
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn run(inner: Arc<Inner>) {
    let looper = ThreadLooper::prepare();
    // SAFETY: called on a thread with a looper, as the Choreographer needs.
    let choreographer = unsafe { ndk_sys::AChoreographer_getInstance() };
    if choreographer.is_null() {
        log::error!("vsync: no Choreographer; frames follow redraws instead");
        return;
    }
    let _ = inner.looper.set(looper.as_foreign().clone());
    log::info!("vsync: Choreographer thread started");
    // The thread runs for the life of the process, so `inner` outlives
    // every callback that points to it.
    let data = Arc::as_ptr(&inner) as *mut c_void;
    loop {
        if inner.running.load(Ordering::Acquire) && !inner.posted.swap(true, Ordering::AcqRel) {
            // SAFETY: `choreographer` belongs to this thread; `data` stays
            // valid (see above).
            unsafe {
                ndk_sys::AChoreographer_postFrameCallback64(choreographer, Some(on_frame), data)
            };
        }
        // Returns after each frame callback, and when woken by `start`.
        if let Err(e) = looper.poll_once() {
            log::error!("vsync: looper: {e:?}");
            return;
        }
    }
}

/// The Choreographer's frame callback: `frame_time_nanos` is the vsync time
/// on the monotonic clock.
unsafe extern "C" fn on_frame(frame_time_nanos: i64, data: *mut c_void) {
    // SAFETY: `data` is the `Inner` the vsync thread keeps alive.
    let inner = unsafe { &*(data as *const Inner) };
    inner.posted.store(false, Ordering::Release);
    if !inner.running.load(Ordering::Acquire) {
        return;
    }
    let at = Duration::from_nanos(frame_time_nanos.max(0) as u64);
    if let Some(callback) = inner
        .callback
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        callback(at);
    }
}
