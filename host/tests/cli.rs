use std::process::Command;

#[test]
fn version_prints_a_version_and_exits_zero() {
    let output = Command::new(env!("CARGO_BIN_EXE_wandpad"))
        .arg("--version")
        .output()
        .expect("run wandpad --version");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        concat!("wandpad ", env!("CARGO_PKG_VERSION"))
    );
}
