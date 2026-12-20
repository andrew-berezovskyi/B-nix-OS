//! Local IRQ masking combined with cross-CPU acquire/release synchronization.
//!
//! Lock ordering is caller-owned. Physical frame bookkeeping uses a leaf lock.
//! No blocking, nested allocator calls, device I/O, or nested acquisition.
//! A guard may protect leaf frame bookkeeping that takes no other lock.
//! NMI, machine-check, and double-fault paths must never acquire this lock.

use core::cell::UnsafeCell;
use core::hint::spin_loop;
use core::marker::PhantomData;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct IrqLock<T> {
    owned: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: Only the owner selected by the acquire/release flag accesses T.
// A fresh owner may be another CPU, so the protected data must be Send.
unsafe impl<T: Send> Sync for IrqLock<T> {}

impl<T> IrqLock<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self {
            owned: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub(crate) fn try_lock(&self) -> Option<Guard<'_, T>> {
        self.lock_bounded(1)
    }

    pub(crate) fn lock_bounded(&self, attempts: usize) -> Option<Guard<'_, T>> {
        let irqs = LocalIrqs::mask();
        for _ in 0..attempts {
            if self
                .owned
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Some(Guard {
                    lock: self,
                    _irqs: irqs,
                });
            }
            spin_loop();
        }
        None
    }
}

struct LocalIrqs {
    previously_enabled: bool,
    _cpu_local: PhantomData<*mut ()>,
}

impl LocalIrqs {
    fn mask() -> Self {
        Self {
            previously_enabled: mask_local(),
            _cpu_local: PhantomData,
        }
    }
}

impl Drop for LocalIrqs {
    fn drop(&mut self) {
        if self.previously_enabled {
            enable_local();
        }
    }
}

pub(crate) struct Guard<'a, T> {
    lock: &'a IrqLock<T>,
    _irqs: LocalIrqs,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: This live guard holds the sole acquire/release ownership.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: The sole owning guard and its exclusive borrow bound this reference.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.owned.store(false, Ordering::Release);
        // The CPU-local field restores IF after shared ownership ends.
    }
}

#[cfg(not(test))]
fn mask_local() -> bool {
    let flags: u64;
    // SAFETY: Kernel callers execute at CPL0. PUSHFQ/POP uses the current
    // kernel stack, and the guard stays CPU-local until ownership is released.
    unsafe { core::arch::asm!("pushfq", "pop {}", "cli", out(reg) flags) };
    flags & (1 << 9) != 0
}

#[cfg(not(test))]
fn enable_local() {
    // SAFETY: CPL0 and the prior IF state was enabled on this CPU. The
    // critical section is complete and the caller's interrupt routing is live.
    unsafe { core::arch::asm!("sti", options(nostack)) };
}

#[cfg(test)]
std::thread_local! {
    static IF: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
}

#[cfg(test)]
pub(crate) fn test_interrupts_enabled() -> bool {
    IF.get()
}

#[cfg(test)]
fn mask_local() -> bool {
    IF.replace(false)
}

#[cfg(test)]
fn enable_local() {
    IF.set(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_try_and_timeout_restore_local_state() {
        let lock = IrqLock::new(0);
        assert!(lock.lock_bounded(0).is_none());
        assert!(test_interrupts_enabled());
        let owner = lock.try_lock().unwrap();
        assert!(!test_interrupts_enabled());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert!(lock.lock_bounded(8).is_none());
                assert!(test_interrupts_enabled());
                IF.set(false);
                assert!(lock.try_lock().is_none());
                assert!(!test_interrupts_enabled());
            });
        });
        assert!(!test_interrupts_enabled());
        drop(owner);
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn updates_are_serialized_between_threads() {
        let lock = IrqLock::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..128 {
                        loop {
                            if let Some(mut count) = lock.try_lock() {
                                assert!(!test_interrupts_enabled());
                                *count += 1;
                                break;
                            }
                            std::thread::yield_now();
                        }
                        assert!(test_interrupts_enabled());
                    }
                });
            }
        });
        assert_eq!(*lock.try_lock().unwrap(), 512);
    }
}
