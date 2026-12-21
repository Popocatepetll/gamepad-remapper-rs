//! (9.5) Noticing when an unplugged device comes back, with inotify: the kernel tells us
//! when files appear or change in the directories we watch, and the remapper then tries to
//! open the missing devices again.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// (9.6) A new file (IN_CREATE), a file renamed into place (IN_MOVED_TO, how udev places
/// some links), and changed permissions (IN_ATTRIB, which arrive a moment after the file).
const WATCH_FOR: u32 = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ATTRIB;

/// (9.7) The inotify file. It becomes readable when something we watch changes.
pub struct DeviceWatcher {
    fd: OwnedFd,
}

impl DeviceWatcher {
    /// (9.8) Watch the directory of every device path in the config, and /dev/input itself.
    pub fn new<'a>(sources: impl IntoIterator<Item = &'a str>) -> io::Result<DeviceWatcher> {
        // (9.9) SAFETY: inotify_init1 takes only flags. Non-blocking, so changed() can read
        // until empty.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // (9.10) SAFETY: the descriptor was just created and nothing else owns it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };

        // (9.11) /dev/input is always watched. udev gives us permission on the event node
        // there, not on the by-id link, and that permission change is the news that the
        // device can be opened.
        let mut dirs: Vec<&Path> = vec![Path::new("/dev/input")];
        for source in sources {
            if let Some(dir) = Path::new(source).parent() {
                // (9.12) Several devices in one directory need only one watch.
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
        for dir in dirs {
            // (9.13) inotify wants a C string. A path with a zero byte in it cannot be one.
            let c_dir = CString::new(dir.as_os_str().as_bytes()).map_err(io::Error::other)?;
            // (9.14) SAFETY: c_dir is a valid C string that lives until the call returns.
            let wd = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c_dir.as_ptr(), WATCH_FOR) };
            // (9.15) A directory that does not exist yet is not fatal: the other watches
            // still work, so warn and carry on.
            if wd < 0 {
                log::warn!("cannot watch {}: {}", dir.display(), io::Error::last_os_error());
            }
        }
        Ok(DeviceWatcher { fd })
    }

    /// (9.16) The file descriptor, to register with the event loop.
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// (9.17) Did anything change since the last call? Reads and throws away all waiting
    /// notices: which file changed does not matter, because the remapper simply retries
    /// every missing device.
    pub fn changed(&self) -> bool {
        let mut buffer = [0u8; 4096];
        let mut any = false;
        loop {
            // (9.18) SAFETY: we read at most buffer.len() bytes into a buffer that lives
            // for the whole call.
            let n = unsafe { libc::read(self.fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            if n <= 0 {
                return any;
            }
            any = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (9.19) A new file next to a configured path is noticed once, and the news is gone
    /// after reading.
    #[test]
    fn creating_a_file_in_a_watched_directory_is_noticed() {
        let dir = std::env::temp_dir().join(format!("pad-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("pad");
        let watcher = DeviceWatcher::new([source.to_str().unwrap()]).unwrap();

        assert!(!watcher.changed(), "quiet to begin with");
        std::fs::write(&source, b"").unwrap();
        assert!(watcher.changed());
        assert!(!watcher.changed(), "the news is used up once read");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
