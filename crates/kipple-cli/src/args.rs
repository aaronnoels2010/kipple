// SPDX-License-Identifier: GPL-3.0-or-later
//! Command-line arguments, parsed by hand: three commands and a few flags.

use std::path::PathBuf;

pub const USAGE: &str = "\
usage: kipple-cli gen-tree <dir> [--files N]
       kipple-cli scan <dir> [--index PATH]
       kipple-cli bench [--files N] [--keep DIR] [--last-used-in DIR] [--trash N]";

/// Files `gen-tree` and `bench` make when `--files` isn't given: the S4 benchmark size.
pub const DEFAULT_FILES: u64 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    GenTree {
        dir: PathBuf,
        files: u64,
    },
    Scan {
        dir: PathBuf,
        index: Option<PathBuf>,
    },
    Bench {
        files: u64,
        keep: Option<PathBuf>,
        /// A folder to ask the OS for last-used signals as well (spike S3): the generated
        /// tree was never opened by anyone, so it has none.
        last_used_in: Option<PathBuf>,
        /// Files to move to the real Trash and back (0: none). It uses the Trash of whoever
        /// runs it, so it is off unless asked for.
        trash: u64,
    },
}

/// Why the arguments don't make a command; the binary prints [`USAGE`] after it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UsageError(String);

fn usage(message: impl Into<String>) -> UsageError {
    UsageError(message.into())
}

/// Parses the arguments after the program name.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Command, UsageError> {
    let mut args = args.into_iter();
    let command = args.next().ok_or_else(|| usage("no command"))?;
    let rest: Vec<String> = args.collect();
    let (positional, flags) = split(&rest)?;
    // Messages never repeat what was typed: it may be a path (ARCHITECTURE §10).
    let allowed: &[&str] = match command.as_str() {
        "gen-tree" => &["--files"],
        "scan" => &["--index"],
        "bench" => &["--files", "--keep", "--last-used-in", "--trash"],
        _ => return Err(usage("unknown command")),
    };
    if flags.iter().any(|(flag, _)| !allowed.contains(flag)) {
        return Err(usage(format!("{command} doesn't take that flag")));
    }
    let flag = |name: &str| flags.iter().find(|(f, _)| *f == name).map(|(_, v)| *v);
    let files = match flag("--files") {
        Some(n) => n.parse().map_err(|_| usage("--files wants a number"))?,
        None => DEFAULT_FILES,
    };
    match (command.as_str(), positional.as_slice()) {
        ("gen-tree", [dir]) => Ok(Command::GenTree {
            dir: PathBuf::from(dir),
            files,
        }),
        ("scan", [dir]) => Ok(Command::Scan {
            dir: PathBuf::from(dir),
            index: flag("--index").map(PathBuf::from),
        }),
        ("bench", []) => Ok(Command::Bench {
            files,
            keep: flag("--keep").map(PathBuf::from),
            last_used_in: flag("--last-used-in").map(PathBuf::from),
            trash: match flag("--trash") {
                Some(n) => n.parse().map_err(|_| usage("--trash wants a number"))?,
                None => 0,
            },
        }),
        (_, []) => Err(usage(format!("{command} needs a folder"))),
        _ => Err(usage(format!("{command}: too many arguments"))),
    }
}

/// `--flag value` pairs, in the order given.
type Flags<'a> = Vec<(&'a str, &'a str)>;

/// Positional arguments, and `--flag value` pairs (every flag takes a value).
fn split(args: &[String]) -> Result<(Vec<&str>, Flags<'_>), UsageError> {
    let mut positional = Vec::new();
    let mut flags = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg.starts_with("--") {
            // `--index --files`: a missing value, not a file named `--files`.
            let value = args
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| usage(format!("{arg} needs a value")))?;
            if flags.iter().any(|(f, _)| f == arg) {
                return Err(usage(format!("{arg} given twice")));
            }
            flags.push((arg.as_str(), value.as_str()));
        } else {
            positional.push(arg.as_str());
        }
    }
    Ok((positional, flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, UsageError> {
        parse(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn commands_with_their_flags() {
        assert_eq!(
            p(&["gen-tree", "t", "--files", "12"]),
            Ok(Command::GenTree {
                dir: "t".into(),
                files: 12
            })
        );
        assert_eq!(
            p(&["gen-tree", "t"]),
            Ok(Command::GenTree {
                dir: "t".into(),
                files: DEFAULT_FILES
            })
        );
        assert_eq!(
            p(&["scan", "t"]),
            Ok(Command::Scan {
                dir: "t".into(),
                index: None
            })
        );
        assert_eq!(
            p(&["scan", "--index", "i.db", "t"]),
            Ok(Command::Scan {
                dir: "t".into(),
                index: Some("i.db".into())
            })
        );
        assert_eq!(
            p(&[
                "bench",
                "--keep",
                "k",
                "--files",
                "5",
                "--last-used-in",
                "h",
                "--trash",
                "7"
            ]),
            Ok(Command::Bench {
                files: 5,
                keep: Some("k".into()),
                last_used_in: Some("h".into()),
                trash: 7
            })
        );
        assert_eq!(
            p(&["bench"]),
            Ok(Command::Bench {
                files: DEFAULT_FILES,
                keep: None,
                last_used_in: None,
                trash: 0
            })
        );
    }

    #[test]
    fn wrong_arguments_are_usage_errors() {
        for args in [
            &[][..],
            &["nope"],
            &["scan"],
            &["scan", "a", "b"],
            &["bench", "a"],
            &["scan", "a", "--files", "3"],
            &["gen-tree", "a", "--files"],
            &["gen-tree", "a", "--files", "-1"],
            &["gen-tree", "a", "--files", "1", "--files", "2"],
            &["bench", "--keep"],
            &["bench", "--trash", "all"],
            &["scan", "a", "--index", "--files"],
        ] {
            assert!(p(args).is_err(), "{args:?}");
        }
    }
}
