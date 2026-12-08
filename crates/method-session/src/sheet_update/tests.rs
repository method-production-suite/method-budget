use super::*;
use method_format::export::{render, workbook_of, Format, Options};
use method_format::import::read_file;
use std::path::Path;

fn field_station() -> Budget {
    let text = include_str!("../../../../fixtures/field-station/field-station.mthd");
    method_format::from_str(text).unwrap()
}

/// `b` exported as `format`, and read back.
fn exported(b: &Budget, format: Format) -> Book {
    let wb = workbook_of(b).unwrap();
    let name = format!("Film.{}", format.extension());
    let files = render(&wb, format, Path::new(&name), Options::default()).unwrap();
    let f = files
        .iter()
        .find(|f| format != Format::Csv || f.path.ends_with("Film - Detail.csv"))
        .unwrap();
    read_file(&f.bytes, &f.path.to_string_lossy()).unwrap()
}

fn xlsx(b: &Budget) -> Book {
    exported(b, Format::Xlsx)
}

fn table<'a>(book: &'a mut Book, name: &str) -> &'a mut Table {
    book.tables
        .iter_mut()
        .find(|t| t.name.ends_with(name))
        .unwrap()
}

fn col(t: &Table, title: &str) -> usize {
    t.rows[0].iter().position(|v| v.text() == title).unwrap()
}

fn put(t: &mut Table, r: usize, title: &str, v: Value) {
    let c = col(t, title);
    if t.rows[r].len() <= c {
        t.rows[r].resize(c + 1, Value::Empty);
    }
    t.rows[r][c] = v;
}

fn num(s: &str) -> Value {
    Value::Number(s.into())
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

/// The Detail row of the line with `id`.
fn row_of(t: &Table, id: RowId) -> usize {
    let c = col(t, "Row ID");
    (1..t.rows.len())
        .find(|&r| t.cell(r, c).text() == id.to_string())
        .unwrap()
}

fn set(book: &mut Book, id: RowId, title: &str, v: Value) {
    let t = table(book, "Detail");
    let r = row_of(t, id);
    put(t, r, title, v);
}

fn pick(c: &Change) -> Pick {
    Pick {
        id: c.id.clone(),
        before: c.before.clone(),
        after: c.after.clone(),
    }
}

/// With no warning: what Tick All Without Warnings ticks.
fn clear(c: &Change) -> bool {
    c.problem.is_none() && c.why.is_empty()
}

fn all_clear(r: &Review) -> Vec<Pick> {
    r.changes.iter().filter(|c| clear(c)).map(pick).collect()
}

fn plain(f: &method_core::Formula) -> bool {
    f.0.parse::<Dec>().is_ok()
}

/// A line whose Amount and Rate are plain numbers, and counts.
fn plain_line(b: &Budget) -> Detail {
    edit::details(b)
        .find(|d| d.kind == method_core::RowKind::Line && plain(&d.amount) && plain(&d.rate))
        .unwrap()
        .clone()
}

fn formula_line(b: &Budget) -> Detail {
    edit::details(b)
        .find(|d| d.amount.0.contains("SHOOT"))
        .unwrap()
        .clone()
}

fn detail(b: &Budget, id: RowId) -> Detail {
    edit::details(b).find(|d| d.id == id).unwrap().clone()
}

fn session() -> Session {
    Session::with_budget(field_station(), None)
}

fn the_review(b: &Budget, book: &Book) -> Review {
    review(b, book).unwrap().expect("an export of this budget")
}

#[test]
fn an_untouched_export_changes_nothing() {
    let b = field_station();
    for f in [Format::Xlsx, Format::Csv, Format::Tsv] {
        let r = the_review(&b, &exported(&b, f));
        assert!(r.changes.is_empty(), "{f:?}: {:?}", r.changes);
        assert_eq!(
            (r.skipped_count, r.missing),
            (0, 0),
            "{f:?}: {:?}",
            r.skipped
        );
        assert_eq!(r.rows, edit::details(&b).count());
        assert_eq!((r.checked, r.foreign), (f == Format::Xlsx, false));
    }
}

/// A spreadsheet program keeps numbers as 15-digit floats, and may sort the
/// rows and leave columns out.
#[test]
fn saving_it_again_changes_nothing() {
    let mut b = field_station();
    let id = plain_line(&b).id;
    edit::set_detail_field(&mut b, id, Field::Rate, "1234567.123456789").unwrap();
    edit::set_detail_field(&mut b, id, Field::X, "0.1").unwrap();
    let mut book = xlsx(&b);
    for t in &mut book.tables {
        for v in t.rows.iter_mut().flatten() {
            if let Value::Number(s) = v {
                let fifteen = format!("{:.14e}", s.parse::<f64>().unwrap());
                *s = fifteen.parse::<f64>().unwrap().to_string();
            }
        }
    }
    let t = table(&mut book, "Detail");
    t.rows[1..].reverse();
    let gone = col(t, "Amount Formula");
    for r in &mut t.rows {
        if r.len() > gone {
            r.remove(gone);
        }
    }
    let r = the_review(&b, &book);
    assert!(r.changes.is_empty(), "{:?}", r.changes);
    assert_eq!(r.skipped_count, 0, "{:?}", r.skipped);
}

#[test]
fn an_edited_rate_is_applied_to_its_own_line_alone() {
    let mut s = session();
    let before = s.budget().clone();
    let d = plain_line(&before);
    let mut book = xlsx(&before);
    set(&mut book, d.id, "Rate", num("987.65"));
    let r = the_review(&before, &book);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    let c = &r.changes[0];
    assert_eq!((c.field, clear(c)), ("rate", true));
    assert_eq!(
        (c.before.as_str(), c.after.as_str()),
        (d.rate.0.as_str(), "987.65")
    );
    assert_eq!(s.budget(), &before, "the review changes nothing");

    let totals = totals(&before, &book, &all_clear(&r)).unwrap();
    assert_eq!(totals.before, r.total);
    assert_eq!(totals.after - totals.before, c.effect.unwrap());
    assert_eq!(
        apply(&mut s, &book, &all_clear(&r)).unwrap(),
        "Updated 1 cell from the spreadsheet."
    );
    let mut want = before.clone();
    edit::set_detail_field(&mut want, d.id, Field::Rate, "987.65").unwrap();
    assert_eq!(s.budget(), &want);
    assert_eq!(report(s.budget()).unwrap().grand_total, totals.after);
    // The same sheet again: nothing doubled, and a warning. (Its Rate
    // Formula column still says the old rate, so that is shown.)
    let again = the_review(s.budget(), &book);
    assert_eq!(again.changes.len(), 1);
    assert!(all_clear(&again).is_empty());
    assert!(s.undo());
    assert_eq!(s.budget(), &before);
    assert!(!s.can_undo());
}

/// Every number of every line, one at a time: the change is seen, and makes
/// that change and no other.
#[test]
fn no_number_is_lost_or_lands_on_another_line() {
    let b = field_station();
    let r = report(&b).unwrap();
    let clean = xlsx(&b);
    let mut tried = 0;
    for d in edit::details(&b).filter(|d| d.kind == method_core::RowKind::Line) {
        for (title, key, field, held) in [
            ("Amount", "amount", Field::Amount, &d.amount),
            ("X", "x", Field::X, &d.x),
            ("Rate", "rate", Field::Rate, &d.rate),
            ("4X", "x4", Field::X4, &d.x4),
        ] {
            let mut book = clean.clone();
            set(&mut book, d.id, title, num("7654.321"));
            let p = plan(&b, &r, &book).unwrap().unwrap();
            assert_eq!(p.changes.len(), 1, "{} {title}: {:?}", d.id, p.changes);
            let c = &p.changes[0];
            assert_eq!(c.id, format!("{}.{key}", d.id));
            assert_eq!(c.problem, None);
            // A formula is never replaced unwarned.
            assert_eq!(clear(c), held.0.is_empty() || plain(held), "{held:?}");
            let mut want = b.clone();
            let mut rows = edit::rows_by_id(&mut want, &BTreeSet::from([d.id]));
            edit::apply_field(rows.get_mut(&d.id).unwrap(), field, "7654.321").unwrap();
            assert_eq!(with(&b, &[c]).unwrap(), want);
            tried += 1;
        }
    }
    assert!(tried > 400, "{tried}");
}

#[test]
fn unticked_means_unchanged() {
    let mut s = session();
    let before = s.budget().clone();
    let d = plain_line(&before);
    let mut book = xlsx(&before);
    set(&mut book, d.id, "Rate", num("1"));
    set(&mut book, d.id, "Amount", num("2"));
    assert_eq!(
        apply(&mut s, &book, &[]).unwrap(),
        "Nothing was ticked, so nothing changed."
    );
    assert_eq!(s.budget(), &before);
    assert!(!s.can_undo() && !s.is_dirty());
    let r = the_review(&before, &book);
    let rate = r.changes.iter().find(|c| c.field == "rate").unwrap();
    apply(&mut s, &book, &[pick(rate)]).unwrap();
    let now = detail(s.budget(), d.id);
    assert_eq!((now.rate.0.as_str(), &now.amount), ("1", &d.amount));
}

#[test]
fn a_line_changed_here_since_the_export_is_warned_of() {
    let b = field_station();
    let d = plain_line(&b);
    let mut book = xlsx(&b);
    let mut now = b.clone();
    // Changed here, and not on the sheet: the older figure isn't put back.
    edit::set_detail_field(&mut now, d.id, Field::Rate, "4321").unwrap();
    let r = the_review(&now, &book);
    assert_eq!(r.changes.len(), 1);
    assert_eq!(r.changes[0].why, [Why::ChangedHere]);
    assert!(!clear(&r.changes[0]));
    // An edit to another of its cells is in doubt too.
    set(&mut book, d.id, "Description", text("Renamed"));
    let r = the_review(&now, &book);
    assert_eq!(r.changes.len(), 2);
    assert!(all_clear(&r).is_empty());
}

#[test]
fn a_csv_or_an_older_export_says_it_is_unchecked() {
    let b = field_station();
    let d = plain_line(&b);
    let mut old = xlsx(&b);
    let t = table(&mut old, "Detail");
    let c = col(t, linecheck::LINE_CHECK);
    for r in &mut t.rows {
        r.truncate(c);
    }
    let files = [exported(&b, Format::Csv), exported(&b, Format::Tsv), old];
    for mut book in files {
        let t = &mut book.tables;
        let t = t.iter_mut().find(|t| Columns::find(t, "Row ID").is_some());
        let t = t.unwrap();
        let r = row_of(t, d.id);
        put(t, r, "Rate", text("$1,234.50"));
        let r = the_review(&b, &book);
        assert!(!r.checked);
        assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
        let c = &r.changes[0];
        assert_eq!((c.after.as_str(), clear(c)), ("1234.5", true));
        let mut s = Session::with_budget(b.clone(), None);
        apply(&mut s, &book, &[pick(c)]).unwrap();
        assert_eq!(detail(s.budget(), d.id).rate.0, "1234.5");
    }
}

#[test]
fn a_budget_changed_during_the_review_is_left_alone() {
    let mut s = session();
    let d = plain_line(s.budget());
    let mut book = xlsx(s.budget());
    set(&mut book, d.id, "Rate", num("55"));
    set(&mut book, d.id, "Amount", num("66"));
    let picks = all_clear(&the_review(s.budget(), &book));
    assert_eq!(picks.len(), 2);
    s.set_detail_field(d.id, "rate", "777").unwrap();
    let before = s.budget().clone();
    let e = apply(&mut s, &book, &picks).unwrap_err();
    assert!(e.contains("changed since the review"), "{e}");
    assert_eq!(s.budget(), &before, "all or none");
    // And a pick nobody was shown.
    let mut made_up = pick(&the_review(&before, &book).changes[0]);
    made_up.after = "1000000".into();
    assert!(apply(&mut s, &book, &[made_up]).is_err());
    assert_eq!(s.budget(), &before);
}

#[test]
fn formulas() {
    let b = field_station();
    let d = formula_line(&b);
    let one = |edits: &[(&str, Value)]| -> Change {
        let mut book = xlsx(&b);
        for (title, v) in edits {
            set(&mut book, d.id, title, v.clone());
        }
        let r = the_review(&b, &book);
        assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
        r.changes[0].clone()
    };
    // The value typed over.
    let c = one(&[("Amount", num("14"))]);
    assert_eq!((c.before, c.after), (d.amount.0.clone(), "14".into()));
    assert_eq!(c.why, [Why::ReplacesFormula]);
    // The formula edited.
    let c = one(&[("Amount Formula", text("=SHOOT_DAYS * 3"))]);
    assert_eq!((c.after.as_str(), clear(&c)), ("SHOOT_DAYS * 3", false));
    // Both, and they agree; both, and they don't.
    let both = |v| one(&[("Amount Formula", text("2 + 3")), ("Amount", num(v))]);
    assert_eq!(both("5").why, [Why::ReplacesFormula]);
    let c = both("6");
    assert!(!clear(&c) && c.problem.unwrap().contains("don't agree"));
    // A formula this budget can't work out, and what isn't a number.
    for (title, v) in [
        ("Amount Formula", "NO_SUCH_GLOBAL * 2"),
        ("Amount Formula", "2-Oct"),
        ("Amount", "lots"),
        ("Amount", "#REF!"),
    ] {
        let c = one(&[(title, text(v))]);
        assert!(!clear(&c) && c.problem.is_some(), "{v}");
        let mut book = xlsx(&b);
        set(&mut book, d.id, title, text(v));
        let mut s = Session::with_budget(b.clone(), None);
        assert!(apply(&mut s, &book, &[pick(&c)]).is_err(), "{v}");
        assert_eq!(s.budget(), &b);
    }
    // The formula cleared, its value left: nothing was asked for.
    let mut book = xlsx(&b);
    set(&mut book, d.id, "Amount Formula", Value::Empty);
    assert!(the_review(&b, &book).changes.is_empty());
    // A blank (or a formula the spreadsheet never worked out).
    let c = one(&[("Amount", Value::Empty)]);
    assert_eq!((clear(&c), c.why), (false, vec![Why::Emptied]));
}

#[test]
fn names_and_text() {
    let b = field_station();
    let d = plain_line(&b);
    let one = |title, v: &str| {
        let mut book = xlsx(&b);
        set(&mut book, d.id, title, text(v));
        let r = the_review(&b, &book);
        assert_eq!(r.changes.len(), 1, "{title}: {:?}", r.changes);
        r.changes[0].clone()
    };
    assert!(clear(&one("Description", "A new name")));
    for title in [
        "Unit", "X Unit", "Currency", "Fringes", "Groups", "Set", "Location",
    ] {
        let c = one(title, "Zzyzx");
        assert!(!clear(&c) && c.problem.is_some(), "{title}");
    }
    assert!(one("Description", "#REF!").problem.is_some());
    let fringe = b.fringes.keys().find(|f| !d.fringes.contains(*f)).unwrap();
    let c = one("Fringes", &fringe.to_lowercase());
    assert_eq!((&c.after, clear(&c)), (fringe, true));
    // The base currency is no currency.
    let mut book = xlsx(&b);
    set(&mut book, d.id, "Currency", text(&b.base_currency));
    assert!(the_review(&b, &book).changes.is_empty());
}

#[test]
fn rows_that_match_no_one_line_are_listed_and_not_read() {
    let mut s = session();
    let b = s.budget().clone();
    let ids: Vec<RowId> = edit::details(&b).map(|d| d.id).collect();
    let mut book = xlsx(&b);
    let t = table(&mut book, "Detail");
    let id = col(t, "Row ID");
    // Copied (and the copy edited), new, not here, left out.
    let mut copy = t.rows[1].clone();
    let rate = col(t, "Rate");
    copy[rate] = num("99999");
    t.rows.push(copy);
    let mut new = t.rows[2].clone();
    new[id] = Value::Empty;
    t.rows.push(new);
    let mut other = t.rows[2].clone();
    other[id] = num("4000000000");
    t.rows.push(other);
    let last = *ids.last().unwrap();
    let gone = row_of(t, last);
    t.rows.remove(gone);
    let r = the_review(&b, &book);
    assert!(r.changes.is_empty(), "{:?}", r.changes);
    let skips: Vec<Skip> = r.skipped.iter().map(|s| s.skip).collect();
    assert_eq!(skips, [Skip::Twice, Skip::Twice, Skip::New, Skip::Unknown]);
    assert_eq!(r.missing, 1);
    apply(&mut s, &book, &all_clear(&r)).unwrap();
    assert_eq!(s.budget(), &b);
}

#[test]
fn edits_to_what_isnt_read_are_listed() {
    let b = field_station();
    let d = plain_line(&b);
    for (title, v, skip) in [
        ("Total", num("123456"), Skip::Total),
        ("Fringe Total", num("5"), Skip::Total),
        ("Account", text("99-99"), Skip::Account),
        ("Kind", text("Subtotal"), Skip::Kind),
        ("Note", text("Call them back"), Skip::Note),
        ("Fringe Range", num("7"), Skip::FringeRange),
    ] {
        let mut book = xlsx(&b);
        set(&mut book, d.id, title, v);
        let r = the_review(&b, &book);
        assert!(r.changes.is_empty(), "{title}");
        assert_eq!(r.skipped.len(), 1, "{title}");
        assert_eq!(r.skipped[0].skip, skip);
    }
}

#[test]
fn globals_come_back_too() {
    let mut s = session();
    let b = s.budget().clone();
    let (name, held) = b.globals.iter().find(|(_, f)| plain(f)).unwrap();
    let edit_global = |book: &mut Book, title, v| {
        let t = table(book, "Globals");
        let c = col(t, "Name");
        let r = (1..t.rows.len()).find(|&r| t.cell(r, c).text() == name);
        put(t, r.unwrap(), title, v);
    };
    let mut book = xlsx(&b);
    edit_global(&mut book, "Value", num("41"));
    let r = the_review(&b, &book);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    let c = &r.changes[0];
    assert_eq!(c.id, format!("global.{name}"));
    assert_eq!(
        (&c.before, c.after.as_str(), clear(c)),
        (&held.0, "41", true)
    );
    let mut want = b.clone();
    edit::set_global(&mut want, name, "41").unwrap();
    apply(&mut s, &book, &all_clear(&r)).unwrap();
    assert_eq!(s.budget(), &want);
    // Changed here since: a warning. Blank: refused.
    let mut now = b.clone();
    edit::set_global(&mut now, name, "40").unwrap();
    let r = the_review(&now, &book);
    let c = r.changes.iter().find(|c| c.field == "global").unwrap();
    assert!(!clear(c) && c.why.contains(&Why::ChangedHere));
    edit_global(&mut book, "Value", Value::Empty);
    assert!(the_review(&b, &book).changes[0].problem.is_some());
}

/// Every budget numbers its rows from the start.
#[test]
fn another_budgets_sheet_is_known() {
    let b = field_station();
    let mut other = b.clone();
    for (i, d) in other
        .categories_mut()
        .flat_map(|c| &mut c.accounts)
        .flat_map(|a| &mut a.details)
        .enumerate()
    {
        if d.kind == method_core::RowKind::Line && i % 4 != 0 {
            d.description = format!("Another film's line {i}");
            d.rate = method_core::Formula("12".into());
        }
    }
    let mut book = xlsx(&other);
    let d = plain_line(&b);
    set(&mut book, d.id, "Rate", num("3"));
    let r = the_review(&b, &book);
    assert!(r.foreign);
    assert!(!r.changes.is_empty());
    // Nothing in common, or not an export at all: imported as any sheet.
    let starter = method_core::starter::budget();
    assert!(review(&starter, &xlsx(&b)).unwrap().is_none());
    let book = read_file(b"Account,Description,Rate\n10-01,Coffee,5\n", "x.csv").unwrap();
    assert!(review(&b, &book).unwrap().is_none());
}

#[test]
fn a_sheet_cut_short_is_refused() {
    let b = field_station();
    let mut book = xlsx(&b);
    table(&mut book, "Detail").truncated = true;
    assert!(review(&b, &book).unwrap_err().contains("too large"));
}

// ---------------------------------------------------------------------------
// Sheets that would change the wrong thing, or lose an edit

/// Every column but these takes the cells of the row `from(r)` gives.
fn rearranged(b: &Budget, but: &[&str], from: &dyn Fn(usize, usize) -> usize) -> Book {
    let mut book = xlsx(b);
    let t = table(&mut book, "Detail");
    let old = t.clone();
    let n = t.rows.len() - 1;
    for title in old.rows[0].iter().map(|v| v.text().to_string()) {
        if !but.contains(&title.as_str()) {
            for r in 0..n {
                let v = old.cell(from(r, n) + 1, col(&old, &title)).clone();
                put(t, r + 1, &title, v);
            }
        }
    }
    book
}

fn said(r: &Review) -> serde_json::Value {
    serde_json::to_value(r).unwrap()
}

const IDS: [&str; 2] = ["Row ID", linecheck::LINE_CHECK];

#[test]
fn a_sheet_sorted_without_its_row_ids_says_so() {
    let b = field_station();
    assert!(!the_review(&b, &xlsx(&b)).misplaced);
    let r = the_review(&b, &rearranged(&b, &IDS, &|r, n| n - 1 - r));
    assert!(r.misplaced && r.changes.len() > 100);
    let warned = |c: &&Change| c.why.contains(&Why::OtherLine);
    assert!(r.changes.iter().filter(warned).count() > 100);
}

#[test]
fn a_row_in_another_account_is_in_doubt_and_the_rest_arent() {
    let b = field_station();
    let d = plain_line(&b);
    let other = edit::details(&b)
        .filter(|x| x.kind == method_core::RowKind::Line && plain(&x.rate) && x.id != d.id)
        .last()
        .unwrap()
        .id;
    for (title, v) in [("Account", "99-99"), ("Kind", "Subtotal")] {
        let mut book = xlsx(&b);
        set(&mut book, d.id, title, text(v));
        set(&mut book, d.id, "Description", text("Quite new"));
        set(&mut book, other, "Rate", num("77"));
        let r = the_review(&b, &book);
        let t = all_clear(&r);
        assert_eq!(t.len(), 1, "{title}: {:?}", r.changes);
        assert_eq!(t[0].id, format!("{other}.rate"));
    }
}

/// An .xlsx with X of line `id` a date (or a time), as a spreadsheet program
/// saves 1/2 typed there.
fn dated(b: &Budget, id: RowId, title: &str, value: &str, format: &str) -> Book {
    use method_format::export::zip::{read_entries, ZipWriter};
    let wb = workbook_of(b).unwrap();
    let bytes =
        &render(&wb, Format::Xlsx, Path::new("F.xlsx"), Options::default()).unwrap()[0].bytes;
    let t = table(&mut read_file(bytes, "F.xlsx").unwrap(), "Detail").clone();
    let name = method_format::export::xlsx::column_name(col(&t, title));
    let n = row_of(&t, id) + 1;
    let at = format!("{name}{n}");
    let mut zip = ZipWriter::new();
    for e in read_entries(bytes).unwrap() {
        let (path, mut x) = (e.name, String::from_utf8(e.data).unwrap());
        if path == "xl/styles.xml" {
            let (id, custom) = match format.parse::<u32>() {
                Ok(id) => (id, String::new()),
                Err(_) => (
                    200,
                    format!("<numFmt numFmtId=\"200\" formatCode=\"{format}\"/>"),
                ),
            };
            if !custom.is_empty() {
                x = x.replacen("<numFmt ", &format!("{custom}<numFmt "), 1);
            }
            x = x.replace(
                "</cellXfs>",
                &format!("<xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>"),
            );
            assert!(custom.is_empty() || x.contains(&custom));
        }
        if path == "xl/worksheets/sheet3.xml" {
            let cell = format!("<c r=\"{at}\" s=\"3\"><v>{value}</v></c>");
            match x.find(&format!("<c r=\"{at}\"")) {
                Some(i) => {
                    let end = i + x[i..].find("</c>").unwrap() + 4;
                    x.replace_range(i..end, &cell);
                }
                // An empty cell: before the next one the row has.
                None => {
                    let row = x.find(&format!("<row r=\"{n}\">")).unwrap();
                    let c = col(&t, title);
                    let i = (c + 1..)
                        .find_map(|c| {
                            let next = method_format::export::xlsx::column_name(c);
                            x[row..].find(&format!("<c r=\"{next}{n}\""))
                        })
                        .unwrap();
                    x.insert_str(row + i, &cell);
                }
            }
        }
        zip.add(&path, x.as_bytes()).unwrap();
    }
    read_file(&zip.finish().unwrap(), "F.xlsx").unwrap()
}

#[test]
fn a_date_is_never_taken_for_a_number() {
    let b = field_station();
    let d = plain_line(&b);
    for (title, value, format) in [
        ("X", "46024", "14"),
        ("X", "46024", "m/d"),
        ("Rate", "46024", "[$-409]d\\-mmm;@"),
        ("Amount Formula", "46024", "16"),
        ("Amount", "0.0625", "20"),
        ("Amount", "1.5", "[h]:mm"),
        ("Description", "46024", "14"),
    ] {
        let r = the_review(&b, &dated(&b, d.id, title, value, format));
        assert_eq!(r.changes.len(), 1, "{title} {format}: {:?}", r.changes);
        let c = &r.changes[0];
        assert!(
            !clear(c) && c.problem.as_ref().is_some_and(|p| p.contains("date")),
            "{title} {format}: {c:?}"
        );
        let book = dated(&b, d.id, title, value, format);
        assert!(apply(&mut session(), &book, &[pick(c)]).is_err());
    }
    // A number shown some other way is a number.
    for format in [
        "1",
        "9",
        "44",
        "0.00\\ &quot;days&quot;",
        "[Red]#,##0.00",
        "0.00E+00",
    ] {
        let r = the_review(&b, &dated(&b, d.id, "X", "3", format));
        assert!(clear(&r.changes[0]), "{format}: {:?}", r.changes);
    }
}

/// A CSV has no styles: a date is its text, in some place's order.
#[test]
fn a_date_in_a_csv_is_never_taken_for_a_number() {
    let b = field_station();
    let d = plain_line(&b);
    let dates = [
        "1/2/2026",
        "1/2/26",
        "2026-01-02",
        "2-Jan",
        "Jan-26",
        "1.2.2026",
        "02.01.26",
        "02.01",
        "1:30",
    ];
    for semicolons in [false, true] {
        for title in ["X", "Rate", "Amount Formula"] {
            for v in dates {
                if v == "02.01" && !semicolons {
                    continue; // 2.01, anywhere a comma separates
                }
                let mut book = exported(&b, Format::Csv);
                let t = &mut book.tables[0];
                t.decimal_comma = semicolons;
                let r = row_of(t, d.id);
                put(t, r, title, text(v));
                let r = the_review(&b, &book);
                let c = r
                    .changes
                    .iter()
                    .find(|c| c.id.starts_with(&format!("{}.", d.id)));
                let c = c.unwrap_or_else(|| panic!("{title} {v}: nothing said"));
                assert!(c.problem.is_some(), "{title} {v} {semicolons}: {c:?}");
            }
        }
    }
}

#[test]
fn a_change_to_a_formula_is_warned_of() {
    let b = field_station();
    let d = formula_line(&b);
    for edits in [
        vec![("Amount Formula", num("14"))],
        vec![("Amount Formula", text("14"))],
        vec![("Amount Formula", text("7 * 2"))],
        vec![("Amount Formula", num("14")), ("Amount", num("14"))],
    ] {
        let mut book = xlsx(&b);
        for (title, v) in &edits {
            set(&mut book, d.id, title, v.clone());
        }
        let r = the_review(&b, &book);
        assert_eq!(r.changes.len(), 1);
        assert!(!clear(&r.changes[0]), "{edits:?}");
        assert_eq!(r.changes[0].why, [Why::ReplacesFormula], "{edits:?}");
    }
    let mut b = b.clone();
    edit::set_global(&mut b, "ZZ_TEST", "SHOOT_DAYS * 2").unwrap();
    for (title, v) in [("Formula", num("9")), ("Value", num("9"))] {
        let mut book = xlsx(&b);
        let t = table(&mut book, "Globals");
        let r = (1..t.rows.len()).find(|&r| t.cell(r, 0).text() == "ZZ_TEST");
        put(t, r.unwrap(), title, v);
        let r = the_review(&b, &book);
        assert_eq!(r.changes.len(), 1);
        assert!(!clear(&r.changes[0]), "{title}");
    }
}

#[test]
fn columns_that_cant_be_read_are_listed() {
    let b = field_station();
    let d = plain_line(&b);
    let mut book = xlsx(&b);
    set(&mut book, d.id, "Rate", num("77"));
    let t = table(&mut book, "Detail");
    put(t, 0, "Rate", text("Rate (USD)"));
    let r = said(&the_review(&b, &book));
    assert_eq!(r["missing_columns"], serde_json::json!(["Rate"]));
    assert_eq!(r["extra_columns"], serde_json::json!(["Rate (USD)"]));

    let mut book = xlsx(&b);
    let t = table(&mut book, "Detail");
    t.rows[0].push(text("rate"));
    t.rows[0].push(Value::Empty);
    t.rows[0].push(Value::Empty);
    let wide = t.rows[0].len();
    t.rows[1].resize(wide, Value::Empty);
    *t.rows[1].last_mut().unwrap() = text("my new rate");
    let last = method_format::export::xlsx::column_name(t.rows[0].len() - 1);
    let r = said(&the_review(&b, &book));
    assert_eq!(r["repeated_columns"], serde_json::json!(["Rate"]));
    assert_eq!(r["extra_columns"], serde_json::json!([last]));

    // Even those it knows its own by.
    for title in ["Account", "Description", "Kind"] {
        let mut book = xlsx(&b);
        put(table(&mut book, "Detail"), 0, title, text("Renamed"));
        let r = said(&the_review(&b, &book));
        assert_eq!(r["missing_columns"], serde_json::json!([title]));
    }
    let mut book = xlsx(&b);
    put(table(&mut book, "Globals"), 0, "Value", text("Renamed"));
    let r = said(&the_review(&b, &book));
    assert_eq!(r["missing_columns"], serde_json::json!(["Globals: Value"]));
    let r = said(&the_review(&b, &xlsx(&b)));
    for k in [
        "missing_columns",
        "repeated_columns",
        "extra_columns",
        "other_sheets",
    ] {
        assert_eq!(r[k], serde_json::json!([]), "{k}");
    }
    // Two Row ID columns: which is which?
    let mut book = xlsx(&b);
    table(&mut book, "Detail").rows[0].push(text("row id"));
    assert!(review(&b, &book).unwrap_err().contains("Row ID"));
}

#[test]
fn which_sheet_was_read_is_said() {
    let b = field_station();
    let d = plain_line(&b);
    let mut book = xlsx(&b);
    let mut copy = table(&mut book, "Detail").clone();
    copy.name = "Copy".into();
    book.tables.insert(0, copy);
    set(&mut book, d.id, "Rate", num("77"));
    // `set` edits the sheet called Detail, which is the one read.
    let r = the_review(&b, &book);
    assert_eq!(r.changes.len(), 1);
    let r = said(&r);
    assert_eq!(r["sheet"], "Detail");
    assert_eq!(r["other_sheets"], serde_json::json!(["Copy"]));
    // Globals under another name, and none.
    let mut book = xlsx(&b);
    table(&mut book, "Globals").name = "Variables".into();
    assert_eq!(said(&the_review(&b, &book))["globals_sheet"], "Variables");
    book.tables.retain(|t| t.name != "Variables");
    assert!(said(&the_review(&b, &book))["globals_sheet"].is_null());
}

#[test]
fn what_else_isnt_read_is_listed() {
    let b = field_station();
    let d = formula_line(&b);
    for (title, v, skip) in [
        ("Amount Formula", Value::Empty, "formula_cleared"),
        ("Included", text("No"), "included"),
        ("Account Name", text("Renamed"), "account"),
        ("Category", text("99"), "account"),
    ] {
        let mut book = xlsx(&b);
        set(&mut book, d.id, title, v);
        let r = the_review(&b, &book);
        assert!(r.changes.is_empty(), "{title}");
        assert_eq!(said(&r)["skipped"][0]["skip"], skip, "{title}");
    }
    let mut b = b.clone();
    edit::set_global(&mut b, "ZZ_TEST", "SHOOT_DAYS * 2").unwrap();
    let mut book = xlsx(&b);
    let t = table(&mut book, "Globals");
    let r = (1..t.rows.len()).find(|&r| t.cell(r, 0).text() == "ZZ_TEST");
    put(t, r.unwrap(), "Formula", Value::Empty);
    let r = said(&the_review(&b, &book));
    assert_eq!(r["skipped"][0]["skip"], "formula_cleared");
}

/// Account 10-01 in a CSV becomes 1-Oct in a spreadsheet program. The lines
/// are still found (else the sheet would be offered as new lines), and it
/// isn't called a sort.
#[test]
fn accounts_turned_into_dates_in_a_csv_still_find_their_lines() {
    let b = field_station();
    let d = plain_line(&b);
    let mut book = exported(&b, Format::Csv);
    let t = &mut book.tables[0];
    for r in 1..t.rows.len() {
        put(t, r, "Account", text("1-Oct"));
    }
    let r = row_of(t, d.id);
    put(t, r, "Rate", text("77"));
    let r = the_review(&b, &book);
    assert!(!r.foreign);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    assert!(!clear(&r.changes[0]));
}

// ---------------------------------------------------------------------------
// Sorted within an account, and edits that only look like it

/// An account of plain lines whose descriptions, rates and Xs all differ.
fn with_plain_account() -> (Budget, Vec<RowId>) {
    let mut b = field_station();
    let a = b
        .categories_mut()
        .flat_map(|c| &mut c.accounts)
        .find(|a| {
            a.details.len() >= 5
                && a.details
                    .iter()
                    .all(|d| d.kind == method_core::RowKind::Line)
        })
        .unwrap();
    for (i, d) in a.details.iter_mut().enumerate() {
        d.amount = method_core::Formula("2".into());
        d.x = method_core::Formula(format!("{}", i + 1));
        d.rate = method_core::Formula(format!("{}", (i + 1) * 100));
    }
    let ids = a.details.iter().map(|d| d.id).collect();
    (b, ids)
}

/// The sheet of `b` with `titles` of the rows of `ids` in the order `to`
/// gives.
fn resorted(b: &Budget, ids: &[RowId], titles: &[&str], to: &dyn Fn(usize) -> usize) -> Book {
    let mut book = xlsx(b);
    let t = table(&mut book, "Detail").clone();
    for (n, id) in ids.iter().enumerate() {
        let from = row_of(&t, ids[to(n)]);
        for title in titles {
            set(&mut book, *id, title, t.cell(from, col(&t, title)).clone());
        }
    }
    book
}

fn is_warned(c: &Change) -> bool {
    c.why.contains(&Why::Reshuffled)
}

const FIGURES: [&str; 4] = ["X", "X Unit", "Rate Formula", "Rate"];

#[test]
fn an_account_sorted_without_its_row_ids_is_warned_of() {
    let (b, ids) = with_plain_account();
    let n = ids.len();
    let all = ["Description", "X", "Rate Formula", "Rate"];
    for titles in [
        &all[..],
        &FIGURES,
        &["Rate Formula", "Rate"],
        &["Rate"],
        &["Description"],
    ] {
        let orders: [&dyn Fn(usize) -> usize; 2] = [&|i| n - 1 - i, &|i| (i + 1) % n];
        for to in orders {
            let r = the_review(&b, &resorted(&b, &ids, titles, to));
            assert!(r.reshuffled && r.changes.len() >= 4, "{titles:?}");
            assert!(
                r.changes.iter().all(is_warned),
                "{titles:?}: {:?}",
                r.changes
            );
            assert!(all_clear(&r).is_empty());
        }
    }
    // Two rows changed places.
    let swap = |i: usize| [1, 0].get(i).copied().unwrap_or(i);
    let r = the_review(&b, &resorted(&b, &ids, &FIGURES, &swap));
    assert!(r.changes.len() >= 4 && r.changes.iter().all(is_warned));
    // The sample's own lines, formulas and all.
    let b = field_station();
    let a = b
        .categories()
        .flat_map(|c| &c.accounts)
        .find(|a| a.code == "24-03")
        .unwrap();
    let ids: Vec<RowId> = a.details.iter().map(|d| d.id).collect();
    let block = [
        "Description",
        "Amount Formula",
        "Amount",
        "Unit",
        "X",
        "X Unit",
        "Rate Formula",
        "Rate",
    ];
    let r = the_review(&b, &resorted(&b, &ids, &block, &|i| ids.len() - 1 - i));
    assert!(
        r.changes.len() > 20 && all_clear(&r).is_empty(),
        "{:?}",
        all_clear(&r)
    );
}

/// A sort with real edits among it: the sorted rows are warned of, and an
/// edit elsewhere isn't.
#[test]
fn edits_beside_a_sort_dont_hide_it_and_arent_warned_of() {
    let (b, ids) = with_plain_account();
    let n = ids.len();
    let mut book = resorted(
        &b,
        &ids,
        &["Description", "X", "Rate Formula", "Rate"],
        &|i| n - 1 - i,
    );
    set(&mut book, ids[0], "Location", Value::Empty);
    set(&mut book, ids[0], "Rate", num("77777"));
    set(&mut book, ids[0], "Rate Formula", num("77777"));
    let far = edit::details(&b)
        .filter(|d| d.kind == method_core::RowKind::Line && plain(&d.rate) && !ids.contains(&d.id))
        .last()
        .unwrap()
        .id;
    set(&mut book, far, "Rate", num("88888"));
    let r = the_review(&b, &book);
    for c in &r.changes {
        assert_eq!(is_warned(c), c.id != format!("{far}.rate"), "{c:?}");
    }
    assert_eq!(all_clear(&r).len(), 1);
}

/// One column of the whole sheet, sorted over its accounts.
#[test]
fn a_column_sorted_over_accounts_is_warned_of() {
    let mut b = field_station();
    let mut ids = Vec::new();
    for d in b
        .categories_mut()
        .flat_map(|c| &mut c.accounts)
        .flat_map(|a| &mut a.details)
        .filter(|d| d.kind == method_core::RowKind::Line)
    {
        d.rate = method_core::Formula(format!("{}", 1000 + d.id));
        ids.push(d.id);
    }
    let n = ids.len();
    let book = resorted(&b, &ids, &["Rate Formula", "Rate"], &|i| n - 1 - i);
    let r = the_review(&b, &book);
    assert!(r.changes.len() > 100 && r.changes.iter().all(is_warned));
}

#[test]
fn ordinary_edits_arent_taken_for_a_sort() {
    let (mut b, ids) = with_plain_account();
    let mut ones_and_twos = Vec::new();
    for a in b.categories_mut().flat_map(|c| &mut c.accounts) {
        let i = ones_and_twos.len();
        if let Some(d) = a
            .details
            .iter_mut()
            .find(|d| i < 4 && d.kind == method_core::RowKind::Line && !ids.contains(&d.id))
        {
            d.amount = method_core::Formula(["1", "1", "2", "2"][i].into());
            ones_and_twos.push(d.id);
        }
    }
    let b = b;
    let lines: Vec<Detail> = edit::details(&b)
        .filter(|d| d.kind == method_core::RowKind::Line && plain(&d.rate) && plain(&d.x))
        .cloned()
        .collect();
    let dec = |f: &method_core::Formula| f.0.parse::<Dec>().unwrap();
    type Edit<'a> = Box<dyn Fn(&mut Book) + 'a>;
    let each = |title: &'static str, v: &'static dyn Fn(&Detail) -> Value| -> Edit<'_> {
        let lines = &lines;
        Box::new(move |book| {
            for d in lines {
                set(book, d.id, title, v(d));
            }
        })
    };
    let edits: Vec<(&str, Edit<'_>)> = vec![
        ("one rate on every line", each("Rate", &|_| num("500"))),
        ("one X on every line", each("X", &|_| num("2"))),
        (
            "a description on every line",
            each("Description", &|_| text("Allowance")),
        ),
        (
            "every rate up 10%",
            each("Rate", &|d| {
                let up: Dec = "1.1".parse().unwrap();
                num(&d
                    .rate
                    .0
                    .parse::<Dec>()
                    .unwrap()
                    .checked_mul(up)
                    .unwrap()
                    .to_string())
            }),
        ),
        (
            "each rate to the next line's, up the ladder",
            Box::new(|book| {
                for id in &ids {
                    let up = dec(&detail(&b, *id).rate)
                        .checked_add(Dec::from_int(100))
                        .unwrap();
                    set(book, *id, "Rate", num(&up.to_string()));
                    set(book, *id, "X", num("3"));
                }
            }),
        ),
        (
            "one line's figures copied to the others",
            Box::new(|book| {
                let d = detail(&b, ids[0]);
                for id in &ids[1..] {
                    set(book, *id, "Rate", num(&d.rate.0));
                    set(book, *id, "X", num(&d.x.0));
                    set(book, *id, "Description", text(&d.description));
                }
            }),
        ),
        (
            "and that line changed too",
            Box::new(|book| {
                let d = detail(&b, ids[0]);
                set(book, ids[0], "Rate", num("9999"));
                set(book, ids[0], "X", num("99"));
                for id in &ids[1..] {
                    set(book, *id, "Rate", num(&d.rate.0));
                    set(book, *id, "X", num(&d.x.0));
                }
            }),
        ),
        (
            "two lines' rates swapped",
            Box::new(|book| {
                set(book, ids[0], "Rate", num(&detail(&b, ids[1]).rate.0));
                set(book, ids[1], "Rate", num(&detail(&b, ids[0]).rate.0));
            }),
        ),
        (
            "two lines' descriptions swapped",
            Box::new(|book| {
                set(
                    book,
                    ids[0],
                    "Description",
                    text(&detail(&b, ids[1]).description),
                );
                set(
                    book,
                    ids[1],
                    "Description",
                    text(&detail(&b, ids[0]).description),
                );
            }),
        ),
        (
            "Amounts of 1, 1, 2 and 2 turned round, in four accounts",
            Box::new(|book| {
                for (i, id) in ones_and_twos.iter().enumerate() {
                    let v = ["2", "2", "1", "1"][i];
                    set(book, *id, "Amount", num(v));
                    set(book, *id, "Amount Formula", num(v));
                }
            }),
        ),
        (
            "a unit changed on some and changed back on others",
            Box::new(|book| {
                for (i, id) in ids.iter().enumerate() {
                    set(book, *id, "Unit", text(["Week", "Day"][i % 2]));
                }
            }),
        ),
    ];
    for (what, make) in edits {
        let mut book = xlsx(&b);
        make(&mut book);
        let r = the_review(&b, &book);
        assert!(!r.changes.is_empty(), "{what}");
        assert!(!r.reshuffled, "{what}: {:?}", r.changes);
    }
}

/// `n` changed lines of one account, whose Rates (and Xs too, with `two`) are
/// each the line before's, the first's being `first`'s.
fn chain(n: usize, two: bool, first: usize) -> Vec<Changed<'static>> {
    let cell = |key: &str| CELLS.iter().position(|(k, _)| *k == key).unwrap();
    let (rate, x) = (cell("rate"), cell("x"));
    (0..n)
        .map(|i| {
            let from = if i == 0 { first } else { i - 1 };
            let mut was: [String; CELLS.len()] = Default::default();
            let mut will: [Option<String>; CELLS.len()] = Default::default();
            (was[rate], will[rate]) = (format!("{i}"), Some(format!("{from}")));
            if two {
                (was[x], will[x]) = (format!("{i}.5"), Some(format!("{from}.5")));
            }
            Changed {
                id: i as RowId + 1,
                account: "10-01",
                was,
                will,
            }
        })
        .collect()
}

/// A column shifted down a row is a chain as long as the sheet, with one line
/// to drop from each end at a time. Comparing every pair again for each would
/// take these hours: that they finish is the test.
#[test]
fn a_long_chain_comes_to_its_end() {
    for (n, two) in [(20_000, false), (1_000, true)] {
        assert!(reshuffled(&chain(n, two, usize::MAX)).is_empty(), "{n}");
        // The first takes the last's: a ring.
        assert_eq!(reshuffled(&chain(n, two, n - 1)).len(), n);
    }
}
