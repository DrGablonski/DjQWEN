//! Wird die App von außen beendet (SIGTERM, SIGINT, SIGHUP), steht das im Protokoll.
//! SIGKILL, etwa beim Ersetzen des Bündels, lässt sich nicht abfangen.

use std::ffi::c_void;
use std::os::fd::IntoRawFd;
use std::sync::atomic::{AtomicI32, Ordering};

use djqwen_app::logik::protokoll;

static FD: AtomicI32 = AtomicI32::new(-1);

unsafe extern "C" {
    fn signal(nummer: i32, behandlung: usize) -> usize;
    fn raise(nummer: i32) -> i32;
    fn write(fd: i32, puffer: *const c_void, laenge: usize) -> isize;
}

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
const STANDARD: usize = 0;

/// Nur `write`, `signal` und `raise`: mehr ist in einer Signalbehandlung nicht erlaubt.
extern "C" fn behandeln(nummer: i32) {
    let text: &[u8] = match nummer {
        SIGHUP => b"Signal HUP\n",
        SIGINT => b"Signal INT\n",
        _ => b"Signal TERM\n",
    };
    // SAFETY: fester Puffer, offene Datei; danach wirkt das Signal wie üblich.
    unsafe {
        write(FD.load(Ordering::Relaxed), text.as_ptr().cast(), text.len());
        signal(nummer, STANDARD);
        raise(nummer);
    }
}

pub fn signale_protokollieren() {
    let Some(datei) = protokoll::datei() else {
        return;
    };
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(datei)
    else {
        return;
    };
    FD.store(f.into_raw_fd(), Ordering::Relaxed);
    let was = behandeln as extern "C" fn(i32) as usize;
    for nummer in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: `behandeln` hat die verlangte Form und ist signalsicher.
        unsafe { signal(nummer, was) };
    }
}
