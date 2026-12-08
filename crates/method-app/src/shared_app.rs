//! The Tauri side of sharing a budget through a folder (src/shared.rs;
//! docs/APP.md, "Sharing a budget"): File > Share…, the commands the
//! Share dialog, the status item, the review and activity tabs and Who
//! Changed This call, and the one-second timer pass that brings in other
//! people's changes and tells the page.
//!
//! Paths still never come from the web view: the shared folder is picked
//! in Rust's own dialog and kept here until the page says to go ahead.
//! This computer's actor id and person (name and color) live beside the
//! command line's, in `~/.method/`, so one computer is one actor whatever
//! program edits the budget.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use method_core::log::{ActorId, Ids};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::app::{finish, AppState, DocId};
use crate::session::Session;
use crate::session::{DocsFiles, SessionFiles};
use crate::shared::{self, ActivityDto, Person, ReviewDto, ShareStatus, ValueDto};
use crate::view::View;

/// File > Share…, answered in the web view (the dialog).
pub const SHARE_ITEM: &str = "file.share";
/// File > Join from Link…, answered in the web view (decisions.md, entry 97).
pub const JOIN_ITEM: &str = "file.join_link";

/// Events to the main window.
/// Changes by other people arrived (or an outside edit was taken in):
/// `{ doc, rev, remote: [...] }`; the page fetches the view and flashes
/// the places.
pub const SHARE_CHANGED: &str = "share-changed";
/// The status item's state changed: `{ doc, status }` (a [`ShareStatus`]).
pub const SHARE_STATUS: &str = "share-status";

/// What the timer keeps between passes: the folder picked for sharing,
/// and the last status sent per budget (so it is sent when it changes).
#[derive(Default)]
pub struct ShareState {
    picked: Mutex<Option<PathBuf>>,
    last_status: Mutex<HashMap<DocId, String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Serialize)]
struct Changed {
    doc: DocId,
    rev: u64,
    remote: Vec<shared::RemoteChange>,
}

#[derive(Clone, Serialize)]
struct StatusEvent {
    doc: DocId,
    status: ShareStatus,
}

/// This computer's actor id (made the first time).
pub fn this_actor() -> Result<ActorId, String> {
    let path = method_format::log::actor_id_path()
        .ok_or("No home folder to keep this computer's sharing id in.")?;
    method_format::log::load_or_make_actor(&path, &mut Ids::from_os()).map_err(|e| e.0)
}

/// This computer's key pair for signing changes (decisions.md, entry 89):
/// `signing-key` beside the actor id in the app's data folder, readable by
/// its owner only, made the first time it is needed.
pub fn this_key() -> Result<std::sync::Arc<dyn method_core::log::Signer>, String> {
    let path = method_format::log::actor_id_path()
        .ok_or("No home folder to keep this computer's key in.")?;
    let key =
        method_format::log::sign::load_or_make_key(&method_format::log::sign::key_path(&path))
            .map_err(|e| e.0)?;
    Ok(std::sync::Arc::new(key))
}

/// Gives the shared budget in `s` this computer's key, saying why in the
/// budget's notice when it can't.
fn sign_with_this_key(s: &mut Session) {
    let Some(sh) = s.shared_mut() else { return };
    // Owner keys are remembered beside the actor id (docs/research/
    // owner-key.md, part 2).
    sh.set_owner_keys_dir(method_format::log::owner_keys_dir());
    // Access requests declined here are remembered beside it too.
    sh.set_declined_dir(
        method_format::log::actor_id_path()
            .and_then(|p| p.parent().map(|d| d.join("declined-requests"))),
    );
    if let Err(e) = this_key().and_then(|k| sh.use_key(k)) {
        s.set_notice(format!(
            "This computer's key for signed changes couldn't be used, so changes you make here may be left out by others: {e}"
        ));
    }
}

/// The person this computer shares as (name and color), as kept beside
/// the actor id.
pub fn this_person(actor: ActorId) -> Person {
    shared::read_person(shared::person_path().as_deref(), actor)
}

/// Opens `path` as a session and, when a change log is beside it, joins
/// it (docs/research/collaboration.md, 4.7). A log that can't be read
/// leaves the budget open on its own, with the reason as a notice.
pub fn open_joining(path: &std::path::Path) -> Result<Session, String> {
    open_joining_from_link(path, None)
}

/// [`open_joining`], for someone joining from a link that names the owner's
/// key (decisions.md, entry 105): it is checked from the first change read.
pub fn open_joining_from_link(
    path: &std::path::Path,
    link: Option<method_core::log::PublicKey>,
) -> Result<Session, String> {
    let mut s = Session::open(path)?;
    // A log folder beside it, or one a start-again left half moved in
    // (docs/research/owner-key.md, part 1), which opening finishes.
    if method_format::log::is_shared(path) {
        let actor = this_actor()?;
        let me = this_person(actor);
        if let Err(e) = s.join_shared_from_link(actor, me, link) {
            s.set_notice(format!(
                "This budget has a change log beside it that couldn't be read, so it opened on its own: {e}"
            ));
        } else {
            sign_with_this_key(&mut s);
        }
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// Commands

/// The status item: `None` when the budget isn't shared.
#[tauri::command]
pub fn share_status(
    state: State<'_, AppState>,
    doc: Option<DocId>,
) -> Result<Option<ShareStatus>, String> {
    let s = state.lock_doc(doc)?;
    Ok(s.shared().map(|sh| sh.status(Instant::now())))
}

/// The cursor moved to this cell (or to none), with these other cells
/// selected (none when left out).
#[tauri::command]
pub fn share_cell(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    cell: Option<method_sync::Cell>,
    selection: Option<Vec<method_sync::Cell>>,
) -> Result<(), String> {
    let mut s = state.lock_doc(doc)?;
    if let Some(sh) = s.shared_mut() {
        sh.set_here(cell, selection.unwrap_or_default());
    }
    Ok(())
}

/// What the Share dialog needs before sharing: this person's name and
/// color, the budget's folder and file, and whether it can be shared.
#[derive(Clone, Debug, Serialize)]
pub struct ShareSetup {
    pub name: String,
    pub color: String,
    pub colors: Vec<&'static str>,
    pub file: Option<String>,
    pub folder: Option<String>,
    /// Why it can't be shared yet (unsaved, read-only), if so.
    pub blocked: Option<String>,
    /// The folder picked in Rust's dialog, if one was.
    pub picked: Option<String>,
    /// The topsheet's categories, for "Edits some categories" (only
    /// when the budget is shared and this person sets roles).
    pub categories: Vec<CategoryChoice>,
}

/// One category a department editor can be given.
#[derive(Clone, Debug, Serialize)]
pub struct CategoryChoice {
    pub code: String,
    pub name: String,
}

#[tauri::command]
pub fn share_setup(
    state: State<'_, AppState>,
    share: State<'_, ShareState>,
    doc: Option<DocId>,
) -> Result<ShareSetup, String> {
    let s = state.lock_doc(doc)?;
    let actor = this_actor()?;
    let me = s
        .shared()
        .map(|sh| sh.me().clone())
        .unwrap_or_else(|| this_person(actor));
    let blocked = if s.is_shared() {
        None
    } else if s.is_read_only() {
        Some(
            "A copy saved for sharing can't be shared this way. Make an editable copy first."
                .into(),
        )
    } else if s.path().is_none() {
        Some(crate::i18n::tr("sharing.save_first"))
    } else {
        None
    };
    Ok(ShareSetup {
        name: me.name,
        color: me.color,
        colors: shared::COLORS.to_vec(),
        file: s
            .path()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
        folder: s
            .path()
            .and_then(|p| p.parent())
            .map(|p| p.display().to_string()),
        blocked,
        picked: lock(&share.picked)
            .as_ref()
            .map(|p| p.display().to_string()),
        categories: match s.shared() {
            Some(sh) if sh.role().sets_roles() => s
                .budget()
                .categories()
                .map(|c| CategoryChoice {
                    code: c.code.clone(),
                    name: c.name.clone(),
                })
                .collect(),
            _ => Vec::new(),
        },
    })
}

/// Rust's folder dialog for the shared folder; the choice is kept here
/// until `share_start`. `None` when cancelled.
#[tauri::command]
pub async fn share_pick_folder<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    share: State<'_, ShareState>,
    doc: Option<DocId>,
) -> Result<Option<String>, String> {
    let start = state
        .lock_doc(doc)?
        .path()
        .and_then(|p| p.parent())
        .map(PathBuf::from);
    let mut dialog = window
        .dialog()
        .file()
        .set_title(crate::i18n::tr("dialog.choose_the_shared_folder"))
        .set_parent(&window);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    let Some(picked) = crate::filewin::pick_folder(&window, dialog) else {
        return Ok(None);
    };
    let dir = picked.into_path().map_err(|e| e.to_string())?;
    let text = dir.display().to_string();
    *lock(&share.picked) = Some(dir);
    Ok(Some(text))
}

/// Starts sharing budget `doc` through a folder: in its own folder, or
/// in the folder picked (`use_picked`), where the file is copied or moved
/// (`move_file`). The person's name and color are kept for every budget.
#[tauri::command(rename_all = "snake_case")]
pub fn share_start<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    share: State<'_, ShareState>,
    doc: Option<DocId>,
    use_picked: bool,
    move_file: bool,
    me: Person,
) -> Result<View, String> {
    let actor = this_actor()?;
    let me = Person::tidy(&me.name, &me.color, actor);
    if me.name.is_empty() {
        return Err(crate::i18n::tr("sharing.type_name"));
    }
    let mut s = state.lock_doc(doc)?;
    if s.is_shared() {
        return Err(crate::i18n::tr("sharing.already_shared"));
    }
    let from = s
        .path()
        .map(PathBuf::from)
        .ok_or("Save the budget first, then share it.")?;
    if use_picked {
        let dir = lock(&share.picked)
            .clone()
            .ok_or("Choose the shared folder first.")?;
        if !dir.is_dir() {
            return Err(format!(
                "{} isn't a folder that can be reached.",
                dir.display()
            ));
        }
        let name = from.file_name().ok_or("The budget's file has no name.")?;
        let target = dir.join(name);
        if !crate::safety::same_file(&target, &from) {
            if target.exists() {
                return Err(format!(
                    "There is already a file named {} in {}. Rename one of them first.",
                    name.to_string_lossy(),
                    dir.display()
                ));
            }
            if s.docs().find_file(&target).is_some() {
                return Err(crate::i18n::tr("sharing.open_in_other_tab"));
            }
            if method_format::log::LogDir::for_budget(&target).exists() {
                return Err(format!(
                    "{} already has a change log beside it in that folder.",
                    name.to_string_lossy()
                ));
            }
            s.save_to(&target)?;
            if move_file {
                let _ = std::fs::remove_file(&from);
            }
        }
    }
    shared::write_person(shared::person_path().as_deref(), &me);
    s.start_sharing(actor, me)?;
    sign_with_this_key(&mut s);
    *lock(&share.picked) = None;
    Ok(finish(&window, &mut s, None))
}

/// Turns live mode on for this person, on this computer, for budget `doc`
/// (decisions.md, entry 98), once the page has shown what it sends. `relay` is
/// "public", "none" or a production's own relay's address. Starting the
/// endpoint can take a moment, so it happens away from the window's thread
/// and with no budget locked.
#[tauri::command]
pub async fn share_live_start(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    relay: String,
) -> Result<Option<ShareStatus>, String> {
    let relay = match relay.trim() {
        "public" => method_sync::Relay::Public,
        "none" => method_sync::Relay::None,
        own => method_sync::Relay::own(own)
            .map_err(|_| crate::i18n::tr("sharing.live_relay_address"))?,
    };
    let budget = {
        let s = state.lock_doc(doc)?;
        match s.shared() {
            Some(sh) => sh.live_budget()?,
            None => return Ok(None),
        }
    };
    let mesh = tauri::async_runtime::spawn_blocking(move || shared::live_mesh(relay, &budget))
        .await
        .map_err(|e| e.to_string())??;
    let mut s = state.lock_doc(doc)?;
    let Some(sh) = s.shared_mut() else {
        return Ok(None);
    };
    sh.live_with(mesh);
    Ok(Some(sh.status(Instant::now())))
}

/// Turns live mode off: the link closes and the address comes out of the
/// heartbeat file.
#[tauri::command]
pub fn share_live_stop(
    state: State<'_, AppState>,
    doc: Option<DocId>,
) -> Result<Option<ShareStatus>, String> {
    let mut s = state.lock_doc(doc)?;
    let Some(sh) = s.shared_mut() else {
        return Ok(None);
    };
    sh.live_stop();
    Ok(Some(sh.status(Instant::now())))
}

/// Sets this person's name and color, for every shared budget.
#[tauri::command]
pub fn share_set_me(
    state: State<'_, AppState>,
    name: String,
    color: String,
) -> Result<Person, String> {
    let actor = this_actor()?;
    let me = Person::tidy(&name, &color, actor);
    if me.name.is_empty() {
        return Err(crate::i18n::tr("sharing.type_name"));
    }
    shared::write_person(shared::person_path().as_deref(), &me);
    let mut docs = state.docs();
    for id in docs.ids() {
        if let Some(sh) = docs.get_mut(id).and_then(Session::shared_mut) {
            sh.set_me(me.clone());
        }
    }
    Ok(me)
}

/// Sets what person `actor` may change in budget `doc` (decisions.md,
/// entry 78): `role` is "co_owner", "admin", "editor", "department", "actuals",
/// "comment" or "read_only"; `scope` a department editor's category
/// numbers. Returns the status with the new role.
#[tauri::command]
pub fn share_set_role(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    actor: String,
    role: String,
    scope: Option<Vec<String>>,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.set_role(&actor, &role, &scope.unwrap_or_default())?;
    Ok(sh.status(Instant::now()))
}

/// Removes person `actor` from budget `doc` (decisions.md, entry 89): they
/// read only from then on, and their changes this computer hasn't seen are
/// left out everywhere. Returns the status.
#[tauri::command]
pub fn share_remove_person(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    actor: String,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.remove_person(&actor)?;
    Ok(sh.status(Instant::now()))
}

/// Confirm key (decisions.md, entry 103): ties the person `actor`'s role to
/// the key in their name, once the owner has checked `code` with them.
/// Returns the status.
#[tauri::command]
pub fn share_confirm_key(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    actor: String,
    code: String,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.confirm_key(&actor, &code)?;
    Ok(sh.status(Instant::now()))
}

/// Ask for access (docs/APP.md, "Asking for access"): this person asks
/// for `role` ("editor", "department", "actuals" or "comment") about the
/// categories or accounts `codes`, with a short `note`. Written into this
/// computer's heartbeat in the shared folder; nothing is sent anywhere.
/// Returns the status.
#[tauri::command]
pub fn share_request_access(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    role: String,
    codes: Option<Vec<String>>,
    note: Option<String>,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.request_access(&role, &codes.unwrap_or_default(), &note.unwrap_or_default())?;
    Ok(sh.status(Instant::now()))
}

/// Takes this person's access request back. Returns the status.
#[tauri::command]
pub fn share_withdraw_request(
    state: State<'_, AppState>,
    doc: Option<DocId>,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.withdraw_request();
    Ok(sh.status(Instant::now()))
}

/// Allows the access request by `actor` made at `at`: what it asks for, or
/// with `only` the categories or accounts it names, recorded as a role
/// change (checked and signed like one set in the Share dialog). Returns
/// the status.
#[tauri::command]
pub fn share_allow_request(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    actor: String,
    at: String,
    only: Option<bool>,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.allow_request(&actor, &at, only.unwrap_or(false))?;
    Ok(sh.status(Instant::now()))
}

/// Declines the access request by `actor` made at `at`: this computer
/// doesn't show it again; nothing is written to the change log. Returns the
/// status.
#[tauri::command]
pub fn share_decline_request(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    actor: String,
    at: String,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.decline_request(&actor, &at)?;
    Ok(sh.status(Instant::now()))
}

// ---------------------------------------------------------------------------
// Invites (decisions.md, entry 97; docs/APP.md, "Inviting someone")

/// Invite someone in the Share dialog: records an invite giving `role`
/// (`scope`: a department editor's category numbers) for `days` days in
/// budget `doc`, and returns its link, which holds the invite's secret and
/// is shown once: nothing keeps it.
#[tauri::command]
pub fn share_create_invite(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    role: String,
    scope: Option<Vec<String>>,
    days: u64,
) -> Result<shared::CreatedInvite, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.create_invite(&role, &scope.unwrap_or_default(), days)
}

/// Cancels invite `invite` (32 hex characters) in budget `doc`. Returns the
/// status.
#[tauri::command]
pub fn share_cancel_invite(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    invite: String,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.cancel_invite(&invite)?;
    Ok(sh.status(Instant::now()))
}

/// What the Join from Link dialog needs once a link is pasted: the file it
/// names, and this person's name and color.
#[derive(Clone, Debug, Serialize)]
pub struct JoinSetup {
    pub file: String,
    pub name: String,
    pub color: String,
    pub colors: Vec<&'static str>,
}

/// Checks a pasted invite link (nothing is opened or written). The error is
/// a sentence for the person.
#[tauri::command]
pub fn share_join_check(link: String) -> Result<JoinSetup, String> {
    let l = crate::invite_link::InviteLink::parse(&link)?;
    let actor = this_actor()?;
    let me = this_person(actor);
    Ok(JoinSetup {
        file: l.file,
        name: me.name,
        color: me.color,
        colors: shared::COLORS.to_vec(),
    })
}

/// What joining from a link did: the budget joined, in front, and the role
/// the invite gave, or why it wasn't taken up (the budget stays open, read
/// only, so the person can try again once the invite arrives).
#[derive(Clone, Debug, Serialize)]
pub struct JoinOut {
    pub view: View,
    pub role_text: Option<String>,
    pub error: Option<String>,
}

/// File > Join from Link…: checks `link`, asks for the budget's `.mthd` in
/// this person's copy of the shared folder in Rust's own dialog (unless that
/// budget is open already), checks it is the budget the link is for, opens
/// and joins it as this computer's actor with name and color `me`, and takes
/// up the invite. `None` when the dialog was cancelled.
#[tauri::command]
pub async fn share_join_from_link<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    link: String,
    me: Person,
) -> Result<Option<JoinOut>, String> {
    let l = crate::invite_link::InviteLink::parse(&link)?;
    let actor = this_actor()?;
    let me = Person::tidy(&me.name, &me.color, actor);
    if me.name.is_empty() {
        return Err(crate::i18n::tr("sharing.type_name"));
    }
    shared::write_person(shared::person_path().as_deref(), &me);
    // The budget open already (a second try): no dialog.
    let open = {
        let docs = state.docs();
        docs.ids().into_iter().find(|id| {
            docs.get(*id)
                .and_then(Session::shared)
                .is_some_and(|sh| sh.budget_id() == l.budget)
        })
    };
    let id = match open {
        Some(id) => {
            state.docs().switch(id)?;
            id
        }
        None => {
            let Some(path) = crate::app::pick_budget(
                &window,
                &crate::i18n::tr_with("dialog.choose_shared_file", &[("name", &l.file)]),
                None,
            )?
            else {
                return Ok(None);
            };
            if !method_format::log::is_shared(&path) {
                return Err(format!(
                    "There is no shared change log beside {}. Pick \u{201c}{}\u{201d} in the shared folder it was shared through, once it has synced to this computer.",
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    l.file
                ));
            }
            let info = method_format::log::LogDir::for_budget(&path)
                .info()
                .map_err(|e| e.0)?;
            if info.budget_id != l.budget {
                return Err(shared::wrong_budget(&l.file));
            }
            let safety = window.state::<crate::safety_app::Safety>();
            let id = crate::safety_app::open_path_from_link(&state, &safety, &path, l.owner)?;
            crate::safety_app::refresh_menu(window.app_handle());
            id
        }
    };
    let mut s = state.lock_doc(Some(id))?;
    // What reached the folder since, the invite included.
    s.share_tick(Instant::now());
    // Open already: read again by the owner's key this link names.
    let by_link = s.with_shared(|log, budget| {
        let any = method_session::collab::SharedLog::as_any_mut(log);
        match any
            .downcast_mut::<shared::SharedDoc>()
            .map(|sh| sh.go_by_link(&l))
        {
            Some(Ok(Some(b))) => {
                *budget = b;
                (Ok(()), true)
            }
            Some(Err(e)) => (Err(e), false),
            _ => (Ok(()), false),
        }
    });
    if let Some(Err(e)) = by_link {
        return Err(e);
    }
    let result = match s.shared_mut() {
        Some(sh) => {
            sh.set_me(me);
            sh.join_invite(&l)
        }
        None => Err(
            "This budget opened on its own, without its shared changes, so the invite can\u{2019}t be used here."
                .into(),
        ),
    };
    let view = finish(&window, &mut s, None);
    Ok(Some(match result {
        Ok(role) => JoinOut {
            view,
            role_text: Some(role),
            error: None,
        },
        Err(e) => JoinOut {
            view,
            role_text: None,
            error: Some(e),
        },
    }))
}

/// Start Again… in the status panel (docs/research/owner-key.md, part 1):
/// on the owner's computer, when a key in the owner's name isn't its own, a
/// new shared budget from this one takes the log folder's place. The budget
/// doesn't change; returns the status.
#[tauri::command]
pub fn share_start_again(
    state: State<'_, AppState>,
    doc: Option<DocId>,
) -> Result<ShareStatus, String> {
    let mut s = state.lock_doc(doc)?;
    let sh = s.shared_mut().ok_or("This budget isn't shared.")?;
    sh.start_again()?;
    Ok(sh.status(Instant::now()))
}

/// Reopen in the status panel, after the owner started the budget again,
/// or Trust the New Key (`trust`, docs/research/owner-key.md, part 2): the
/// budget is read afresh from its folder and the page is redrawn.
#[tauri::command]
pub fn share_reopen<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    doc: Option<DocId>,
    trust: Option<bool>,
) -> Result<View, String> {
    let mut s = state.lock_doc(doc)?;
    let trust = trust.unwrap_or(false);
    s.with_shared(|log, budget| {
        let any = method_session::collab::SharedLog::as_any_mut(log);
        let Some(sh) = any.downcast_mut::<shared::SharedDoc>() else {
            return (Err(crate::i18n::tr("sharing.not_shared")), false);
        };
        let opened = if trust {
            sh.trust_owner_key()
        } else {
            sh.reopen()
        };
        match opened {
            Ok(b) => {
                *budget = b;
                (Ok(()), true)
            }
            Err(e) => (Err(e), false),
        }
    })
    .unwrap_or_else(|| Err(crate::i18n::tr("sharing.not_shared")))?;
    Ok(finish(&window, &mut s, None))
}

/// Where this person is in budget `doc` (the category and account on
/// screen), for the heartbeat other people see.
#[tauri::command]
pub fn share_place(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    category: Option<String>,
    account: Option<String>,
) -> Result<(), String> {
    let mut s = state.lock_doc(doc)?;
    if let Some(sh) = s.shared_mut() {
        sh.set_place(
            category
                .filter(|c| !c.is_empty())
                .map(|c| c.chars().take(40).collect()),
            account
                .filter(|a| !a.is_empty())
                .map(|a| a.chars().take(40).collect()),
        );
    }
    Ok(())
}

/// The review list.
#[tauri::command]
pub fn share_review(
    state: State<'_, AppState>,
    doc: Option<DocId>,
) -> Result<Vec<ReviewDto>, String> {
    let s = state.lock_doc(doc)?;
    Ok(s.shared().map(|sh| sh.review()).unwrap_or_default())
}

/// Recent changes by everyone, newest first.
#[tauri::command]
pub fn share_activity(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    limit: Option<usize>,
) -> Result<Vec<ActivityDto>, String> {
    let s = state.lock_doc(doc)?;
    Ok(s.shared()
        .map(|sh| sh.activity(limit.unwrap_or(200).clamp(1, 2000)))
        .unwrap_or_default())
}

/// Who changed a field: every value it has had, oldest first.
#[tauri::command]
pub fn share_blame(
    state: State<'_, AppState>,
    doc: Option<DocId>,
    kind: String,
    key: String,
    field: String,
) -> Result<Vec<ValueDto>, String> {
    let s = state.lock_doc(doc)?;
    let sh = s.shared().ok_or("This budget isn't shared.")?;
    sh.blame(&kind, &key, &field)
}

/// Puts value `index` of a field's history back, as this person's change.
#[tauri::command]
pub fn share_use_value<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, AppState>,
    doc: Option<DocId>,
    kind: String,
    key: String,
    field: String,
    index: usize,
) -> Result<View, String> {
    let mut s = state.lock_doc(doc)?;
    s.share_use_value(&kind, &key, &field, index)?;
    Ok(finish(&window, &mut s, None))
}

// ---------------------------------------------------------------------------
// The timer

/// One pass over every shared budget (from the autosave timer, every
/// second): changes in, changes out, the keeper's file, heartbeats; then
/// the page is told what changed.
pub fn tick<R: Runtime>(app: &AppHandle<R>) {
    let Some(share) = app.try_state::<ShareState>() else {
        return;
    };
    let state = app.state::<AppState>();
    let now = Instant::now();
    let mut changed: Vec<Changed> = Vec::new();
    let mut statuses: Vec<(DocId, ShareStatus, bool)> = Vec::new();
    {
        let mut docs = state.docs();
        for id in docs.ids() {
            let Some(s) = docs.get_mut(id) else { continue };
            if !s.is_shared() {
                continue;
            }
            let was_dirty = s.is_dirty();
            let Some(out) = s.share_tick(now) else {
                continue;
            };
            if out.budget_changed {
                changed.push(Changed {
                    doc: id,
                    rev: s.view_rev(),
                    remote: out.remote,
                });
            }
            if let Some(sh) = s.shared() {
                statuses.push((id, sh.status(now), was_dirty != s.is_dirty()));
            }
        }
    }
    for c in changed {
        if let Some(main) = app.get_webview_window(crate::tools::MAIN) {
            crate::tools::changed(&main, c.doc, c.rev);
        }
        let _ = app.emit_to(crate::tools::MAIN, SHARE_CHANGED, c);
    }
    for (doc, status, dirty_flipped) in statuses {
        if dirty_flipped {
            crate::safety_app::tell_saved(app, doc);
        }
        let text = serde_json::to_string(&status).unwrap_or_default();
        let fresh = {
            let mut last = lock(&share.last_status);
            last.get(&doc) != Some(&text) && {
                last.insert(doc, text);
                true
            }
        };
        if fresh {
            let _ = app.emit_to(
                crate::tools::MAIN,
                SHARE_STATUS,
                StatusEvent { doc, status },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn commands_are_registered() {
        const APP_RS: &str = include_str!("app.rs");
        for c in [
            "share_status",
            "share_setup",
            "share_pick_folder",
            "share_start",
            "share_set_me",
            "share_live_start",
            "share_live_stop",
            "share_place",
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
        ] {
            assert!(APP_RS.contains(&format!("crate::shared_app::{c},")), "{c}");
        }
    }
}
