// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use aptkit::Transaction;
use std::process::Command;

#[test]
fn transaction_rejects_empty_package_and_records_ops() {
    // Arrange
    let mut tx = Transaction::new();

    // Act
    let bad = tx.install("   ");
    tx.install("curl").expect("install");
    tx.purge("old-pkg").expect("purge");

    // Assert
    assert!(bad.is_err());
    assert_eq!(tx.ops().len(), 2);
}

#[test]
fn cli_help_and_unknown_command_exit_codes() {
    // Arrange
    let bin = env!("CARGO_BIN_EXE_SigmaOS-aptkit");

    // Act
    let help = Command::new(bin).arg("--help").output().expect("help");
    let bad = Command::new(bin).arg("bogus").output().expect("bogus");

    // Assert
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--simulate"));
    assert!(!bad.status.success());
}
