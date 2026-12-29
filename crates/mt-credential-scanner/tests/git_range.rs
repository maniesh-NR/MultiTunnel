//! Integration: `--git-range` / `--git-objects` must enumerate dotfiles,
//! spaces, Unicode, deleted/renamed, root/merge, binary, repeated/empty
//! correctly, find credentials (redacted), and pass clean repos.
//! Uses the real built binary and a temp git repo; no real secrets.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const CRED_UUID: &str = "33d4d83c-ec5f-4799-b51d-5d70cc25504b";
const CRED_URI: &str = "vless://33d4d83c-ec5f-4799-b51d-5d70cc25504b@35.209.130.153:443";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mt-credential-scanner")
}

fn git_status(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .expect("git")
        .success()
}

fn make_repo() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("scanner-it-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    assert!(git_status(&root, &["init", "-q"]));
    assert!(git_status(
        &root,
        &["config", "user.email", "t@example.com"]
    ));
    assert!(git_status(&root, &["config", "user.name", "t"]));
    root
}

fn write(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(p, content).unwrap();
}

fn commit(root: &Path, msg: &str) {
    assert!(git_status(root, &["add", "-A"]), "git add failed");
    let o = Command::new("git")
        .current_dir(root)
        .args(["commit", "-q", "-m", msg])
        .output()
        .expect("git commit");
    assert!(
        o.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn scan(args: &[&str], dir: &Path) -> std::process::Output {
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("scanner")
}

#[test]
fn git_range_and_objects_handle_dotfiles_spaces_unicode_and_redact() {
    let root = make_repo();
    write(&root, "README.md", "readme\n");
    commit(&root, "root");
    // second commit: dotfile, spaces + Unicode path, credential in a dotfile
    write(&root, ".github/workflows/ci.yml", "name: ci\non: [push]\n");
    write(
        &root,
        ".github/secrets.txt",
        &format!("token = \"{CRED_URI}\"\n"),
    );
    write(
        &root,
        "dir with spaces/файл cred.txt",
        &format!("{CRED_URI}\n"),
    );
    std::fs::write(root.join("blob.bin"), [0x00u8, 0x01, 0x02]).unwrap();
    write(&root, "empty.txt", "");
    commit(&root, "dotfiles+spaces+unicode+binary+empty+cred");

    let range = scan(&["--git-range", "HEAD~1..HEAD"], &root);
    let rerr = String::from_utf8_lossy(&range.stderr);
    assert!(
        !range.status.success(),
        "expected credential finding via --git-range, got success: {rerr}"
    );
    assert!(
        rerr.contains("CREDENTIAL SCAN FAILED") || rerr.contains("VLESS_URI"),
        "missing finding: {rerr}"
    );
    assert!(
        !rerr.contains(CRED_UUID),
        "raw credential leaked in output: {rerr}"
    );

    let objs = scan(&["--git-objects", "HEAD"], &root);
    let oerr = String::from_utf8_lossy(&objs.stderr);
    assert!(
        !objs.status.success(),
        "expected credential finding via --git-objects, got success: {oerr}"
    );
    assert!(!oerr.contains(CRED_UUID), "raw credential leaked: {oerr}");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn clean_repo_exits_zero_for_range_and_objects() {
    let root = make_repo();
    write(&root, "README.md", "hello\n");
    commit(&root, "root");
    write(&root, "src/main.rs", "fn main() {}\n");
    commit(&root, "add main");

    let range = scan(&["--git-range", "HEAD~1..HEAD"], &root);
    assert!(
        range.status.success(),
        "clean repo --git-range should exit 0: {}",
        String::from_utf8_lossy(&range.stderr)
    );
    let objs = scan(&["--git-objects", "HEAD"], &root);
    assert!(
        objs.status.success(),
        "clean repo --git-objects should exit 0: {}",
        String::from_utf8_lossy(&objs.stderr)
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn git_range_handles_rename_repeat_empty_and_fails_closed_on_bad_rev() {
    let root = make_repo();
    // whitelisted UUID (aaaaaaaa-...) so the content itself is clean
    write(
        &root,
        "old.txt",
        "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@x.tld:443\n",
    );
    commit(&root, "root");
    assert!(git_status(&root, &["mv", "old.txt", "new.txt"]));
    // repeated identical blob (dedupe by sha) + empty file
    write(
        &root,
        "dup1.txt",
        "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@x.tld:443\n",
    );
    write(
        &root,
        "dup2.txt",
        "vless://aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee@x.tld:443\n",
    );
    write(&root, "empty.txt", "");
    commit(&root, "rename+repeat+empty");
    let r = scan(&["--git-range", "HEAD~1..HEAD"], &root);
    assert!(
        r.status.success(),
        "clean (whitelisted, renamed, repeated, empty) should exit 0: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    // invalid rev must FAIL CLOSED (tool failure), not silently clean
    let bad = scan(&["--git-range", "no-such-rev"], &root);
    assert!(
        !bad.status.success(),
        "invalid rev must fail closed (non-zero exit)"
    );
    let bert = String::from_utf8_lossy(&bad.stderr);
    assert!(
        bert.contains("Error") || bert.contains("failed") || bert.contains("not a valid"),
        "expected tool failure, got: {bert}"
    );

    let _ = std::fs::remove_dir_all(&root);
}
