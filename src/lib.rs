#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-aptkit: apt transaction engine.
//!
//! Builds and executes real package transactions through `apt-get`
//! (`SIGMAOS_APT_GET` overridable). A `Transaction` collects package
//! operations (install/remove/purge/upgrade), previews them via
//! `apt-get -s`, and commits via `apt-get -y`. All mutations fail fast
//! on backend errors and never bypass apt's dependency resolution.

use std::fmt;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug)]
pub enum AptkitError {
    BackendNotFound,
    BackendFailed { stderr: String },
    EmptyTransaction,
    NoTargets(&'static str),
}

impl fmt::Display for AptkitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BackendNotFound => write!(f, "apt-get not found"),
            Self::BackendFailed { stderr } => write!(f, "apt-get failed: {}", stderr.trim()),
            Self::EmptyTransaction => write!(f, "transaction has no operations"),
            Self::NoTargets(op) => write!(f, "no packages given for {op}"),
        }
    }
}

impl std::error::Error for AptkitError {}

/// One package operation inside a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Install(String),
    Remove(String),
    Purge(String),
    /// Upgrade one package only (`install --only-upgrade`).
    Upgrade(String),
}

impl Op {
    /// apt-get subcommand for this operation.
    pub fn action(&self) -> &'static str {
        match self {
            Self::Install(_) => "install",
            Self::Remove(_) => "remove",
            Self::Purge(_) => "purge",
            Self::Upgrade(_) => "install",
        }
    }

    fn package(&self) -> &str {
        match self {
            Self::Install(p) | Self::Remove(p) | Self::Purge(p) | Self::Upgrade(p) => p,
        }
    }
}

/// Ordered set of package operations executed as one apt-get call.
#[derive(Debug, Default)]
pub struct Transaction {
    ops: Vec<Op>,
}

impl Transaction {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a package operation. Empty names are rejected.
    pub fn push(&mut self, op: Op) -> Result<(), AptkitError> {
        if op.package().trim().is_empty() {
            return Err(AptkitError::NoTargets(op.action()));
        }
        self.ops.push(op);
        Ok(())
    }

    pub fn install(&mut self, pkg: impl Into<String>) -> Result<(), AptkitError> {
        self.push(Op::Install(pkg.into()))
    }

    pub fn remove(&mut self, pkg: impl Into<String>) -> Result<(), AptkitError> {
        self.push(Op::Remove(pkg.into()))
    }

    pub fn purge(&mut self, pkg: impl Into<String>) -> Result<(), AptkitError> {
        self.push(Op::Purge(pkg.into()))
    }

    pub fn upgrade(&mut self, pkg: impl Into<String>) -> Result<(), AptkitError> {
        self.push(Op::Upgrade(pkg.into()))
    }

    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Expand into apt-get argv GROUPS — one invocation per action.
    /// apt-get accepts a single command per call, so a transaction
    /// mixing install/remove/purge/upgrade becomes multiple invocations
    /// in first-seen action order. Upgrade ops group under
    /// `install --only-upgrade`: the flag applies to the whole command,
    /// so upgrades must never share a group with plain installs.
    pub fn argv_groups(&self) -> Vec<Vec<String>> {
        let mut order: Vec<usize> = Vec::new();
        let mut groups: [Vec<String>; 4] = Default::default();
        for op in &self.ops {
            let (gi, head): (usize, &[&str]) = match op {
                Op::Install(_) => (0, &["install"]),
                Op::Upgrade(_) => (1, &["install", "--only-upgrade"]),
                Op::Remove(_) => (2, &["remove"]),
                Op::Purge(_) => (3, &["purge"]),
            };
            if groups[gi].is_empty() {
                order.push(gi);
                groups[gi].extend(head.iter().map(|s| s.to_string()));
            }
            groups[gi].push(op.package().to_string());
        }
        order.into_iter().map(|g| groups[g].clone()).collect()
    }
}

/// apt-get backend handle.
pub struct Aptkit {
    apt_get: PathBuf,
}

impl Aptkit {
    /// Resolve apt-get: `SIGMAOS_APT_GET` env override, else PATH default.
    pub fn new() -> Self {
        Self {
            apt_get: std::env::var_os("SIGMAOS_APT_GET")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("apt-get")),
        }
    }

    fn run(&self, args: &[&str]) -> Result<String, AptkitError> {
        let out = Command::new(&self.apt_get)
            .args(args)
            .env("DEBIAN_FRONTEND", "noninteractive")
            .output()
            .map_err(|_| AptkitError::BackendNotFound)?;
        if !out.status.success() {
            return Err(AptkitError::BackendFailed {
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Preview the transaction: `apt-get -s <ops>` per action group.
    /// No changes applied.
    pub fn simulate(&self, tx: &Transaction) -> Result<String, AptkitError> {
        if tx.is_empty() {
            return Err(AptkitError::EmptyTransaction);
        }
        let mut out = String::new();
        for group in tx.argv_groups() {
            let mut args = vec!["-s"];
            args.extend(group.iter().map(String::as_str));
            out.push_str(&self.run(&args)?);
        }
        Ok(out)
    }

    /// Commit the transaction: `apt-get -y <ops>` per action group,
    /// fail-fast on the first backend error.
    pub fn commit(&self, tx: &Transaction) -> Result<(), AptkitError> {
        if tx.is_empty() {
            return Err(AptkitError::EmptyTransaction);
        }
        for group in tx.argv_groups() {
            let mut args = vec!["-y"];
            args.extend(group.iter().map(String::as_str));
            self.run(&args)?;
        }
        Ok(())
    }
}

impl Default for Aptkit {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Mutex;

    // Tests mutate process env vars; serialize them.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_transaction_argv_groups() {
        let mut tx = Transaction::new();
        tx.install("vim").unwrap();
        tx.install("curl").unwrap();
        tx.remove("nano").unwrap();
        tx.purge("old").unwrap();
        tx.install("zsh").unwrap();
        // apt-get takes ONE command per invocation — mixed ops become
        // separate groups in first-seen order.
        assert_eq!(
            tx.argv_groups(),
            vec![
                vec![
                    "install".to_string(),
                    "vim".into(),
                    "curl".into(),
                    "zsh".into()
                ],
                vec!["remove".to_string(), "nano".into()],
                vec!["purge".to_string(), "old".into()],
            ]
        );
    }

    #[test]
    fn test_upgrade_op_argv_group() {
        let mut tx = Transaction::new();
        tx.install("vim").unwrap();
        tx.upgrade("firefox").unwrap();
        tx.upgrade("thunderbird").unwrap();
        // --only-upgrade applies to the whole command, so upgrades get
        // their own group — plain installs must not be upgrade-only.
        assert_eq!(
            tx.argv_groups(),
            vec![
                vec!["install".to_string(), "vim".into()],
                vec![
                    "install".to_string(),
                    "--only-upgrade".into(),
                    "firefox".into(),
                    "thunderbird".into()
                ],
            ]
        );
    }

    #[test]
    fn test_empty_name_rejected() {
        let mut tx = Transaction::new();
        assert!(tx.install("   ").is_err());
        assert!(tx.is_empty());
    }

    #[test]
    fn test_simulate_empty_fails() {
        let kit = Aptkit::new();
        assert!(matches!(
            kit.simulate(&Transaction::new()),
            Err(AptkitError::EmptyTransaction)
        ));
    }

    #[test]
    fn test_backend_not_found() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("SIGMAOS_APT_GET", "/nonexistent/apt-get");
        let kit = Aptkit::new();
        let mut tx = Transaction::new();
        tx.install("x").unwrap();
        assert!(matches!(
            kit.simulate(&tx),
            Err(AptkitError::BackendNotFound)
        ));
        std::env::remove_var("SIGMAOS_APT_GET");
    }

    #[test]
    fn test_commit_via_true() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("SIGMAOS_APT_GET", "/bin/true");
        let kit = Aptkit::new();
        let mut tx = Transaction::new();
        tx.install("vim").unwrap();
        assert!(kit.commit(&tx).is_ok());
        std::env::remove_var("SIGMAOS_APT_GET");
    }
}
