use std::{fs, process::Command};

fn trand() -> Command {
    Command::new(env!("CARGO_BIN_EXE_trand"))
}

#[test]
fn help_version_and_usage_errors() {
    for arg in [None, Some("--help"), Some("--version")] {
        let output = trand().args(arg).output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        if arg == Some("--version") {
            assert_eq!(text.trim(), concat!("trand ", env!("CARGO_PKG_VERSION")));
        } else {
            assert!(text.contains("send") && text.contains("receive"));
        }
    }
    for args in [&["receive", "test"][..], &["send"], &["unknown"]] {
        assert_eq!(trand().args(args).output().unwrap().status.code(), Some(2));
    }
}

#[test]
fn invalid_inputs_never_create_output_or_echo_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    let secret = "invalid-ticket-test-secret";
    let output = trand()
        .args(["receive", secret, "--out"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    assert!(!path.exists());
    assert!(
        !trand()
            .arg("send")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::write(&path, b"unchanged").unwrap();
    let output = trand()
        .arg("send")
        .arg(&path)
        .args(["--bind", "198.18.0.1"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(fs::read(path).unwrap(), b"unchanged");
}
