//! The quality-of-service class of the calling thread, standing in for
//! the classes the Swift code names: `DispatchQueue(label:qos:
//! .userInitiated)` for the reader and `Task.detached(priority: .utility)`
//! for the echo delay measurement.

use std::ffi::{c_int, c_uint};

/// `QOS_CLASS_USER_INITIATED` (`<sys/qos.h>`).
pub(crate) const USER_INITIATED: c_uint = 0x19;
/// `QOS_CLASS_UTILITY`.
pub(crate) const UTILITY: c_uint = 0x11;

unsafe extern "C" {
    /// `<pthread/qos.h>`, in libSystem.
    fn pthread_set_qos_class_self_np(qos_class: c_uint, relative_priority: c_int) -> c_int;
}

/// Put the calling thread in `class`. A failure changes nothing (the
/// thread keeps the class it has).
pub(crate) fn set_current_thread(class: c_uint) {
    // SAFETY: a plain libSystem call that only affects the calling
    // thread; `class` is one of the constants above and the relative
    // priority 0 is always valid.
    let status = unsafe { pthread_set_qos_class_self_np(class, 0) };
    if status != 0 {
        log::debug!("pthread_set_qos_class_self_np({class:#x}) returned {status}");
    }
}
