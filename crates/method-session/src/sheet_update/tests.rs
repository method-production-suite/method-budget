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
    assert_eq!(both("5").why, [Why::ReplacesFormula]);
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
fn a_sheet_sorted_without_its_row_ids_ticks_nothing() {
    let b = field_station();
    let shifted = rearranged(&b, &IDS, &|r, n| (r + n - 1) % n);
    let reversed = rearranged(&b, &IDS, &|r, n| n - 1 - r);
    for book in [shifted, reversed] {
        let r = the_review(&b, &book);
        assert!(r.changes.len() > 100);
        assert_eq!(ticked(&r).len(), 0);
        assert_eq!(said(&r)["sorted"], true);
        let why = said(&r)["changes"].to_string();
        assert!(why.contains("other_line"), "the rows say why");
    }
}

/// Within one account, its rows reversed: the account and kind still agree.
/// With descriptions, and with none to go by.
#[test]
fn an_account_sorted_without_its_row_ids_ticks_nothing() {
    for blank in [false, true] {
        let mut b = field_station();
        let a = b
            .categories_mut()
            .flat_map(|c| &mut c.accounts)
            .find(|a| {
                a.details.len() >= 3
                    && a.details
                        .iter()
                        .all(|d| d.kind == method_core::RowKind::Line)
            })
            .unwrap();
        for (i, d) in a.details.iter_mut().enumerate() {
            d.rate = method_core::Formula(format!("{}", 100 + i));
            if blank {
                d.description.clear();
            }
        }
        let ids: Vec<RowId> = a.details.iter().map(|d| d.id).collect();
        let t = table(&mut xlsx(&b), "Detail").clone();
        let (lo, n) = (row_of(&t, ids[0]) - 1, ids.len());
        let flip = |r: usize, _| {
            if (lo..lo + n).contains(&r) {
                2 * lo + n - 1 - r
            } else {
                r
            }
        };
        let r = the_review(&b, &rearranged(&b, &IDS, &flip));
        assert!(r.changes.len() >= 2, "{:?}", r.changes);
        assert!(ticked(&r).is_empty(), "{blank}");
        // And just its rates, with everything that says which row it is left.
        let all: Vec<String> = t.rows[0].iter().map(|v| v.text().to_string()).collect();
        let but: Vec<&str> = all
            .iter()
            .map(String::as_str)
            .filter(|c| !["Rate", "Rate Formula"].contains(c))
            .collect();
        let r = the_review(&b, &rearranged(&b, &but, &flip));
        assert!(
            r.changes.len() >= 2 && ticked(&r).is_empty(),
            "{:?}",
            r.changes
        );
    }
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
        let t = ticked(&r);
        assert_eq!(t.len(), 1, "{title}: {:?}", r.changes);
        assert_eq!(t[0].id, format!("{other}.rate"));
    }
}

/// A line added here since the export moves those below it down: not a sort.
#[test]
fn a_line_added_here_since_doesnt_look_like_a_sort() {
    let b = field_station();
    let a = b
        .categories()
        .flat_map(|c| &c.accounts)
        .find(|a| a.details.len() >= 3 && plain(&a.details[2].rate))
        .unwrap();
    let (code, id) = (a.code.clone(), a.details[2].id);
    let mut book = xlsx(&b);
    set(&mut book, id, "Description", text("Quite new"));
    let mut now = b.clone();
    let fresh = edit::next_row_id(&now);
    let first = now
        .categories_mut()
        .flat_map(|c| &mut c.accounts)
        .find(|a| a.code == code)
        .unwrap();
    first.details.insert(
        0,
        Detail::line(fresh, "Added here".to_string(), "1", "Day", "5"),
    );
    let r = the_review(&now, &book);
    assert_eq!(ticked(&r).len(), 1, "{:?}", r.changes);
}

#[test]
fn when_most_lines_change_nothing_starts_ticked() {
    let b = field_station();
    let lines: Vec<Detail> = edit::details(&b)
        .filter(|d| d.kind == method_core::RowKind::Line && plain(&d.rate))
        .cloned()
        .collect();
    let raise = |n: usize| {
        let mut book = xlsx(&b);
        for (i, d) in lines.iter().take(n).enumerate() {
            set(&mut book, d.id, "Rate", num(&format!("{}.37", 90_000 + i)));
        }
        let r = the_review(&b, &book);
        assert_eq!(r.changes.len(), n);
        ticked(&r).len()
    };
    assert_eq!(raise(5), 5);
    assert_eq!(raise(lines.len()), 0);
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
            !c.ticked && c.problem.as_ref().is_some_and(|p| p.contains("date")),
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
        assert!(r.changes[0].ticked, "{format}: {:?}", r.changes);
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
fn a_number_over_a_formula_is_never_ticked_unasked() {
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
        assert!(!r.changes[0].ticked, "{edits:?}");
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
        assert!(!r.changes[0].ticked, "{title}");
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
    assert!(!r.sorted && !r.foreign);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    assert!(!r.changes[0].ticked);
}

/// Sorted by each column, with the Row IDs left behind; and each column
/// sorted on its own.
#[test]
fn no_sort_ticks_a_change() {
    let b = field_station();
    let t = table(&mut xlsx(&b), "Detail").clone();
    let titles: Vec<String> = t.rows[0].iter().map(|v| v.text().to_string()).collect();
    for by in &titles {
        let c = col(&t, by);
        let mut order: Vec<usize> = (0..t.rows.len() - 1).collect();
        order.sort_by_key(|r| t.cell(r + 1, c).text().to_string());
        let sorted = |r: usize, _| order[r];
        let tick = |but: &[&str]| {
            let book = rearranged(&b, but, &sorted);
            review(&b, &book).unwrap().map_or(0, |r| ticked(&r).len())
        };
        for but in [&IDS[..], &["Row ID", linecheck::LINE_CHECK, "Fringe Range"]] {
            assert_eq!(tick(but), 0, "by {by}, but {but:?}");
        }
        let others: Vec<&str> = titles
            .iter()
            .map(String::as_str)
            .filter(|x| x != by)
            .collect();
        if by != "Row ID" && by != linecheck::LINE_CHECK {
            assert_eq!(tick(&others), 0, "{by} alone");
        }
    }
}
