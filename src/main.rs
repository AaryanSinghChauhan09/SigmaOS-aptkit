// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! SigmaOS-aptkit — apt transaction CLI.
//!
//! Commands:
//!   aptkit install [--simulate] PKG...
//!   aptkit remove  [--simulate] PKG...
//!   aptkit purge   [--simulate] PKG...
//!   aptkit upgrade [--simulate] PKG...
//!
//! `--simulate` runs `apt-get -s` (no changes); without it the
//! transaction commits via `apt-get -y`. Backend: `apt-get`,
//! overridable with `SIGMAOS_APT_GET`.

use std::process::ExitCode;

use aptkit::{Aptkit, Transaction};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("aptkit: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: aptkit <command> [--simulate] PKG...\n\
         \n\
         commands:\n\
         \x20 install   install packages\n\
         \x20 remove    remove packages (config kept)\n\
         \x20 purge     remove packages and config\n\
         \x20 upgrade   upgrade named packages only\n\
         \n\
         options:\n\
         \x20 --simulate  preview with apt-get -s (default: commit)";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }

    let action = args[0].as_str();
    let rest = &args[1..];
    let simulate = rest.iter().any(|a| a == "--simulate");
    let pkgs: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--simulate")
        .collect();
    if pkgs.is_empty() {
        return fail("no packages given");
    }

    let mut tx = Transaction::new();
    let res = match action {
        "install" => pkgs.iter().try_for_each(|p| tx.install(*p)),
        "remove" => pkgs.iter().try_for_each(|p| tx.remove(*p)),
        "purge" => pkgs.iter().try_for_each(|p| tx.purge(*p)),
        "upgrade" => pkgs.iter().try_for_each(|p| tx.upgrade(*p)),
        _ => usage(),
    };
    if let Err(e) = res {
        return fail(e);
    }

    let kit = Aptkit::new();
    if simulate {
        match kit.simulate(&tx) {
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        }
    } else {
        match kit.commit(&tx) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        }
    }
}
