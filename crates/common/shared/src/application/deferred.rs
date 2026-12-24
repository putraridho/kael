//! A value worked out somewhere else (on another thread, say) that is only waited for the
//! first time it is read, so whatever builds it stays off the path of whoever holds it.

use std::sync::{Mutex, OnceLock, PoisonError};

type Make<T> = Box<dyn FnOnce() -> T + Send>;

/// A value that is either ready or made by a closure the first time it is read. Reading
/// through `&self` from several threads makes it once; every reader sees the same value.
pub struct Deferred<T> {
    value: OnceLock<T>,
    make: Mutex<Option<Make<T>>>,
}

impl<T> Deferred<T> {
    /// A value that is already there.
    pub fn ready(value: T) -> Self {
        Self { value: OnceLock::from(value), make: Mutex::new(None) }
    }

    /// A value `make` builds the first time it is read (it may block, e.g. on a channel).
    pub fn later(make: impl FnOnce() -> T + Send + 'static) -> Self {
        Self { value: OnceLock::new(), make: Mutex::new(Some(Box::new(make))) }
    }

    /// The value, making it first if it is not there yet.
    pub fn get(&self) -> &T {
        self.value.get_or_init(|| {
            let make = self.make.lock().unwrap_or_else(PoisonError::into_inner).take();
            make.expect("a deferred value has either a value or a way to make it")()
        })
    }

    /// The value to change, making it first if it is not there yet.
    pub fn get_mut(&mut self) -> &mut T {
        self.get();
        self.value.get_mut().expect("made by get")
    }
}

impl<T: Default> Default for Deferred<T> {
    fn default() -> Self {
        Self::ready(T::default())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Deferred<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.value.get() {
            Some(v) => f.debug_tuple("Deferred").field(v).finish(),
            None => f.write_str("Deferred(<not made yet>)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_later_value_is_made_once_on_first_read() {
        let made = Arc::new(AtomicU32::new(0));
        let counter = made.clone();
        let mut d = Deferred::later(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            vec![1, 2]
        });
        assert_eq!(made.load(Ordering::SeqCst), 0, "nothing is made before it is read");
        assert_eq!(d.get(), &vec![1, 2]);
        d.get_mut().push(3);
        assert_eq!(d.get(), &vec![1, 2, 3]);
        assert_eq!(made.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_value_from_another_thread_is_waited_for() {
        let (tx, rx) = std::sync::mpsc::channel();
        let d = Deferred::later(move || rx.recv().unwrap_or_default());
        std::thread::spawn(move || tx.send(7u32));
        assert_eq!(*d.get(), 7);
        assert_eq!(*Deferred::ready(3u32).get(), 3);
        assert_eq!(*Deferred::<u32>::default().get(), 0);
    }
}
