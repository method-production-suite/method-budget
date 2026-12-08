//! Generates Tauri's context and the permission set for our own commands.
//!
//! Listing the commands here turns on Tauri's access control for them: a
//! command must be listed here *and* allowed in the calling window's
//! capability (`capabilities/main.json`, or `capabilities/tools.json` for the
//! tools window), or that web view can't call it. Keep this list in step with
//! `tauri::generate_handler!` in `src/app.rs`.

const COMMANDS: &[&str] = &[
    "get_view",
    "get_full_view",
    "host_info",
    "focus_account",
    "open_budget",
    "save_budget",
    "undo",
    "redo",
    "set_title",
    "add_category",
    "add_production_total",
    "update_topsheet_row",
    "delete_topsheet_row",
    "add_account",
    "update_account",
    "delete_account",
    "set_detail_field",
    "set_rows_field",
    "add_detail",
    "delete_details",
    "selection_totals",
    "set_global",
    "delete_global",
    "set_fringe",
    "delete_fringe",
    "set_group",
    "set_group_rule",
    "delete_group",
    "set_unit",
    "delete_unit",
    "set_currency",
    "delete_currency",
    // Topsheet setup tabs
    "set_charge",
    "preview_charge",
    "delete_charge",
    "move_charge",
    "set_credit",
    "delete_credit",
    "move_credit",
    "incentives",
    "what_if",
    "apply_what_if",
    "set_set",
    "delete_set",
    "set_location",
    "delete_location",
    "set_info",
    "delete_info",
    "set_fringe_posting",
    "set_arithmetic",
    "set_trailing_level_fringes",
    "set_cutoff_factor",
    "set_round_account_totals",
    "set_fringe_row",
    "set_account_coding",
    "set_totals_currency",
    "lock_baseline",
    "clear_baseline",
    "set_baseline_frozen",
    // Several cells at once (paste, fill down, cut)
    "set_cells",
    // Row style, group colors (src/rowstyle.rs)
    "set_row_style",
    "set_group_color",
    "update_group",
    // Dated notes on lines, accounts and categories (src/notes.rs)
    "add_note",
    "update_note",
    "delete_note",
    "set_note_done",
    // Setup lists: use counts, custom order, short codes (src/setup_lists.rs)
    "setup_usage",
    "set_setup_order",
    "move_setup_item",
    "set_short_code",
    // Apply panel: tag the selected rows, fringe ranges (src/apply.rs)
    "apply_summary",
    "apply_to_rows",
    "assign_to_rows",
    "clear_from_rows",
    "replace_tags_on_rows",
    "make_fringe_range",
    "clear_fringe_range",
    // Quick entry: add setup items from a cell, new-line defaults (src/quickadd.rs)
    "set_cell_creating",
    "set_new_line_defaults",
    // Global info and display settings (src/display.rs)
    "set_global_info",
    "set_display_prefs",
    // Copy and paste whole rows, accounts and categories with their setup
    // (src/clipboard.rs)
    "clip_copy",
    "clip_cut",
    "clip_preview",
    "clip_paste",
    "clip_forget",
    // Saving safety: autosave, recovery, backups, recent and system-opened
    // files (src/safety_app.rs)
    "autosave_setting",
    "set_autosave",
    "flush_autosave",
    "open_pending",
    "open_recent",
    "recovery_list",
    "open_recovered",
    "discard_recovered",
    "backup_list",
    "restore_backup",
    "reveal_backups",
    "resolve_external_change",
    // The tools panel's own window and its Notes tab (src/tools.rs)
    "tools_window",
    "close_tools_window",
    "notes_list",
    // The Budget Setup window (src/setupwin.rs)
    "setup_window",
    "close_setup_window",
    // Versions saved in the budget, and comparing budgets (src/versions.rs,
    // src/compare.rs)
    "save_version",
    "restore_version",
    "rename_version",
    "delete_version",
    // The History list (src/history.rs)
    "history_list",
    "history_jump",
    "history_save_version",
    "compare_budgets",
    "compare_detail",
    "compare_pick_files",
    // What Changed and Merge Changes From (src/diffmerge.rs)
    "what_changed",
    "merge_preview",
    "merge_apply",
    "merge_pick_file",
    // Budgets as tabs (src/tabs.rs)
    "new_tab",
    "switch_tab",
    "move_tab",
    "close_tab",
    "list_tabs",
    // Split view (src/tabs.rs)
    "split_view",
    "close_split",
    "set_target_pane",
    "move_tab_in_pane",
    "move_to_pane",
    "pane_view",
    // Reports: saved report presets, printing and PDF (src/reports.rs)
    "save_report_preset",
    "delete_report_preset",
    "bid_sheet",
    "print_report",
    // Spreadsheet export: Excel, CSV, tab-delimited (src/export.rs)
    "export_budget",
    // Tag presets and line blocks (src/presets.rs)
    "save_tag_preset",
    "tag_preset_from_line",
    "apply_tag_preset",
    "save_line_preset",
    "line_preset_preview",
    "insert_line_preset",
    "rename_tool_preset",
    "delete_tool_preset",
    "move_tool_preset",
    // Moving rows up and down (src/moverows.rs)
    "move_rows",
    "move_accounts",
    "move_topsheet_rows",
    // Renaming setup items everywhere (src/rename.rs)
    "rename_setup_item",
    // Find and replace (src/find.rs)
    "find",
    "replace",
    // Import setup from another budget, templates (src/import_setup.rs,
    // src/templates.rs)
    "import_setup_pick",
    "import_setup",
    "template_new",
    "template_save",
    // Import lines from a spreadsheet with a column mapping (src/sheet_import.rs)
    "sheet_import_pick",
    "sheet_import_preview",
    "sheet_import",
    // Update lines from an edited export (src/sheet_import.rs)
    "sheet_update_review",
    "sheet_update_totals",
    "sheet_update",
    // Charts of accounts: import, apply, bundled templates (src/coa_import.rs)
    "coa_import_pick",
    "coa_import_preview",
    "coa_import",
    "chart_templates",
    "chart_template_new",
    // The start window and New Budget (src/start.rs)
    "start_list",
    "start_open",
    "start_pin",
    "start_forget",
    "start_reveal",
    "start_duplicate",
    "start_add_project",
    "start_remove_project",
    "start_project_folder",
    "new_budget_pick_template",
    "new_budget_create",
    "new_budget_folder",
    "new_budget_pick_folder",
    "new_budget_charts",
    "new_budget_setup",
    // The sample budget (src/sample.rs)
    "sample_at_launch",
    "sample_open",
    // A whole budget from another program's export (src/export_import.rs)
    "export_import_pick",
    "export_import_preview",
    "export_import",
    // A schedule's day counts into globals (src/schedule_days.rs)
    "schedule_days_pick",
    "schedule_days_review",
    "schedule_days_apply",
    // Review files: comments beside a budget (src/review.rs)
    "review_open_budget",
    "review_start",
    "review_open",
    "review_close",
    "review_list",
    "review_add",
    "review_update",
    "review_resolve",
    "review_delete",
    "review_restore",
    "review_settle",
    "review_save",
    // Actuals and the cost report (src/actuals.rs)
    "actuals_pick",
    "actuals_preview",
    "actuals_import",
    "actuals_list",
    "actuals_update",
    "actuals_delete",
    "actuals_remove_batch",
    "actuals_set_etc",
    "actuals_lines",
    // Renumbering accounts to a new pattern (src/renumber.rs)
    "renumber_preview",
    "renumber_accounts",
    // Copies for sharing and sub-budgets (src/sharing.rs)
    "share_copy_save",
    "share_copy_editable",
    "share_copy_original",
    "share_copy_store",
    "sub_budget_new",
    "sub_budget_from_row",
    // Working together through a shared folder (src/shared_app.rs)
    "share_status",
    "share_setup",
    "share_pick_folder",
    "share_start",
    "share_set_me",
    "share_live_start",
    "share_live_stop",
    "share_place",
    "share_cell",
    "share_review",
    "share_activity",
    "share_blame",
    "share_use_value",
    "share_set_role",
    "share_remove_person",
    "share_confirm_key",
    "share_start_again",
    "share_reopen",
    "share_request_access",
    "share_withdraw_request",
    "share_allow_request",
    "share_decline_request",
    "share_create_invite",
    "share_cancel_invite",
    "share_join_check",
    "share_join_from_link",
    // The personal setup library (src/library.rs)
    "library_view",
    "library_create",
    "library_choose",
    "library_add_preview",
    "library_add",
    "library_save_preview",
    "library_save",
    "library_folder",
    "library_move",
    // Setup packs (src/packs.rs)
    "packs_list",
    "packs_reveal",
    "pack_items",
    "pack_export",
    "pack_import_pick",
    "pack_review",
    "pack_import",
    "pack_import_library",
    // Setup lists as spreadsheets (src/setup_sheets.rs)
    "setup_sheet_export",
    "setup_sheet_pick",
    "setup_sheet_guess",
    "setup_sheet_review",
    // Explain This Number (src/explain.rs)
    "explain_number",
    // The overtime helper (src/overtime.rs)
    "ot_calculate",
    "ot_apply",
    "ot_save_pattern",
    "ot_delete_pattern",
    // Rate tables (src/rates.rs)
    "rate_table_save",
    "rate_table_delete",
    "rate_choices",
    "rate_fill",
    "rate_update",
    "rate_import_pick",
    "rate_import_read",
    // Updates, release notes and What's New (src/updater.rs)
    "update_status",
    "update_restart",
    "update_download",
    "whats_new",
    "release_notes",
    // The answer to a question asked in the page (src/ask.rs)
    "answer_question",
    // Help > Licenses and Notices (src/help.rs)
    "licenses",
];

/// Copies this version's release notes, `docs/releases/<version>.md`, where
/// src/updater.rs embeds them (What's New, Help > Release Notes). A version
/// without notes embeds nothing; `cargo xtask check-version` (CI) makes sure
/// every version has them.
fn embed_release_notes() {
    let dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let notes = dir
        .join("../../docs/releases")
        .join(format!("{version}.md"));
    println!("cargo:rerun-if-changed={}", notes.display());
    let text = std::fs::read_to_string(&notes).unwrap_or_default();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("release-notes.md"), text).expect("failed to write the release notes");
}

/// The update endpoint and public key, from `tauri.conf.json`
/// (`plugins.updater`, the one place they are written; the release tooling
/// and the Tauri CLI's updater signing read them there too), written where
/// src/updater.rs bakes them into the build. No endpoint or key builds
/// fine and gives a copy that never checks; more than one endpoint is
/// refused, since the updater asks exactly one.
fn bake_updater_config() {
    let dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let conf = dir.join("tauri.conf.json");
    println!("cargo:rerun-if-changed={}", conf.display());
    let text = std::fs::read_to_string(&conf).expect("failed to read tauri.conf.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("tauri.conf.json is not JSON");
    let u = &v["plugins"]["updater"];
    let pubkey = u["pubkey"].as_str().unwrap_or_default();
    let endpoints: Vec<&str> = u["endpoints"]
        .as_array()
        .map(|a| a.iter().filter_map(|e| e.as_str()).collect())
        .unwrap_or_default();
    assert!(
        endpoints.len() <= 1,
        "tauri.conf.json: plugins.updater.endpoints has {} entries; the updater asks exactly one",
        endpoints.len()
    );
    let endpoint = endpoints.first().copied().unwrap_or_default();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(
        out.join("updater-config.rs"),
        format!(
            "/// `plugins.updater.endpoints` in tauri.conf.json (build.rs).\n\
             pub const ENDPOINT: &str = {endpoint:?};\n\
             /// `plugins.updater.pubkey` in tauri.conf.json (build.rs).\n\
             pub const PUBKEY: &str = {pubkey:?};\n"
        ),
    )
    .expect("failed to write the updater settings");
}

fn main() {
    embed_release_notes();
    bake_updater_config();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
