//! File > Import Spreadsheet… on an edited export of the budget in front:
//! the lines it came from are updated, instead of every row being added as
//! a new line (decisions.md, entry 109).
//!
//! - **A row finds its line by Row ID**, never by account or description.
//!   The Line Check (`method_format::export::linecheck`) says whether that
//!   line is still as it was exported; if not, its changes carry a warning.
//! - **Nothing changes unseen.** Nothing starts ticked. [`review`] lists every difference with the
//!   budget's value and the sheet's. [`apply`] makes the ones picked, each
//!   named with both values: if either has changed since, none are made.
//! - **Nothing is dropped unsaid.** A row that matches no line, a Row ID on
//!   two rows, a value that can't be read, and edits to what isn't read
//!   (totals, notes, accounts) are all listed.
//!
//! Lines missing from the sheet stay; rows without a Row ID aren't added.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use method_core::expr::Expr;
use method_core::{recalc, Budget, Cents, Dec, Detail, RecalcOptions, Report, RowId, SetupKind};
use method_format::export::{self, csv, linecheck, Cell};
use method_format::import::{
    actuals, mapping, merge, Book, FileKind, Table, Value, MAX_CELL_CHARS,
};
use serde::{Deserialize, Serialize};

use crate::edit::{self, EditResult, Field};
use crate::messages::{msg, word};
use crate::session::Session;

/// Rows with something not applied that are listed (the count is complete).
pub const NOTES_LISTED: usize = 100;
/// With more changes than this, what each does to the total isn't worked out.
const EFFECTS: usize = 200;
/// How far down the header row is looked for.
const HEADER_ROWS: usize = 100;
/// The Detail columns that are read, or say which line a row is.
const READ: [&str; 19] = [
    "Account",
    "Kind",
    "Description",
    "Amount Formula",
    "Amount",
    "Unit",
    "X",
    "X Unit",
    "Rate Formula",
    "Rate",
    "Rate Unit",
    "Currency",
    "4X",
    "4X Unit",
    "Fringes",
    "Groups",
    "Set",
    "Location",
    "Row ID",
];
const READ_GLOBALS: [&str; 3] = ["Name", "Formula", "Value"];

/// What a spreadsheet shows for a formula gone wrong.
const ERRORS: [&str; 10] = [
    "#REF!", "#N/A", "#VALUE!", "#NAME?", "#DIV/0!", "#NUM!", "#NULL!", "#SPILL!", "#CALC!",
    "#ERROR!",
];

/// What to check before ticking a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The line isn't as it was exported.
    ChangedHere,
    /// The cell holds a formula.
    ReplacesFormula,
    /// The cell is blank.
    Emptied,
    /// The row's account or kind isn't its line's.
    OtherLine,
    /// Its values are another changed line's, and that line's are a third's
    /// or its own: lines traded places.
    Reshuffled,
}

/// One cell that differs.
#[derive(Clone, Debug, Serialize)]
pub struct Change {
    /// `12.rate` (row 12's rate) or `global.SHOOT_DAYS`.
    pub id: String,
    /// The sheet's row number (from 1).
    pub sheet_row: usize,
    /// Empty for a global.
    pub account: String,
    /// The line's description, or the global's name.
    pub what: String,
    /// As the file format names it, or `global`.
    pub field: &'static str,
    pub before: String,
    pub after: String,
    pub why: Vec<Why>,
    /// Why it can't be ticked at all.
    pub problem: Option<String>,
    /// What it alone does to the grand total.
    pub effect: Option<Cents>,
    #[serde(skip)]
    target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Line(RowId, Field),
    Global(String),
}

/// What on a row isn't applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    /// No Row ID: a new line.
    New,
    /// A Row ID this budget doesn't have.
    Unknown,
    /// A Row ID (or a global) on more than one row.
    Twice,
    /// A global this budget doesn't have.
    NoGlobal,
    Account,
    Kind,
    Note,
    FringeRange,
    Total,
    Included,
    /// A formula cleared, its value left.
    FormulaCleared,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkipDto {
    /// The sheet's name, and its row number (from 1).
    pub sheet: String,
    pub row: usize,
    pub what: String,
    pub skip: Skip,
}

/// What `sheet_update_review` returns.
#[derive(Debug, Serialize)]
pub struct Review {
    /// Rows with a Row ID.
    pub rows: usize,
    /// Most of them aren't this budget's lines.
    pub foreign: bool,
    /// Some rows' account or kind isn't their line's.
    pub misplaced: bool,
    /// Some rows' values were other rows' ([`Why::Reshuffled`]).
    pub reshuffled: bool,
    /// The sheet read for lines, and others that would have done.
    pub sheet: String,
    pub other_sheets: Vec<String>,
    /// The sheet read for globals.
    pub globals_sheet: Option<String>,
    /// Columns not read: not there, there twice, and not the export's.
    pub missing_columns: Vec<String>,
    pub repeated_columns: Vec<String>,
    pub extra_columns: Vec<String>,
    /// The sheet has Line Checks.
    pub checked: bool,
    pub changes: Vec<Change>,
    pub skipped: Vec<SkipDto>,
    pub skipped_count: usize,
    /// The budget's rows that aren't on the sheet.
    pub missing: usize,
    pub total: Cents,
}

/// A change picked, as the review showed it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Pick {
    pub id: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub before: Cents,
    pub after: Cents,
}

/// The columns by title; `None` for a title on two of them.
struct Columns {
    header: usize,
    at: BTreeMap<String, Option<usize>>,
}

impl Columns {
    /// The header row is the one with a `key` column.
    fn find(t: &Table, key: &str) -> Option<Columns> {
        let key = mapping::norm(key);
        let header = t
            .rows
            .iter()
            .take(HEADER_ROWS)
            .position(|r| r.iter().any(|v| mapping::norm(v.text()) == key))?;
        let mut at = BTreeMap::new();
        for (c, v) in t.rows[header].iter().enumerate() {
            let title = mapping::norm(v.text());
            if !title.is_empty() {
                at.entry(title).and_modify(|x| *x = None).or_insert(Some(c));
            }
        }
        Some(Columns { header, at })
    }

    fn col(&self, title: &str) -> Option<usize> {
        self.at.get(&mapping::norm(title)).copied().flatten()
    }

    /// The cell under `title`, when the workbook shows it as a date, in
    /// words.
    fn date(&self, t: &Table, r: usize, title: &str) -> Option<String> {
        let c = self.col(title)?;
        t.dates.contains(&(r, c)).then(|| {
            let v = t.cell(r, c).text();
            let day = v.parse::<i64>().ok().and_then(|n| {
                if t.date1904 {
                    actuals::serial_date_1904(n)
                } else {
                    actuals::serial_date(n)
                }
            });
            day.unwrap_or_else(|| v.to_string())
        })
    }

    /// The cell under `title`; `None` when the sheet has no such column.
    fn cell<'t>(&self, t: &'t Table, r: usize, title: &str) -> Option<&'t Value> {
        Some(t.cell(r, self.col(title)?))
    }
}

/// Text as compared: runs of white space are one space.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A cell's text without the `'` the CSV export puts before text that would
/// run as a formula.
fn typed(v: &Value, kind: FileKind) -> String {
    let s = v.text().trim();
    match s.strip_prefix('\'') {
        Some(rest) if kind != FileKind::Xlsx && csv::neutralize(rest) == s => rest.to_string(),
        _ => s.to_string(),
    }
}

/// Whether a spreadsheet program, which keeps 15 digits, would show `a` and
/// `b` as one number.
fn same_number(a: Dec, b: Dec) -> bool {
    fn fifteen(d: Dec) -> Option<i128> {
        let s = d.to_string();
        let (whole, part) = s.split_once('.').unwrap_or((&s, ""));
        let raw: i128 = format!("{whole}{part:0<9}").parse().ok()?;
        let digits = raw.unsigned_abs().to_string().len() as u32;
        let Some(p) = digits.checked_sub(15).map(|n| 10i128.pow(n)) else {
            return Some(raw);
        };
        Some((raw + raw.signum() * (p / 2)) / p * p)
    }
    a == b || fifteen(a).is_some_and(|x| Some(x) == fifteen(b))
}

/// Whether `s` is a date as a spreadsheet program writes one in a CSV, which
/// as a formula would be a sum: `1/2/2026`, `2026-01-02`, `1.2.26`.
fn looks_like_a_date(s: &str) -> bool {
    ['/', '-', '.'].iter().any(|sep| {
        let parts: Vec<&str> = s.split(*sep).collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|p| p.bytes().all(|b| b.is_ascii_digit()) && matches!(p.len(), 1 | 2 | 4))
    })
}

/// A cell as a number, `Err` with its text when it isn't one. Where the comma
/// is the decimal point, a point alone might be grouping (`1.234`), a date
/// (`02.01`) or another place's decimals: only `now`'s own number is taken.
fn cell_number(t: &Table, v: &Value, now: Option<Dec>) -> Result<Option<Dec>, String> {
    let text = v.text().trim();
    let bad = |_| text.to_string();
    if t.decimal_comma && text.contains('.') && !text.contains(',') {
        let d = mapping::parse_number_text(text, false).map_err(bad)?;
        return match (d, now) {
            (Some(d), Some(n)) if same_number(d, n) => Ok(Some(n)),
            _ => Err(text.to_string()),
        };
    }
    mapping::cell_number(v, t.decimal_comma).map_err(bad)
}

fn date_problem(shown: String) -> New {
    let why = msg("engine.update.date", &[("value", &shown)]);
    New::bad(shown, why)
}

/// What a change puts in a cell.
struct New {
    after: String,
    why: Option<Why>,
    problem: Option<String>,
}

impl New {
    fn of(after: impl Into<String>) -> New {
        let after = after.into();
        New {
            why: after.is_empty().then_some(Why::Emptied),
            after,
            problem: None,
        }
    }

    fn bad(after: impl Into<String>, problem: String) -> New {
        New {
            after: after.into(),
            why: None,
            problem: Some(problem),
        }
    }
}

struct Planner<'a> {
    b: &'a Budget,
    r: &'a Report,
    book: &'a Book,
    foreign: bool,
    misplaced: bool,
    sheet: String,
    other_sheets: Vec<String>,
    globals_sheet: Option<String>,
    columns: [Vec<String>; 3],
    rows: usize,
    checked: bool,
    changes: Vec<Change>,
    skipped: Vec<SkipDto>,
    missing: usize,
}

impl Planner<'_> {
    /// `text` worked out with the budget's globals.
    fn value_of(&self, text: &str) -> Option<Dec> {
        let e = Expr::parse(text).ok()?;
        e.eval(&|n| self.r.globals.get(n).copied()).ok()
    }

    /// What the sheet's formula and value cells (`None`: no such column) put
    /// in a cell that holds formula `now`, which comes to `value`.
    fn number(
        &self,
        t: &Table,
        now: &str,
        value: Option<Dec>,
        f: Option<&Value>,
        v: Option<&Value>,
    ) -> Option<New> {
        let now = now.trim();
        let formula_cell = f;
        let formula = f.and_then(|f| {
            let text = typed(f, self.book.kind);
            let src = text.strip_prefix('=').unwrap_or(&text).trim();
            let plain = now.parse::<Dec>().ok();
            let as_number = cell_number(t, f, plain).ok().flatten();
            if squash(src) == squash(now)
                || now
                    .parse::<Dec>()
                    .is_ok_and(|n| as_number.is_some_and(|d| same_number(n, d)))
            {
                return None;
            }
            // A formula cleared beside a value: the value speaks.
            if src.is_empty() && v.is_some_and(|v| !v.is_empty()) {
                return None;
            }
            // A formula first, as typing it in the grid would take it.
            let text = match (self.value_of(src), as_number) {
                (None, Some(d)) => d.to_string(),
                (_, Some(d)) if matches!(f, Value::Number(_)) => d.to_string(),
                _ => src.to_string(),
            };
            Some(text)
        });
        let number = v.and_then(|v| match cell_number(t, v, value) {
            Ok(None) => value.is_some().then_some(Ok(None)),
            Ok(Some(d)) if value.is_some_and(|n| same_number(n, d)) => None,
            Ok(Some(d)) => Some(Ok(Some(d))),
            Err(text) => Some(Err(text)),
        });
        // A cell that holds a formula, whatever replaces it.
        let over = |mut n: New| {
            if is_formula(now) && n.why.is_none() {
                n.why = Some(Why::ReplacesFormula);
            }
            n
        };
        let checked = |f: String| {
            let dubious = t.decimal_comma && {
                let s = formula_cell.map_or("", |v| v.text().trim());
                s.contains('.') && s.parse::<Dec>().is_ok()
            };
            if dubious {
                let why = msg("engine.update.not_number", &[("value", &f)]);
                return New::bad(f, why);
            }
            if looks_like_a_date(&f) {
                return date_problem(f);
            }
            if f.is_empty() || self.value_of(&f).is_some() {
                New::of(f)
            } else {
                let why = msg("engine.update.bad_formula", &[("value", &f)]);
                New::bad(f, why)
            }
        };
        Some(over(match (formula, number) {
            (None, None) => return None,
            (Some(f), None) => checked(f),
            (None, Some(Err(text))) => {
                let why = msg("engine.update.not_number", &[("value", &text)]);
                New::bad(text, why)
            }
            (None, Some(Ok(None))) => New::of(""),
            (None, Some(Ok(Some(d)))) => New::of(d.to_string()),
            (Some(f), Some(Ok(None))) if f.is_empty() => New::of(""),
            (Some(f), Some(Ok(Some(d))))
                if self.value_of(&f).is_some_and(|x| same_number(x, d)) =>
            {
                checked(f)
            }
            (Some(f), Some(n)) => {
                let n = match n {
                    Ok(d) => d.map(|d| d.to_string()).unwrap_or_default(),
                    Err(text) => text,
                };
                New::bad(format!("{f} / {n}"), word("engine.update.disagree"))
            }
        }))
    }

    /// What the sheet's `text` puts in a cell that holds `now`.
    fn text(&self, field: Field, now: &str, v: &Value) -> Option<New> {
        // Longer than a spreadsheet's cell holds: it didn't all go out.
        if now.chars().count() > MAX_CELL_CHARS {
            return None;
        }
        let mut text = typed(v, self.book.kind);
        if squash(&text) == squash(now) {
            return None;
        }
        if ERRORS.contains(&text.as_str()) {
            let why = msg("engine.update.sheet_error", &[("value", &text)]);
            return Some(New::bad(text, why));
        }
        let b = self.b;
        let named = |keys: Vec<&String>, s: &str| -> String {
            if keys.iter().any(|k| *k == s) {
                return s.to_string();
            }
            let mut same = keys.iter().filter(|k| k.eq_ignore_ascii_case(s));
            match (same.next(), same.next()) {
                (Some(k), None) => k.to_string(),
                _ => s.to_string(),
            }
        };
        match field {
            Field::Unit | Field::Unit2 | Field::Unit3 | Field::Unit4 => {
                text = named(b.units.keys().collect(), &text);
            }
            Field::Set => text = named(b.sets.keys().collect(), &text),
            Field::Location => text = named(b.locations.keys().collect(), &text),
            Field::Currency => {
                text = named(b.currencies.keys().collect(), &text);
                if text.eq_ignore_ascii_case(&b.base_currency) {
                    text.clear();
                }
            }
            Field::Fringes | Field::Groups => {
                let (keys, kind): (Vec<&String>, _) = if field == Field::Fringes {
                    (b.fringes.keys().collect(), SetupKind::Fringe)
                } else {
                    (b.groups.keys().collect(), SetupKind::Group)
                };
                let names: BTreeSet<String> = mapping::cell_list(&Value::Text(text))
                    .iter()
                    .map(|n| named(keys.clone(), n))
                    .collect();
                let after = names.iter().cloned().collect::<Vec<_>>().join(", ");
                if let Some(n) = names.iter().find(|n| !keys.contains(n)) {
                    let what = edit::kind_word(kind);
                    let why = msg("engine.edit.no_such", &[("what", &what), ("name", n)]);
                    return Some(New::bad(after, why));
                }
                text = after;
            }
            _ => {}
        }
        (squash(&text) != squash(now)).then(|| New::of(text))
    }

    fn skip(&mut self, t: &Table, r: usize, what: &str, skip: Skip) {
        self.skipped.push(SkipDto {
            sheet: t.name.clone(),
            row: r + 1,
            what: crate::sheet_import::clip(&squash(what), 120),
            skip,
        });
    }

    /// Whether the line is as exported; `None` when the sheet doesn't say (a
    /// CSV, an older export).
    fn unchanged(&self, cols: &Columns, t: &Table, r: usize, code: &str) -> Option<bool> {
        Some(cols.cell(t, r, linecheck::LINE_CHECK)?.text().trim() == code)
    }

    fn change(&mut self, mut c: Change, new: New, doubts: &[Why]) {
        c.why = doubts.iter().copied().chain(new.why).collect();
        c.problem = new.problem;
        c.after = new.after;
        if c.problem.is_none() {
            // Any reason the budget itself would refuse it.
            c.problem = match &c.target {
                Target::Line(id, field) => edit::details(self.b)
                    .find(|d| d.id == *id)
                    .map(|d| edit::check_field(d, *field))
                    .unwrap_or(Ok(()))
                    .and_then(|()| edit::check_entry(self.b, *field, &c.after)),
                Target::Global(name) => edit::set_global(&mut globals_only(self.b), name, &c.after),
            }
            .err();
        }
        self.changes.push(c);
    }

    fn lines(&mut self, t: &Table, cols: &Columns, now: &export::Sheet) -> Option<()> {
        let codes = linecheck::codes(now)?;
        let here: Vec<(&str, &Detail)> = self
            .b
            .categories()
            .flat_map(|c| &c.accounts)
            .flat_map(|a| a.details.iter().map(|d| (a.code.as_str(), d)))
            .collect();
        let mut by_id: HashMap<RowId, Option<usize>> = HashMap::new();
        for (i, (_, d)) in here.iter().enumerate() {
            // An id on two lines finds neither.
            by_id
                .entry(d.id)
                .and_modify(|x| *x = None)
                .or_insert(Some(i));
        }
        let id_col = cols.col("Row ID")?;
        let rows: Vec<usize> = (cols.header + 1..t.rows.len())
            .filter(|&r| t.rows[r].iter().any(|v| !v.is_empty()))
            .collect();
        let mut times: HashMap<RowId, usize> = HashMap::new();
        for id in rows
            .iter()
            .filter_map(|&r| merge::row_id(t.cell(r, id_col)))
        {
            *times.entry(id).or_default() += 1;
        }
        self.rows = times.values().sum();
        self.checked = cols.col(linecheck::LINE_CHECK).is_some();

        // Is it this budget's sheet? A row bears it out when its line is as
        // exported, or has the same description in the same account.
        let says = |r: usize, title: &str| {
            let v = cols.cell(t, r, title).unwrap_or(&Value::Empty);
            squash(&typed(v, self.book.kind))
        };
        let line = |r: usize| -> Option<usize> {
            let id = merge::row_id(t.cell(r, id_col))?;
            by_id.get(&id).copied().flatten()
        };
        // A CSV's 10-01 may come back as 1-Oct: that is no account of ours.
        let codes_here: BTreeSet<String> = here.iter().map(|(a, _)| squash(a)).collect();
        let is_account = |r: usize| codes_here.contains(&says(r, "Account"));
        let borne_out = rows
            .iter()
            .filter(|&&r| {
                line(r).is_some_and(|i| {
                    let (account, d) = here[i];
                    let what = squash(&d.description);
                    self.unchanged(cols, t, r, &codes[i]) == Some(true)
                        || !what.is_empty()
                            && what == says(r, "Description")
                            && (account == says(r, "Account") || !is_account(r))
                })
            })
            .count();
        if borne_out == 0 {
            return None;
        }
        self.foreign = borne_out * 2 < self.rows;

        let on_sheet: BTreeSet<usize> = rows.iter().filter_map(|&r| line(r)).collect();
        let matched: Vec<(usize, Result<usize, Skip>, String)> = rows
            .iter()
            .map(|&r| {
                let id = merge::row_id(t.cell(r, id_col));
                let found = match id {
                    None if t.cell(r, id_col).is_empty() => Err(Skip::New),
                    Some(id) if times[&id] > 1 => Err(Skip::Twice),
                    _ => line(r).ok_or(Skip::Unknown),
                };
                (r, found, says(r, "Description"))
            })
            .collect();
        self.missing = here.len() - on_sheet.len();
        let cells = |i: usize| -> BTreeMap<&str, &Cell> {
            let titles = now.columns.iter().map(String::as_str);
            titles.zip(&now.rows[i]).collect()
        };

        // Is each row its line's? Sorted with the Row ID column left out, a
        // sheet gives every line another's cells.
        let other: BTreeSet<usize> = matched
            .iter()
            .filter(|(r, found, _)| {
                found.is_ok_and(|i| {
                    ["Account", "Kind"].iter().any(|title| {
                        let old = csv::raw_text(cells(i)[title]);
                        cols.cell(t, *r, title)
                            .is_some_and(|v| !self.same(t, v, &old))
                    })
                })
            })
            .map(|(r, ..)| *r)
            .collect();
        self.misplaced = !other.is_empty();

        for (r, found, what) in matched {
            match found {
                Err(s) => self.skip(t, r, &what, s),
                Ok(i) => {
                    let (account, d) = here[i];
                    let mut doubts = Vec::new();
                    if self.unchanged(cols, t, r, &codes[i]) == Some(false) {
                        doubts.push(Why::ChangedHere);
                    }
                    if other.contains(&r) {
                        doubts.push(Why::OtherLine);
                    }
                    self.line(t, cols, r, account, d, &cells(i), &doubts);
                }
            }
        }
        self.warn_reshuffled(&here, now);
        Some(())
    }

    /// Whether the sheet's cell says what the budget's, `old`, does.
    fn same(&self, t: &Table, v: &Value, old: &str) -> bool {
        let same_digits = || {
            let n = mapping::cell_number(v, t.decimal_comma).ok().flatten();
            n.is_some() && n == mapping::parse_decimal(old).ok()
        };
        // Longer than a spreadsheet's cell holds: it didn't all go out.
        old.chars().count() > MAX_CELL_CHARS
            || squash(&typed(v, self.book.kind)) == squash(old)
            || same_digits()
    }

    /// The columns of `t` that aren't read: of `read`, those that aren't
    /// there or are there twice, and those the export (`known`) doesn't have.
    fn columns(&mut self, t: &Table, cols: &Columns, read: &[&str], known: &[String], on: &str) {
        let named = |s: &str| {
            if on.is_empty() {
                s.to_string()
            } else {
                format!("{on}: {s}")
            }
        };
        for title in read {
            match cols.at.get(&mapping::norm(title)) {
                None => self.columns[0].push(named(title)),
                Some(None) => self.columns[1].push(named(title)),
                Some(Some(_)) => {}
            }
        }
        for c in 0..t.width() {
            let title = t.cell(cols.header, c).text().trim();
            let ours = |k: &str| mapping::norm(k) == mapping::norm(title);
            if known.iter().any(|k| ours(k)) || ours(linecheck::LINE_CHECK) {
                continue;
            }
            if !title.is_empty() {
                self.columns[2].push(named(title));
            } else if (cols.header + 1..t.rows.len()).any(|r| !t.cell(r, c).is_empty()) {
                self.columns[2].push(named(&export::xlsx::column_name(c)));
            }
        }
    }

    /// Warns of lines that traded places ([`reshuffled`]).
    fn warn_reshuffled(&mut self, here: &[(&str, &Detail)], now: &export::Sheet) {
        let key = |cell: &str, text: &str| {
            let number = ["amount", "x", "rate", "x4"].contains(&cell);
            match self.value_of(text) {
                Some(d) if number => d.to_string(),
                _ => squash(text),
            }
        };
        let mut will: HashMap<RowId, [Option<String>; CELLS.len()]> = HashMap::new();
        for c in self.changes.iter().filter(|c| c.problem.is_none()) {
            if let Target::Line(id, _) = c.target {
                if let Some(at) = CELLS.iter().position(|(k, _)| *k == c.field) {
                    will.entry(id).or_default()[at] = Some(key(c.field, &c.after));
                }
            }
        }
        let at = CELLS.map(|(k, title)| (k, now.columns.iter().position(|c| c == title)));
        let lines: Vec<Changed<'_>> = here
            .iter()
            .zip(&now.rows)
            .filter_map(|((account, d), row)| {
                Some(Changed {
                    id: d.id,
                    account,
                    was: at
                        .map(|(k, c)| c.map_or(String::new(), |c| key(k, &csv::raw_text(&row[c])))),
                    will: will.remove(&d.id)?,
                })
            })
            .collect();
        let warn = reshuffled(&lines);
        for c in &mut self.changes {
            if matches!(c.target, Target::Line(id, _) if warn.contains(&id)) {
                c.why.push(Why::Reshuffled);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        t: &Table,
        cols: &Columns,
        r: usize,
        account: &str,
        d: &Detail,
        now: &BTreeMap<&str, &Cell>,
        doubts: &[Why],
    ) {
        let before = self.changes.len();
        let add = |p: &mut Self, field: Field, key: &'static str, old: &str, new: New| {
            let c = Change {
                id: format!("{}.{key}", d.id),
                sheet_row: r + 1,
                account: account.to_string(),
                what: d.description.clone(),
                field: key,
                before: old.to_string(),
                after: String::new(),
                why: Vec::new(),
                problem: None,
                effect: None,
                target: Target::Line(d.id, field),
            };
            p.change(c, new, doubts);
        };
        for (field, key, title) in [
            (Field::Description, "description", "Description"),
            (Field::Unit, "unit", "Unit"),
            (Field::Unit2, "unit2", "X Unit"),
            (Field::Unit3, "unit3", "Rate Unit"),
            (Field::Unit4, "unit4", "4X Unit"),
            (Field::Currency, "currency", "Currency"),
            (Field::Fringes, "fringes", "Fringes"),
            (Field::Groups, "groups", "Groups"),
            (Field::Set, "set", "Set"),
            (Field::Location, "location", "Location"),
        ] {
            let Some(v) = cols.cell(t, r, title) else {
                continue;
            };
            let old = csv::raw_text(now[title]);
            if let Some(new) = self.text(field, &old, v) {
                let new = cols.date(t, r, title).map_or(new, date_problem);
                add(self, field, key, &old, new);
            }
        }
        for (field, key, title, formula, held) in [
            (
                Field::Amount,
                "amount",
                "Amount",
                Some("Amount Formula"),
                &d.amount,
            ),
            (Field::X, "x", "X", None, &d.x),
            (Field::Rate, "rate", "Rate", Some("Rate Formula"), &d.rate),
            (Field::X4, "x4", "4X", None, &d.x4),
        ] {
            // Only a line's own Rate: an adjustment's is the lines above it.
            let value_col = field != Field::Rate || d.kind == method_core::RowKind::Line;
            let v = cols.cell(t, r, title).filter(|_| value_col);
            let f = formula.and_then(|f| cols.cell(t, r, f));
            let date = cols.date(t, r, title).or_else(|| cols.date(t, r, formula?));
            let value = match now[title] {
                Cell::Number(n) => Some(*n),
                _ => None,
            };
            if let Some(new) = self.number(t, &held.0, value, f, v) {
                let new = date.map_or(new, date_problem);
                add(self, field, key, &held.0, new);
            } else if formula_cleared(&held.0, f) {
                self.skip(t, r, &d.description, Skip::FormulaCleared);
            }
        }

        // What isn't read, where an edit to it shows.
        for (title, skip) in [
            ("Category", Skip::Account),
            ("Account", Skip::Account),
            ("Account Name", Skip::Account),
            ("Included", Skip::Included),
            ("Kind", Skip::Kind),
            ("Note", Skip::Note),
            ("Fringe Range", Skip::FringeRange),
        ] {
            let Some(v) = cols.cell(t, r, title) else {
                continue;
            };
            let old = csv::raw_text(now[title]);
            if !self.same(t, v, &old) {
                self.skip(t, r, &d.description, skip);
            }
        }
        if self.changes.len() == before {
            // An adjustment's Rate is worked out too.
            let rate = (d.kind == method_core::RowKind::Adjustment).then_some("Rate");
            let worked_out = ["Subtotal", "Total", "Fringe Total"]
                .into_iter()
                .chain(rate);
            let over = worked_out.into_iter().any(|title| {
                let Some(v) = cols.cell(t, r, title) else {
                    return false;
                };
                let old = match now[title] {
                    Cell::Money(c) => Some(*c),
                    _ => None,
                };
                mapping::cell_money(v, t.decimal_comma) != Ok(old)
            });
            if over {
                self.skip(t, r, &d.description, Skip::Total);
            }
        }
    }

    fn globals(&mut self, t: &Table, now: &export::Sheet) {
        let Some(cols) = Columns::find(t, "Name") else {
            return;
        };
        self.checked &= cols.col(linecheck::LINE_CHECK).is_some();
        self.columns(t, &cols, &READ_GLOBALS, &now.columns, &t.name);
        let (Some(name_col), Some(codes)) = (cols.col("Name"), linecheck::codes(now)) else {
            return;
        };
        let rows: Vec<(usize, String)> = (cols.header + 1..t.rows.len())
            .map(|r| (r, t.cell(r, name_col).text().trim().to_string()))
            .filter(|(_, n)| !n.is_empty())
            .collect();
        for (r, name) in &rows {
            let Some(i) = self.b.globals.keys().position(|k| k == name) else {
                self.skip(t, *r, name, Skip::NoGlobal);
                continue;
            };
            if rows.iter().filter(|(_, n)| n == name).count() > 1 {
                self.skip(t, *r, name, Skip::Twice);
                continue;
            }
            let held = self.b.globals[name].0.clone();
            let new = self.number(
                t,
                &held,
                self.r.globals.get(name).copied(),
                cols.cell(t, *r, "Formula"),
                cols.cell(t, *r, "Value"),
            );
            if new.is_none() && formula_cleared(&held, cols.cell(t, *r, "Formula")) {
                self.skip(t, *r, name, Skip::FormulaCleared);
            }
            if let Some(new) = new {
                let date = cols
                    .date(t, *r, "Value")
                    .or_else(|| cols.date(t, *r, "Formula"));
                let new = date.map_or(new, date_problem);
                let changed = self.unchanged(&cols, t, *r, &codes[i]) == Some(false);
                let doubts: &[Why] = if changed { &[Why::ChangedHere] } else { &[] };
                let c = Change {
                    id: format!("global.{name}"),
                    sheet_row: r + 1,
                    account: String::new(),
                    what: name.clone(),
                    field: "global",
                    before: held,
                    after: String::new(),
                    why: Vec::new(),
                    problem: None,
                    effect: None,
                    target: Target::Global(name.clone()),
                };
                self.change(c, new, doubts);
            }
        }
    }
}

/// Whether a cell holds a formula, not a number or nothing.
fn is_formula(held: &str) -> bool {
    let held = held.trim();
    !held.is_empty() && held.parse::<Dec>().is_err()
}

/// The cells a change can be to, with the export's column of their values.
const CELLS: [(&str, &str); 14] = [
    ("description", "Description"),
    ("amount", "Amount"),
    ("unit", "Unit"),
    ("x", "X"),
    ("unit2", "X Unit"),
    ("rate", "Rate"),
    ("unit3", "Rate Unit"),
    ("x4", "4X"),
    ("unit4", "4X Unit"),
    ("currency", "Currency"),
    ("fringes", "Fringes"),
    ("groups", "Groups"),
    ("set", "Set"),
    ("location", "Location"),
];

/// A line the sheet changes: what its cells hold, and what the changed ones
/// would hold, in [`CELLS`]' order.
struct Changed<'a> {
    id: RowId,
    account: &'a str,
    was: [String; CELLS.len()],
    will: [Option<String>; CELLS.len()],
}

/// A [`Changed`] line with each different text as a number, so that comparing
/// two lines is quick.
struct Cells {
    was: [u32; CELLS.len()],
    will: [Option<u32>; CELLS.len()],
    /// How many cells change.
    n: usize,
}

impl Cells {
    /// Whether this line's new cells are mostly `other`'s: at least two, and
    /// more than half or the description among them.
    fn takes(&self, other: &Cells) -> bool {
        let same = |c: usize| self.will[c] == Some(other.was[c]);
        let n = (0..CELLS.len()).filter(|c| same(*c)).count();
        n >= 2 && (n * 2 > self.n || same(0))
    }
}

/// The lines of `group` that traded places: each takes another's cells and
/// has its own taken, all the way round. An edit that only makes lines alike,
/// or raises them all, has an end, and everything along it drops out.
///
/// Every pair is compared once to count who takes from whom, and the lines
/// left again only as each one drops out, so at most twice over.
fn rings(all: &[Cells], group: &[usize]) -> Vec<usize> {
    // One changed cell takes from nobody.
    let g: Vec<&Cells> = group
        .iter()
        .map(|i| &all[*i])
        .filter(|l| l.n >= 2)
        .collect();
    let at: Vec<usize> = group.iter().copied().filter(|i| all[*i].n >= 2).collect();
    let mut takes = vec![0usize; g.len()];
    let mut taken = vec![0usize; g.len()];
    for a in 0..g.len() {
        for b in (0..g.len()).filter(|b| *b != a) {
            if g[a].takes(g[b]) {
                takes[a] += 1;
                taken[b] += 1;
            }
        }
    }
    let mut left = vec![true; g.len()];
    let mut out: Vec<usize> = Vec::new();
    for i in 0..g.len() {
        if takes[i] == 0 || taken[i] == 0 {
            left[i] = false;
            out.push(i);
        }
    }
    while let Some(x) = out.pop() {
        for i in 0..g.len() {
            if !left[i] {
                continue;
            }
            if g[i].takes(g[x]) {
                takes[i] -= 1;
            }
            if g[x].takes(g[i]) {
                taken[i] -= 1;
            }
            if takes[i] == 0 || taken[i] == 0 {
                left[i] = false;
                out.push(i);
            }
        }
    }
    (0..g.len()).filter(|i| left[*i]).map(|i| at[i]).collect()
}

/// [`rings`] in column `c` alone: a line takes from every line that held its
/// new value. Counted by value, so however long the chain, each line is
/// looked at once or twice.
fn column_rings(all: &[Cells], group: &[usize], c: usize) -> Vec<usize> {
    let moved = |i: &usize| all[*i].will[c].is_some_and(|w| w != all[*i].was[c]);
    let lines: Vec<(usize, u32, u32)> = group
        .iter()
        .copied()
        .filter(moved)
        .filter_map(|i| Some((i, all[i].was[c], all[i].will[c]?)))
        .collect();
    // By value: the lines that held it, and that would.
    let mut held: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut wanted: HashMap<u32, Vec<usize>> = HashMap::new();
    for (n, (_, was, will)) in lines.iter().enumerate() {
        held.entry(*was).or_default().push(n);
        wanted.entry(*will).or_default().push(n);
    }
    let count = |m: &HashMap<u32, Vec<usize>>| -> HashMap<u32, usize> {
        m.iter().map(|(v, l)| (*v, l.len())).collect()
    };
    let (mut holding, mut wanting) = (count(&held), count(&wanted));
    let mut left = vec![true; lines.len()];
    let mut out: Vec<usize> = Vec::new();
    for (n, (_, was, will)) in lines.iter().enumerate() {
        if !holding.contains_key(will) || !wanting.contains_key(was) {
            left[n] = false;
            out.push(n);
        }
    }
    while let Some(n) = out.pop() {
        let (_, was, will) = lines[n];
        // The last to hold (or want) a value: those that want (or hold) it
        // have nobody now.
        for (counts, value, others) in [(&mut holding, was, &wanted), (&mut wanting, will, &held)] {
            let Some(k) = counts.get_mut(&value) else {
                continue;
            };
            *k -= 1;
            if *k == 0 {
                for o in others.get(&value).into_iter().flatten() {
                    if std::mem::replace(&mut left[*o], false) {
                        out.push(*o);
                    }
                }
            }
        }
    }
    (0..lines.len())
        .filter(|n| left[*n])
        .map(|n| lines[n].0)
        .collect()
}

/// The lines whose cells the sheet has in another order: rows sorted with
/// some of their columns left behind. Over the whole sheet, where more lines
/// trade values by chance, it takes more of them than within an account.
fn reshuffled(lines: &[Changed<'_>]) -> BTreeSet<RowId> {
    let mut texts: HashMap<&str, u32> = HashMap::new();
    let mut number = |s| {
        let next = texts.len() as u32;
        *texts.entry(s).or_insert(next)
    };
    let all: Vec<Cells> = lines
        .iter()
        .map(|l| Cells {
            was: l.was.each_ref().map(|s| number(s)),
            will: l.will.each_ref().map(|s| s.as_deref().map(&mut number)),
            n: l.will.iter().flatten().count(),
        })
        .collect();
    let mut accounts: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, l) in lines.iter().enumerate() {
        accounts.entry(l.account).or_default().push(i);
    }
    let whole = (0..lines.len()).collect();
    let groups = accounts.into_values().map(|g| (g, false));
    let mut out = BTreeSet::new();
    for (group, whole) in groups.chain([(whole, true)]) {
        let ring = rings(&all, &group);
        if ring.len() >= if whole { 5 } else { 2 } {
            out.extend(ring.iter().map(|i| lines[*i].id));
        }
        // One column by itself: the same values, each as often as before.
        for (c, (key, _)) in CELLS.iter().enumerate() {
            let ring = column_rings(&all, &group, c);
            let mut was: Vec<u32> = ring.iter().map(|i| all[*i].was[c]).collect();
            let mut will: Vec<u32> = ring.iter().filter_map(|i| all[*i].will[c]).collect();
            was.sort_unstable();
            will.sort_unstable();
            let mut values = was.clone();
            values.dedup();
            // Two values trading places may be a tag moved between lines.
            let figures = ["amount", "rate"].contains(key);
            let telling = values.len() >= 3 || figures && !whole;
            if ring.len() >= if whole { 5 } else { 3 } && telling && was == will {
                out.extend(ring.iter().map(|i| lines[*i].id));
            }
        }
    }
    out
}

/// Whether formula `held` was cleared on the sheet.
fn formula_cleared(held: &str, f: Option<&Value>) -> bool {
    f.is_some_and(Value::is_empty) && is_formula(held)
}

/// `b`'s globals alone, to try setting one.
fn globals_only(b: &Budget) -> Budget {
    let mut out = Budget::new("", b.base_currency.as_str());
    out.globals = b.globals.clone();
    out
}

/// `b`'s report, or why it can't be worked out, in words.
fn report(b: &Budget) -> Result<Report, String> {
    recalc(b, &RecalcOptions::default()).map_err(|e| e.to_string())
}

/// The plan; `None` when no sheet in `book` is an export of `b`.
fn plan<'a>(b: &'a Budget, r: &'a Report, book: &'a Book) -> Result<Option<Planner<'a>>, String> {
    // Sheets laid out as the export's Detail, the likeliest first.
    let mut fits: Vec<(&Table, Columns)> = book
        .tables
        .iter()
        .filter_map(|t| {
            let cols = Columns::find(t, "Row ID")?;
            let known = READ
                .iter()
                .filter(|c| cols.at.contains_key(&mapping::norm(c)));
            (known.count() >= 3).then_some((t, cols))
        })
        .collect();
    fits.sort_by_key(|(t, _)| (t.hidden, t.name != export::DETAIL));
    if fits.is_empty() {
        return Ok(None);
    }
    if fits.iter().all(|(_, cols)| cols.col("Row ID").is_none()) {
        return Err(word("engine.update.row_ids"));
    }
    let wb = export::workbook(b, r).map_err(|e| e.to_string())?;
    let mut p = Planner {
        b,
        r,
        book,
        foreign: false,
        misplaced: false,
        sheet: String::new(),
        other_sheets: Vec::new(),
        globals_sheet: None,
        columns: Default::default(),
        rows: 0,
        checked: false,
        changes: Vec::new(),
        skipped: Vec::new(),
        missing: 0,
    };
    let Some(detail) = wb.sheet(export::DETAIL) else {
        return Ok(None);
    };
    let Some(at) = fits
        .iter()
        .position(|(t, cols)| p.lines(t, cols, detail).is_some())
    else {
        return Ok(None);
    };
    let (t, cols) = &fits[at];
    p.sheet = t.name.clone();
    p.other_sheets = fits
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != at)
        .map(|(_, (t, _))| t.name.clone())
        .collect();
    p.columns(t, cols, &READ, &detail.columns, "");
    // Globals by its name, else by its columns.
    let by_name = |t: &&Table| t.name.trim().eq_ignore_ascii_case("Globals");
    let by_columns = |t: &&Table| {
        Columns::find(t, "Name").is_some_and(|c| {
            READ_GLOBALS.iter().all(|x| c.col(x).is_some())
                && t.rows[c.header].iter().filter(|v| !v.is_empty()).count() <= 4
        })
    };
    let globals =
        (book.tables.iter().find(by_name)).or_else(|| book.tables.iter().find(by_columns));
    p.globals_sheet = globals.map(|g| g.name.clone());
    if t.truncated || globals.is_some_and(|g| g.truncated) {
        return Err(word("engine.update.cut"));
    }
    if let (Some(g), Some(now)) = (globals, wb.sheet("Globals")) {
        p.globals(g, now);
        // Globals first: the lines use them.
        p.changes
            .sort_by_key(|c| !matches!(c.target, Target::Global(_)));
    }
    Ok(Some(p))
}

/// Makes `c` in `b`, as typing it would.
fn make(b: &mut Budget, c: &Change) -> EditResult {
    match &c.target {
        Target::Global(name) => edit::set_global(b, name, &c.after),
        Target::Line(id, field) => {
            edit::check_entry(b, *field, &c.after)?;
            let mut rows = edit::rows_by_id(b, &BTreeSet::from([*id]));
            let d = rows.get_mut(id).ok_or_else(|| edit::row_gone(*id))?;
            edit::apply_field(d, *field, &c.after)
        }
    }
}

/// `b` as `changes` alone leave it.
fn with(b: &Budget, changes: &[&Change]) -> EditResult<Budget> {
    let mut out = b.clone();
    for c in changes {
        make(&mut out, c)?;
    }
    Ok(out)
}

/// The changes `book`, an edited export of `b`, would make; `None` when it
/// isn't one. Changes nothing.
pub fn review(b: &Budget, book: &Book) -> Result<Option<Review>, String> {
    // A budget that doesn't add up can't be compared: it imports as any sheet.
    let Ok(r) = report(b) else { return Ok(None) };
    let Some(p) = plan(b, &r, book)? else {
        return Ok(None);
    };
    let mut changes = p.changes;
    let reshuffled = changes.iter().any(|c| c.why.contains(&Why::Reshuffled));
    let [missing_columns, repeated_columns, extra_columns] = p.columns;
    if changes.len() <= EFFECTS {
        // Copied once a change: without the saved versions, which no total uses.
        let mut b = b.clone();
        b.versions.clear();
        for c in &mut changes {
            if c.problem.is_none() {
                let after = with(&b, &[c]).and_then(|b| report(&b));
                c.effect = after
                    .ok()
                    .map(|a| a.grand_total.saturating_sub(r.grand_total));
            }
        }
    }
    Ok(Some(Review {
        rows: p.rows,
        foreign: p.foreign,
        misplaced: p.misplaced,
        reshuffled,
        sheet: p.sheet,
        other_sheets: p.other_sheets,
        globals_sheet: p.globals_sheet,
        missing_columns,
        repeated_columns,
        extra_columns,
        checked: p.checked,
        changes,
        skipped_count: p.skipped.len(),
        skipped: p.skipped.into_iter().take(NOTES_LISTED).collect(),
        missing: p.missing,
        total: r.grand_total,
    }))
}

/// `b` with the picked changes made, and what it came to before and after.
/// Refused when a pick isn't what the sheet would change now.
fn picked(b: &Budget, book: &Book, picks: &[Pick]) -> Result<(Budget, Totals), String> {
    let r = report(b)?;
    let p = plan(b, &r, book)?.ok_or_else(|| word("engine.update.since"))?;
    let by_id: HashMap<&str, &Change> = p.changes.iter().map(|c| (c.id.as_str(), c)).collect();
    for x in picks {
        let c = by_id.get(x.id.as_str());
        if !c.is_some_and(|c| c.before == x.before && c.after == x.after) {
            return Err(word("engine.update.since"));
        }
        if let Some(why) = c.and_then(|c| c.problem.clone()) {
            return Err(why);
        }
    }
    let ids: BTreeSet<&str> = picks.iter().map(|x| x.id.as_str()).collect();
    let changes: Vec<&Change> = p
        .changes
        .iter()
        .filter(|c| ids.contains(c.id.as_str()))
        .collect();
    let after = with(b, &changes)?;
    let totals = Totals {
        before: r.grand_total,
        after: report(&after)?.grand_total,
    };
    Ok((after, totals))
}

/// What `b` comes to now, and with the picked changes.
pub fn totals(b: &Budget, book: &Book, picks: &[Pick]) -> Result<Totals, String> {
    picked(b, book, picks).map(|(_, t)| t)
}

/// Makes the picked changes, all or none, as one undo step. With none
/// picked, nothing changes.
pub fn apply(s: &mut Session, book: &Book, picks: &[Pick]) -> Result<String, String> {
    if picks.is_empty() {
        return Ok(word("engine.update.nothing"));
    }
    s.edit(word("engine.undo.update_lines"), |b| {
        *b = picked(b, book, picks)?.0;
        Ok(())
    })?;
    Ok(msg("engine.update.done", &[("count", &picks.len())]))
}

#[cfg(test)]
mod tests;
