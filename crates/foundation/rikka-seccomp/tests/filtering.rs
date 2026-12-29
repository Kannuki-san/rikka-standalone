use std::io::ErrorKind;
use std::os::unix::fs::symlink;

use rikka_seccomp::Filter;

const STEP: usize = 8;

#[test]
fn only_the_denied_calls_are_refused() {
    let folder = tempfile::tempdir().expect("temp dir should be created");
    let at = folder.path().to_owned();

    let (linked, written) = std::thread::spawn(move || {
        rustix::thread::set_no_new_privs(true).expect("privileges can be given up");
        Filter::denying(&[libc::SYS_symlink, libc::SYS_symlinkat])
            .apply()
            .expect("the filter is accepted");
        (
            symlink("/etc/passwd", at.join("link")),
            std::fs::write(at.join("file"), "text"),
        )
    })
    .join()
    .expect("the filtered thread lives on");

    assert_eq!(
        linked.expect_err("links are denied").kind(),
        ErrorKind::PermissionDenied
    );
    written.expect("other calls go through");
}

#[test]
fn a_filter_is_handed_over_as_whole_steps() {
    let few = Filter::denying(&[libc::SYS_symlink]).to_bytes();
    let more = Filter::denying(&[libc::SYS_symlink, libc::SYS_mknod]).to_bytes();

    assert_eq!(few.len() % STEP, 0);
    assert_eq!(more.len(), few.len() + STEP);
}
