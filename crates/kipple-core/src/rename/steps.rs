// SPDX-License-Identifier: GPL-3.0-or-later
//! Applying steps to one name.

use regex::{NoExpand, Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization;

use super::{
    CaseStyle, DateSource, FolderContext, NormaliseMode, Position, RenameIssue, RenameItem, Scope,
    Step, StepError, StepProblem, date,
};
use crate::item::ItemKind;
use crate::names::NameProblem;

/// A compiled pattern may not grow past this many bytes: a hostile one can't eat memory.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// A step ready to run: patterns compiled once for the whole batch.
pub(super) enum Compiled<'a> {
    Replace {
        pattern: Regex,
        with: &'a str,
        literal: bool,
        scope: Scope,
    },
    Plain(&'a Step),
}

pub(super) fn compile(steps: &[Step]) -> Result<Vec<Compiled<'_>>, Vec<StepError>> {
    let mut errors = Vec::new();
    let mut compiled = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let mut fail = |problem| errors.push(StepError { index, problem });
        match step {
            Step::Replace {
                find,
                with,
                regex,
                match_case,
                scope,
            } => {
                if find.is_empty() {
                    fail(StepProblem::EmptyFind);
                    continue;
                }
                let source = if *regex {
                    find.clone()
                } else {
                    regex::escape(find)
                };
                match RegexBuilder::new(&source)
                    .case_insensitive(!match_case)
                    .size_limit(REGEX_SIZE_LIMIT)
                    .build()
                {
                    Ok(pattern) => compiled.push(Compiled::Replace {
                        pattern,
                        with,
                        literal: !regex,
                        scope: *scope,
                    }),
                    Err(_) => fail(StepProblem::BadRegex),
                }
            }
            Step::Date { format, .. } if !date::valid_format(format) => {
                fail(StepProblem::BadDateFormat);
            }
            Step::Extension { to } if to.contains(['.', '/', '\\']) => {
                fail(StepProblem::BadExtension);
            }
            other => compiled.push(Compiled::Plain(other)),
        }
    }
    if errors.is_empty() {
        Ok(compiled)
    } else {
        Err(errors)
    }
}

/// The steps that can't run, if any.
pub fn check_steps(steps: &[Step]) -> Vec<StepError> {
    compile(steps).err().unwrap_or_default()
}

/// A name split where the extension starts.
struct Parts {
    stem: String,
    /// Without the dot; empty when there is none.
    ext: String,
    /// Folders and bundles have none, whatever their name looks like.
    has_extension: bool,
}

impl Parts {
    fn split(name: &str, kind: ItemKind) -> Self {
        let has_extension = matches!(kind, ItemKind::File | ItemKind::Symlink);
        let dot = name
            .rfind('.')
            .filter(|&i| has_extension && i > 0 && i + 1 < name.len());
        let (stem, ext) = match dot {
            Some(i) => (&name[..i], &name[i + 1..]),
            None => (name, ""),
        };
        Self {
            stem: stem.to_owned(),
            ext: ext.to_owned(),
            has_extension,
        }
    }

    fn join(&self) -> String {
        if self.ext.is_empty() {
            self.stem.clone()
        } else {
            format!("{}.{}", self.stem, self.ext)
        }
    }

    fn map(&mut self, scope: Scope, f: impl FnOnce(&str) -> String) {
        match scope {
            Scope::Stem => self.stem = f(&self.stem),
            Scope::Extension if self.has_extension => self.ext = f(&self.ext),
            Scope::Extension => {}
            Scope::Name => {
                let whole = f(&self.join());
                let kind = if self.has_extension {
                    ItemKind::File
                } else {
                    ItemKind::Dir
                };
                *self = Self::split(&whole, kind);
            }
        }
    }
}

pub(super) struct Made {
    pub name: String,
    pub issues: Vec<RenameIssue>,
}

/// The name `item` gets from the steps. `index` is its place in the batch (for counters).
pub(super) fn apply(
    steps: &[Compiled<'_>],
    item: &RenameItem,
    index: usize,
    utc_offset_secs: i32,
) -> Made {
    let mut parts = Parts::split(&item.name, item.kind);
    let mut issues = Vec::new();
    for step in steps {
        match step {
            Compiled::Replace {
                pattern,
                with,
                literal,
                scope,
            } => parts.map(*scope, |text| {
                if *literal {
                    pattern.replace_all(text, NoExpand(with)).into_owned()
                } else {
                    pattern.replace_all(text, *with).into_owned()
                }
            }),
            Compiled::Plain(step) => {
                apply_plain(step, &mut parts, item, index, utc_offset_secs, &mut issues)
            }
        }
    }
    let result = parts.join();
    // A name nobody changed stays exactly as it is (macOS hands out NFD names); a changed one is
    // written in NFC, the form Kipple composes names in.
    let name = if result == item.name {
        result
    } else {
        result.nfc().collect()
    };
    Made { name, issues }
}

fn apply_plain(
    step: &Step,
    parts: &mut Parts,
    item: &RenameItem,
    index: usize,
    utc_offset_secs: i32,
    issues: &mut Vec<RenameIssue>,
) {
    match step {
        Step::Replace { .. } => unreachable!("compiled into Compiled::Replace"),
        Step::Remove { chars, scope } => {
            parts.map(*scope, |text| {
                text.chars().filter(|c| !chars.contains(*c)).collect()
            });
        }
        Step::Prefix { text } => parts.stem.insert_str(0, text),
        Step::Suffix { text } => parts.stem.push_str(text),
        Step::Sequence {
            start,
            by,
            digits,
            position,
            separator,
        } => {
            let n = u64::from(*start) + u64::from(*by) * index as u64;
            let label = format!("{n:0width$}", width = usize::from(*digits));
            join_at(&mut parts.stem, &label, separator, *position);
        }
        Step::Case { style, scope } => parts.map(*scope, |text| change_case(text, *style)),
        Step::Date {
            source,
            format,
            position,
            separator,
        } => {
            let at = match source {
                DateSource::Created => item.created,
                DateSource::Modified => item.modified,
                DateSource::ExifDate => item.taken,
            };
            match at {
                Some(at) => {
                    let label = date::format(at, utc_offset_secs, format);
                    join_at(&mut parts.stem, &label, separator, *position);
                }
                None => issues.push(RenameIssue::MissingDate),
            }
        }
        Step::Trim => {
            parts.stem = parts.stem.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        Step::Normalise { mode } => parts.map(Scope::Name, |text| match mode {
            NormaliseMode::Nfc => text.nfc().collect(),
            NormaliseMode::StripAccents => text
                .nfd()
                .filter(|c| !is_combining_mark(*c))
                .nfc()
                .collect(),
        }),
        Step::Extension { to } => {
            if parts.has_extension {
                parts.ext = to.clone();
            }
        }
    }
}

/// `label` joined to `stem` by `separator`, at the start or the end. An empty stem takes the
/// label alone, so a separator doesn't dangle.
fn join_at(stem: &mut String, label: &str, separator: &str, position: Position) {
    if stem.is_empty() {
        *stem = label.to_owned();
        return;
    }
    match position {
        Position::Start => *stem = format!("{label}{separator}{stem}"),
        Position::End => {
            stem.push_str(separator);
            stem.push_str(label);
        }
    }
}

/// The combining marks blocks that accents live in.
fn is_combining_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

fn change_case(text: &str, style: CaseStyle) -> String {
    match style {
        CaseStyle::Lower => text.chars().flat_map(char::to_lowercase).collect(),
        CaseStyle::Upper => text.chars().flat_map(char::to_uppercase).collect(),
        CaseStyle::Title => {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for c in text.chars() {
                if c.is_alphanumeric() {
                    if word_start {
                        out.extend(c.to_uppercase());
                    } else {
                        out.extend(c.to_lowercase());
                    }
                    word_start = false;
                } else {
                    out.push(c);
                    word_start = true;
                }
            }
            out
        }
        CaseStyle::Kebab => words(text).join("-"),
        CaseStyle::Snake => words(text).join("_"),
    }
}

/// Lower-case words: split at anything that isn't a letter or digit and at a lower-to-upper
/// change (`myFile` is `my`, `file`).
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for c in text.chars() {
        if !c.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        previous_lower = c.is_lowercase() || c.is_numeric();
        current.extend(c.to_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// The naming rules of the target volume, for a name Kipple composes (so it must be NFC).
pub(super) fn check_name(name: &str, folder: &FolderContext) -> Result<(), NameProblem> {
    let os = std::ffi::OsStr::new(name);
    folder.rules.check_new_name(os)?;
    folder.rules.check_path(&folder.path.join(name))
}
