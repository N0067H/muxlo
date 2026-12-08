use std::fs;

use muxlo_protocol::screen::TerminalSize;
use muxlod::session::{Session, SessionConfig};

const SIZE: TerminalSize = TerminalSize { rows: 6, cols: 20 };

#[cfg(target_os = "linux")]
#[test]
fn many_sessions_leave_no_descriptors_or_children_behind() {
    let session = start("printf warmup");
    session.wait().expect("the shell should exit");
    drop(session);

    let descriptors = open_descriptors();

    for _ in 0..100 {
        let session = start("printf x");
        session.wait().expect("the shell should exit");
    }

    assert_eq!(
        open_descriptors(),
        descriptors,
        "the pty descriptors were not released"
    );
    assert_eq!(child_processes(), 0, "child processes were left behind");
}

fn start(script: &str) -> Session {
    let mut config = SessionConfig::new("sh", SIZE);
    config.args = vec!["-c".to_string(), script.to_string()];

    Session::spawn("test".to_string(), config).expect("the shell should start")
}

#[cfg(target_os = "linux")]
fn open_descriptors() -> usize {
    fs::read_dir("/proc/self/fd")
        .expect("proc should be mounted")
        .count()
}

#[cfg(target_os = "linux")]
fn child_processes() -> usize {
    let tasks = fs::read_dir("/proc/self/task").expect("proc should be mounted");

    tasks
        .filter_map(Result::ok)
        .filter_map(|task| fs::read_to_string(task.path().join("children")).ok())
        .map(|children| children.split_whitespace().count())
        .sum()
}
