//! Detached display processes outlive the request that starts them. Only poll
//! handles handed to us: a global waitpid could steal another command's status.
use std::process::Child;
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

pub fn detach(child: Child) -> u32 {
    let pid = child.id();
    static CHILDREN: OnceLock<mpsc::Sender<Child>> = OnceLock::new();
    let queue = CHILDREN.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Child>();
        std::thread::spawn(move || {
            let mut active = Vec::new();
            while let Ok(first) = rx.recv() {
                active.push(first);
                while !active.is_empty() {
                    active.extend(rx.try_iter());
                    active.retain_mut(|child| match child.try_wait() {
                        Ok(status) => status.is_none(),
                        Err(e) => e.kind() == std::io::ErrorKind::Interrupted,
                    });
                    if !active.is_empty() {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
        tx
    });
    queue.send(child).expect("display reaper stopped");
    pid
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn reaps_short_lived_children_while_another_is_running() {
    use std::process::Command;
    let long = detach(Command::new("sleep").arg("60").spawn().unwrap());
    for _ in 0..3 {
        let short = detach(Command::new("true").spawn().unwrap());
        assert_eq!(unsafe { libc::kill(long as i32, 0) }, 0);
        wait_until_reaped(short);
    }
    assert_eq!(unsafe { libc::kill(long as i32, libc::SIGTERM) }, 0);
    wait_until_reaped(long);
}

#[cfg(all(test, target_os = "linux"))]
fn wait_until_reaped(pid: u32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        assert!(std::time::Instant::now() < deadline, "unreaped pid {pid}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
