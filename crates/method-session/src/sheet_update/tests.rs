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

fn ticked(r: &Review) -> Vec<Pick> {
    r.changes.iter().filter(|c| c.ticked).map(pick).collect()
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
fn an_edited_rate_is_ticked_and_applied_to_its_own_line_alone() {
    let mut s = session();
    let before = s.budget().clone();
    let d = plain_line(&before);
    let mut book = xlsx(&before);
    set(&mut book, d.id, "Rate", num("987.65"));
    let r = the_review(&before, &book);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    let c = &r.changes[0];
    assert_eq!((c.field, c.ticked), ("rate", true));
    assert_eq!(
        (c.before.as_str(), c.after.as_str()),
        (d.rate.0.as_str(), "987.65")
    );
    assert_eq!(s.budget(), &before, "the review changes nothing");

    let totals = totals(&before, &book, &ticked(&r)).unwrap();
    assert_eq!(totals.before, r.total);
    assert_eq!(totals.after - totals.before, c.effect.unwrap());
    assert_eq!(
        apply(&mut s, &book, &ticked(&r)).unwrap(),
        "Updated 1 cell from the spreadsheet."
    );
    let mut want = before.clone();
    edit::set_detail_field(&mut want, d.id, Field::Rate, "987.65").unwrap();
    assert_eq!(s.budget(), &want);
    assert_eq!(report(s.budget()).unwrap().grand_total, totals.after);
    // The same sheet again: nothing doubled, and nothing ticked. (Its Rate
    // Formula column still says the old rate, so that is shown.)
    let again = the_review(s.budget(), &book);
    assert_eq!(again.changes.len(), 1);
    assert!(ticked(&again).is_empty());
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
            // A formula is never replaced unasked.
            assert_eq!(c.ticked, held.0.is_empty() || plain(held), "{held:?}");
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
fn a_line_changed_here_since_the_export_starts_unticked() {
    let b = field_station();
    let d = plain_line(&b);
    let mut book = xlsx(&b);
    let mut now = b.clone();
    // Changed here, and not on the sheet: the older figure isn't put back.
    edit::set_detail_field(&mut now, d.id, Field::Rate, "4321").unwrap();
    let r = the_review(&now, &book);
    assert_eq!(r.changes.len(), 1);
    assert_eq!(r.changes[0].why, [Why::ChangedHere]);
    assert!(!r.changes[0].ticked);
    // An edit to another of its cells is in doubt too.
    set(&mut book, d.id, "Description", text("Renamed"));
    let r = the_review(&now, &book);
    assert_eq!(r.changes.len(), 2);
    assert!(ticked(&r).is_empty());
}

#[test]
fn a_csv_or_an_older_export_starts_unticked() {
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
        assert_eq!((c.after.as_str(), c.ticked), ("1234.5", false));
        assert_eq!(c.why, [Why::Unchecked]);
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
    let picks = ticked(&the_review(s.budget(), &book));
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
    // The value typed over: the formula isn't replaced unasked.
    let c = one(&[("Amount", num("14"))]);
    assert_eq!((c.before, c.after), (d.amount.0.clone(), "14".into()));
    assert_eq!((c.ticked, c.why), (false, vec![Why::ReplacesFormula]));
    // The formula edited.
    let c = one(&[("Amount Formula", text("=SHOOT_DAYS * 3"))]);
    assert_eq!((c.after.as_str(), c.ticked), ("SHOOT_DAYS * 3", true));
    // Both, and they agree; both, and they don't.
    let both = |v| one(&[("Amount Formula", text("2 + 3")), ("Amount", num(v))]);
    assert!(both("5").ticked);
    let c = both("6");
    assert!(!c.ticked && c.problem.unwrap().contains("don't agree"));
    // A formula this budget can't work out, and what isn't a number.
    for (title, v) in [
        ("Amount Formula", "NO_SUCH_GLOBAL * 2"),
        ("Amount Formula", "2-Oct"),
        ("Amount", "lots"),
        ("Amount", "#REF!"),
    ] {
        let c = one(&[(title, text(v))]);
        assert!(!c.ticked && c.problem.is_some(), "{v}");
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
    assert_eq!((c.ticked, c.why), (false, vec![Why::Emptied]));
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
    assert!(one("Description", "A new name").ticked);
    for title in [
        "Unit", "X Unit", "Currency", "Fringes", "Groups", "Set", "Location",
    ] {
        let c = one(title, "Zzyzx");
        assert!(!c.ticked && c.problem.is_some(), "{title}");
    }
    assert!(one("Description", "#REF!").problem.is_some());
    let fringe = b.fringes.keys().find(|f| !d.fringes.contains(*f)).unwrap();
    let c = one("Fringes", &fringe.to_lowercase());
    assert_eq!((&c.after, c.ticked), (fringe, true));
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
    apply(&mut s, &book, &ticked(&r)).unwrap();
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
        (&c.before, c.after.as_str(), c.ticked),
        (&held.0, "41", true)
    );
    let mut want = b.clone();
    edit::set_global(&mut want, name, "41").unwrap();
    apply(&mut s, &book, &ticked(&r)).unwrap();
    assert_eq!(s.budget(), &want);
    // Changed here since: unticked. Blank: refused.
    let mut now = b.clone();
    edit::set_global(&mut now, name, "40").unwrap();
    let r = the_review(&now, &book);
    let c = r.changes.iter().find(|c| c.field == "global").unwrap();
    assert!(!c.ticked && c.why.contains(&Why::ChangedHere));
    edit_global(&mut book, "Value", Value::Empty);
    assert!(the_review(&b, &book).changes[0].problem.is_some());
}

/// Every budget numbers its rows from the start.
#[test]
fn another_budgets_sheet_ticks_nothing() {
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
    assert!(!r.changes.is_empty() && ticked(&r).is_empty());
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
