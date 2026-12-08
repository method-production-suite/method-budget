//! Line Check: a code in the .xlsx export's last column, worked out from a
//! line (or a global) as it was exported. When the sheet comes back
//! (method-session's `sheet_update`), a line of the budget that still gives
//! the same code is the line that was exported, unchanged since. Row IDs
//! alone can't say so: every budget numbers its rows from the start.
//!
//! Only the .xlsx carries it. CSV and tab-delimited files are read by
//! position in other programs, so their columns stay as they are.

use super::{csv, Cell, Sheet, Workbook, DETAIL};

/// The column's title.
pub const LINE_CHECK: &str = "Line Check";

/// The Detail columns the code covers: which line it is, and everything an
/// edited sheet can change.
const LINE_COLUMNS: [&str; 18] = [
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
];
const GLOBAL_COLUMNS: [&str; 3] = ["Name", "Formula", "Value"];

/// The code for each of `sheet`'s rows, when it is one that has codes
/// (Detail, Globals).
pub fn codes(sheet: &Sheet) -> Option<Vec<String>> {
    let titles: &[&str] = match sheet.name {
        DETAIL => &LINE_COLUMNS,
        "Globals" => &GLOBAL_COLUMNS,
        _ => return None,
    };
    let columns: Vec<usize> = titles
        .iter()
        .map(|t| sheet.columns.iter().position(|c| c == t))
        .collect::<Option<_>>()?;
    let kind = titles.iter().position(|t| *t == "Kind");
    let code = |row: &Vec<Cell>| {
        // An adjustment's Rate is the lines above it, not its own.
        let own_rate = kind.is_none_or(|k| row[columns[k]] == Cell::text("Line"));
        let mut h = Fnv::new();
        for (title, &c) in titles.iter().zip(&columns) {
            if *title != "Rate" || own_rate {
                h.field(&csv::raw_text(&row[c]));
            }
        }
        h.code()
    };
    Some(sheet.rows.iter().map(code).collect())
}

/// `wb` with the codes in: what the .xlsx export writes.
pub fn with_codes(wb: &Workbook) -> Workbook {
    let mut out = wb.clone();
    for s in &mut out.sheets {
        let Some(codes) = codes(s) else { continue };
        s.columns.push(LINE_CHECK.into());
        for (row, code) in s.rows.iter_mut().zip(codes) {
            row.push(Cell::Text(code));
        }
    }
    out
}

/// FNV-1a, 64 bits: it only tells an unchanged line from a changed one.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }

    /// One field, with its length, so `a`, `bc` isn't `ab`, `c`.
    fn field(&mut self, s: &str) {
        for b in (s.len() as u64).to_le_bytes() {
            self.byte(b);
        }
        for b in s.bytes() {
            self.byte(b);
        }
    }

    /// With a letter first, so no spreadsheet takes it for a number.
    fn code(&self) -> String {
        format!("L{:016x}", self.0)
    }
}
