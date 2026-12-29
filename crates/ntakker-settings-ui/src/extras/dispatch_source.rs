//! `DispatchSource.makeFileSystemObjectSource(fileDescriptor:eventMask:queue:)`
//! through libdispatch's C interface: the same kernel event source (kqueue
//! `EVFILT_VNODE`) with the same masks as the Swift store, not a poll.
//!
//! Like Swift's `DispatchSourceFileSystemObject`: the event handler runs on
//! the given queue with the pending event flags (`source.data`), and the
//! cancel handler closes the file descriptor.

use std::ffi::{CString, c_char, c_int, c_void};

#[repr(C)]
struct DispatchObject {
    _private: [u8; 0],
}

unsafe extern "C" {
    static _dispatch_source_type_vnode: DispatchObject;
    fn dispatch_source_create(kind: *const DispatchObject, handle: usize, mask: usize, queue: *mut c_void) -> *mut c_void;
    fn dispatch_source_set_event_handler_f(source: *mut c_void, handler: extern "C" fn(*mut c_void));
    fn dispatch_source_set_cancel_handler_f(source: *mut c_void, handler: extern "C" fn(*mut c_void));
    fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
    fn dispatch_source_get_data(source: *mut c_void) -> usize;
    fn dispatch_source_cancel(source: *mut c_void);
    fn dispatch_resume(object: *mut c_void);
    fn dispatch_release(object: *mut c_void);
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut c_void;
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn close(fd: c_int) -> c_int;
}

/// `O_EVTONLY`: a descriptor for event notifications only.
const O_EVTONLY: c_int = 0x8000;

/// `open(path, O_EVTONLY)`; `None` when it fails (the path does not exist).
pub fn open_event_only(path: &std::path::Path) -> Option<i32> {
    let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: a NUL-terminated path and flags without O_CREAT (no mode argument).
    let fd = unsafe { open(path.as_ptr(), O_EVTONLY) };
    (fd >= 0).then_some(fd)
}

/// `DispatchSource.FileSystemEvent` (the `NOTE_*` flags of `EVFILT_VNODE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FileSystemEvent(pub u32);

impl FileSystemEvent {
    /// `.delete` (`NOTE_DELETE`).
    pub const DELETE: FileSystemEvent = FileSystemEvent(0x1);
    /// `.write` (`NOTE_WRITE`).
    pub const WRITE: FileSystemEvent = FileSystemEvent(0x2);
    /// `.extend` (`NOTE_EXTEND`).
    pub const EXTEND: FileSystemEvent = FileSystemEvent(0x4);
    /// `.rename` (`NOTE_RENAME`).
    pub const RENAME: FileSystemEvent = FileSystemEvent(0x20);

    pub const fn union(self, other: FileSystemEvent) -> FileSystemEvent {
        FileSystemEvent(self.0 | other.0)
    }
    pub const fn contains(self, other: FileSystemEvent) -> bool {
        self.0 & other.0 == other.0
    }
}

/// A serial dispatch queue (`DispatchQueue(label:)`).
pub struct DispatchQueue(*mut c_void);

// SAFETY: dispatch queues are thread-safe reference-counted objects.
unsafe impl Send for DispatchQueue {}
unsafe impl Sync for DispatchQueue {}

impl DispatchQueue {
    pub fn new(label: &str) -> Self {
        let label = CString::new(label).expect("a label without NUL");
        // SAFETY: a valid label; NULL attributes give a serial queue.
        DispatchQueue(unsafe { dispatch_queue_create(label.as_ptr(), std::ptr::null()) })
    }
}

impl Drop for DispatchQueue {
    fn drop(&mut self) {
        // SAFETY: the queue was created by `dispatch_queue_create`; sources on
        // it keep their own reference.
        unsafe { dispatch_release(self.0) };
    }
}

struct Context {
    source: *mut c_void,
    fd: c_int,
    on_event: Box<dyn Fn(FileSystemEvent) + Send>,
}

extern "C" fn event_handler(context: *mut c_void) {
    // SAFETY: the context lives until the cancel handler, which runs on the
    // same serial queue after the last event handler.
    let context = unsafe { &*(context as *const Context) };
    let data = unsafe { dispatch_source_get_data(context.source) };
    (context.on_event)(FileSystemEvent(data as u32));
}

extern "C" fn cancel_handler(context: *mut c_void) {
    // SAFETY: called once, after which no handler runs for this source.
    let context = unsafe { Box::from_raw(context as *mut Context) };
    unsafe { close(context.fd) };
}

/// A resumed file-system-object source. Dropping it cancels the source; its
/// cancel handler then closes the descriptor, as in the Swift store.
pub struct FileSystemObjectSource {
    source: *mut c_void,
}

// SAFETY: dispatch sources may be cancelled and released from any thread.
unsafe impl Send for FileSystemObjectSource {}

impl FileSystemObjectSource {
    /// Takes ownership of `fd`. `on_event` runs on `queue` with the event
    /// flags that fired since the last call.
    pub fn make(
        fd: i32,
        mask: FileSystemEvent,
        queue: &DispatchQueue,
        on_event: impl Fn(FileSystemEvent) + Send + 'static,
    ) -> Self {
        // SAFETY: a valid descriptor, mask and queue; the context is installed
        // before the source is resumed.
        unsafe {
            let source = dispatch_source_create(&_dispatch_source_type_vnode, fd as usize, mask.0 as usize, queue.0);
            let context = Box::into_raw(Box::new(Context { source, fd, on_event: Box::new(on_event) }));
            dispatch_set_context(source, context as *mut c_void);
            dispatch_source_set_event_handler_f(source, event_handler);
            dispatch_source_set_cancel_handler_f(source, cancel_handler);
            dispatch_resume(source);
            FileSystemObjectSource { source }
        }
    }
}

impl Drop for FileSystemObjectSource {
    fn drop(&mut self) {
        // SAFETY: cancelling then releasing is the documented teardown; the
        // source stays alive until its cancel handler has run.
        unsafe {
            dispatch_source_cancel(self.source);
            dispatch_release(self.source);
        }
    }
}
