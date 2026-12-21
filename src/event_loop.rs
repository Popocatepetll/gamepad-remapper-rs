//! (7.1) Waiting for many things at once with epoll, plus a timerfd that ticks every
//! millisecond. The program sleeps until a device, the timer or the virtual pad has
//! something for us, instead of checking each of them over and over.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::Duration;

/// (7.2) Who woke the loop up. epoll hands back a number we chose at registration, and this
/// is what the number stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    // (7.3) The virtual pad: a game sent it something.
    Uhid,
    // (7.4) The 1 ms timer: time to send a report.
    Timer,
    // (7.5) Something changed in a watched directory: a device may have come back.
    Inotify,
    // (7.6) Real device number `slot`, in the order of the config's inputs.
    Input(usize),
}

/// (7.7) Inputs are numbered from 16, leaving room below for more fixed sources.
const FIRST_INPUT_TOKEN: u64 = 16;

impl Source {
    /// (7.8) The number stored with a file descriptor in epoll.
    fn to_token(self) -> u64 {
        match self {
            Source::Uhid => 0,
            Source::Timer => 1,
            Source::Inotify => 2,
            Source::Input(slot) => FIRST_INPUT_TOKEN + slot as u64,
        }
    }

    /// (7.9) And back again, when epoll reports that file as ready.
    fn from_token(token: u64) -> Source {
        match token {
            0 => Source::Uhid,
            1 => Source::Timer,
            2 => Source::Inotify,
            n => Source::Input((n - FIRST_INPUT_TOKEN) as usize),
        }
    }
}

/// (7.10) The epoll instance. OwnedFd closes it when the loop is dropped.
pub struct EventLoop {
    epoll: OwnedFd,
}

impl EventLoop {
    /// (7.11) Create the epoll instance. CLOEXEC keeps it from leaking into programs we
    /// might start.
    pub fn new() -> io::Result<EventLoop> {
        let fd = check(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })?;
        // (7.12) SAFETY: epoll_create1 just returned this descriptor, and nothing else owns
        // it.
        Ok(EventLoop { epoll: unsafe { OwnedFd::from_raw_fd(fd) } })
    }

    /// (7.13) Wake up when `fd` has something to read, and say it was `source`.
    pub fn register(&self, fd: RawFd, source: Source) -> io::Result<()> {
        let mut event = libc::epoll_event { events: libc::EPOLLIN as u32, u64: source.to_token() };
        check(unsafe { libc::epoll_ctl(self.epoll.as_raw_fd(), libc::EPOLL_CTL_ADD, fd, &mut event) })?;
        Ok(())
    }

    /// (7.14) Stop watching `fd`. Must happen before the file is closed, while epoll still
    /// knows it.
    pub fn unregister(&self, fd: RawFd) -> io::Result<()> {
        check(unsafe { libc::epoll_ctl(self.epoll.as_raw_fd(), libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut()) })?;
        Ok(())
    }

    /// (7.15) Sleep until at least one registered file is ready, or the timeout passes
    /// (None waits for ever), and return who is ready. Up to 16 at a time; any others are
    /// reported next time.
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<Vec<Source>> {
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 16];
        let timeout_ms = timeout.map_or(-1, |t| t.as_millis() as libc::c_int);
        let ready = loop {
            let n = unsafe {
                libc::epoll_wait(self.epoll.as_raw_fd(), events.as_mut_ptr(), events.len() as libc::c_int, timeout_ms)
            };
            match check(n) {
                Ok(n) => break n as usize,
                // (7.16) A signal arrived while we slept. Nothing is wrong: just wait
                // again.
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        };
        Ok(events[..ready].iter().map(|e| Source::from_token(e.u64)).collect())
    }
}

/// (7.17) A timerfd: a file that becomes readable every time the interval passes, so the
/// timer is just one more thing epoll waits on.
pub struct Timer {
    fd: OwnedFd,
}

impl Timer {
    /// (7.18) A timer that fires every `interval`, starting one interval from now.
    /// CLOCK_BOOTTIME keeps counting while the machine sleeps, and NONBLOCK lets
    /// acknowledge never wait.
    pub fn every(interval: Duration) -> io::Result<Timer> {
        let fd = check(unsafe { libc::timerfd_create(libc::CLOCK_BOOTTIME, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC) })?;
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };

        let spec = libc::timespec { tv_sec: interval.as_secs() as _, tv_nsec: interval.subsec_nanos() as _ };
        let timer = libc::itimerspec { it_interval: spec, it_value: spec };
        check(unsafe { libc::timerfd_settime(fd.as_raw_fd(), 0, &timer, std::ptr::null_mut()) })?;
        Ok(Timer { fd })
    }

    /// (7.19) The file descriptor, to register with the event loop.
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// (7.20) Read the count of expired ticks. Until it is read the timer stays readable,
    /// and epoll would wake us again at once and keep the CPU busy.
    pub fn acknowledge(&self) {
        let mut ticks = [0u8; 8];
        // (7.21) SAFETY: we read at most 8 bytes into an 8-byte buffer that lives for the
        // whole call.
        unsafe { libc::read(self.fd.as_raw_fd(), ticks.as_mut_ptr().cast(), ticks.len()) };
    }
}

/// (7.22) Turn a C-style "negative means failed, see errno" result into an io::Result.
fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (7.23) Every kind of Source, including a high slot number, comes back from its
    /// token.
    #[test]
    fn tokens_survive_the_round_trip() {
        for source in [Source::Uhid, Source::Timer, Source::Inotify, Source::Input(0), Source::Input(41)] {
            assert_eq!(Source::from_token(source.to_token()), source);
        }
    }

    /// (7.24) With nothing registered, wait times out with an empty list instead of
    /// blocking.
    #[test]
    fn nothing_ready_means_an_empty_answer() {
        let event_loop = EventLoop::new().unwrap();
        let ready = event_loop.wait(Some(Duration::from_millis(5))).unwrap();
        assert!(ready.is_empty());
    }

    /// (7.25) A 2 ms timer wakes the loop three times in a row when each tick is
    /// acknowledged.
    #[test]
    fn a_timer_wakes_the_loop_again_and_again() {
        let event_loop = EventLoop::new().unwrap();
        let timer = Timer::every(Duration::from_millis(2)).unwrap();
        event_loop.register(timer.fd(), Source::Timer).unwrap();
        for _ in 0..3 {
            let ready = event_loop.wait(Some(Duration::from_millis(500))).unwrap();
            assert_eq!(ready, [Source::Timer]);
            timer.acknowledge();
        }
    }

    /// (7.26) A pipe stands in for a device: quiet before the write, reported as its own
    /// slot after, and silent again once unregistered.
    #[test]
    fn a_readable_file_reports_its_own_slot() {
        let mut ends = [0 as RawFd; 2];
        // (7.27) SAFETY: pipe writes two descriptors into an array of two.
        check(unsafe { libc::pipe(ends.as_mut_ptr()) }).unwrap();
        let (read_end, write_end) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };

        let event_loop = EventLoop::new().unwrap();
        event_loop.register(read_end.as_raw_fd(), Source::Input(3)).unwrap();
        assert!(event_loop.wait(Some(Duration::from_millis(5))).unwrap().is_empty());

        // (7.28) SAFETY: one byte from a valid byte string to an open pipe.
        unsafe { libc::write(write_end.as_raw_fd(), b"x".as_ptr().cast(), 1) };
        assert_eq!(event_loop.wait(Some(Duration::from_millis(500))).unwrap(), [Source::Input(3)]);

        event_loop.unregister(read_end.as_raw_fd()).unwrap();
        assert!(event_loop.wait(Some(Duration::from_millis(5))).unwrap().is_empty());
    }
}
