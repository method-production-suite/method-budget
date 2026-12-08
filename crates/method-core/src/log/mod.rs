//! The change log under the budget (docs/research/collaboration.md,
//! sections 3 and 8; decisions.md, entry 62).
//!
//! Every edit is a [`Change`]: one undo step, by one actor, made of small
//! operations on entities with stable ids: last-writer-wins registers per
//! field, add-wins sets for tags, a move register per entity with
//! positions from a Fugue tree per list. The [`State`] is a deterministic
//! fold of all changes, and the [`Budget`] is its [`project`]ion, with the
//! repairs of 3.10 made on the way out and listed for review. Applying the
//! same changes in any causal order gives the same state and the same
//! budget.
//!
//! Edits are captured by diff ([`capture`]): the budget before and after
//! an edit become ops, matched by row id, code and name through the
//! projection's [`Binding`]. [`Log`] is one actor's view: its state, the
//! changes it has applied, what it is waiting for, and its own clock.
//!
//! No networking and no files here: the on-disk log lives in
//! `method-format` (`method_format::log`), transports come later.

pub mod access;
pub mod capture;
pub mod chain;
pub mod clock;
pub mod formula;
pub mod hash;
pub mod ids;
pub mod invite;
pub mod op;
pub mod profile;
pub mod project;
pub mod review;
pub mod schema;
pub mod seq;
pub mod sign;
pub mod state;
pub mod undo;

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

pub use access::{may_give, Bounds, Refusal, Role};
pub use capture::Hint;
pub use chain::{Chain, Chains, ChangeHash};
pub use clock::{ChangeId, Frontier, Stamp};
pub use ids::{ActorId, Ids, Uid};
pub use op::{Change, Field, Kind, ListKey, ListName, Member, Op, Placement, Value};
pub use project::{project, Binding, Projection};
pub use review::{Review, ReviewItem};
pub use seq::{Node, PosId, SeqTree, Side};
pub use sign::{PublicKey, Signature, Signer, Verifier};
pub use state::{Entity, GrantWrite, InviteRecord, Malformed, OrSet, Place, Register, State};
pub use undo::Inverse;

use crate::model::Budget;
use crate::rename::SetupKind;

/// The entity kind of a setup table.
pub fn rename_kind(k: SetupKind) -> Kind {
    match k {
        SetupKind::Global => Kind::Global,
        SetupKind::Fringe => Kind::Fringe,
        SetupKind::Group => Kind::Group,
        SetupKind::Unit => Kind::Unit,
        SetupKind::Set => Kind::Set,
        SetupKind::Location => Kind::Location,
        SetupKind::Currency => Kind::Currency,
    }
}

/// Why a change was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogError {
    /// The change doesn't fit the state (it names something that doesn't
    /// exist, or puts an entity where it can't go). It was skipped.
    Malformed { id: ChangeId, reason: String },
    /// A different change with the same actor and seq was applied
    /// before: the actor forked its history.
    Fork { id: ChangeId },
    /// Not one of this actor's own changes, or not applied.
    NotMine { id: ChangeId },
    /// The change goes beyond its author's role (decisions.md, entry 78).
    /// Refused by every app, so it is listed and skipped.
    NotAllowed { id: ChangeId, refusal: Refusal },
    /// The change's signature is missing or doesn't match its author's key
    /// (decisions.md, entry 89). Kept aside and listed.
    Unsigned { id: ChangeId, reason: String },
    /// The change was made after its author was removed, without having
    /// seen the removal (decisions.md, entry 89). Kept aside and listed.
    Removed { id: ChangeId },
    /// A claim of an invite that doesn't stand (decisions.md, entry 97):
    /// `reason` is one of [`invite::why`]. Kept aside and listed.
    Invite { id: ChangeId, reason: String },
    /// The change doesn't follow the changes it should (decisions.md, entry
    /// 104): `reason` is one of [`chain::why`]. Kept aside and listed.
    Chain { id: ChangeId, reason: String },
}

/// Why a change is in [`Log::forks`]: it doesn't pass, and the change with
/// the same number that does was taken in.
pub const FORK_REPLACED: &str =
    "refused, and the change with the same number that passes was taken in";
/// Why a change is in [`Log::forks`]: it doesn't pass, and neither does
/// the other change with its number.
pub const FORK_REFUSED_TOO: &str = "refused, as was the other change with the same number";
/// Why a change is in [`Log::forks`] for now: its number was settled before
/// the changes it depends on arrived; it is weighed again when they do.
pub const FORK_WAITING: &str = "waiting for the changes it depends on";
/// Why two changes with one number that both pass are both left out (a
/// fork): in [`Log::forks`], and with [`refused::FORK`] in the rejected list.
pub const FORK_SECOND: &str =
    "two different changes that both pass claim the same number, so neither was taken in";

/// The prefixes of [`Log::rejected`]'s reasons, so a reader can tell why
/// without parsing sentences.
pub mod refused {
    /// Beyond the author's role.
    pub const NOT_ALLOWED: &str = "not allowed: ";
    /// A signature missing or not matching.
    pub const SIGNATURE: &str = "signature: ";
    /// After the author was removed.
    pub const REMOVED: &str = "removed: ";
    /// A claim of an invite that doesn't stand (decisions.md, entry 97).
    pub const INVITE: &str = "invite: ";
    /// Two changes that both pass claim one number.
    pub const FORK: &str = "fork: ";
    /// A change that doesn't follow the ones it should ([`super::chain`]).
    pub const CHAIN: &str = "chain: ";
    /// A Lamport clock too far above its dependencies' ([`MAX_CLOCK_STEP`]).
    pub const CLOCK: &str = "clock: ";

    /// Whether a change was refused over its clock, which what else has
    /// arrived decides.
    pub(super) fn by_clock(why: &str) -> bool {
        why.starts_with(CLOCK) || why.strip_prefix(INVITE) == Some(super::invite::why::LAMPORT)
    }
}

/// How far a change's Lamport clock may be above the highest clock among the
/// changes in its `deps`. An honest app's change is one above: its `deps` is
/// its whole frontier, and each actor's clock rises with its sequence. A
/// change beyond this is refused before its clock is counted, so one change
/// from the folder can't push every later clock toward the integer limit.
pub const MAX_CLOCK_STEP: u64 = 1 << 20;

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LogError::Malformed { id, reason } => write!(f, "change {id} is malformed: {reason}"),
            LogError::Fork { id } => {
                write!(f, "change {id} differs from the one already applied")
            }
            LogError::NotMine { id } => write!(f, "change {id} is not one of this actor's"),
            LogError::NotAllowed { id, refusal } => {
                write!(f, "change {id} is not allowed: {}", refusal.reason)
            }
            LogError::Unsigned { id, reason } => {
                write!(f, "change {id} isn't signed properly: {reason}")
            }
            LogError::Removed { id } => {
                write!(f, "change {id} was made after its author was removed")
            }
            LogError::Invite { id, reason } => {
                write!(f, "change {id} doesn't take up its invite: {reason}")
            }
            LogError::Chain { id, reason } => {
                write!(f, "change {id} is out of place: {reason}")
            }
        }
    }
}

impl std::error::Error for LogError {}

/// What happened to a change handed to [`Log::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Applied, with how many pending changes it unblocked.
    Applied { unblocked: usize },
    /// Held until the changes it depends on arrive.
    Pending,
    /// Already applied; nothing to do.
    Duplicate,
}

/// One actor's log: the folded state, every change applied (in order),
/// changes waiting for their dependencies, and changes refused.
#[derive(Clone)]
pub struct Log {
    actor: ActorId,
    ids: Ids,
    state: State,
    changes: BTreeMap<ChangeId, Change>,
    order: Vec<ChangeId>,
    frontier: Frontier,
    pending: Vec<Change>,
    rejected: Vec<(Change, String)>,
    /// Every change taken in (applied or refused), in the order taken: what
    /// a fold starts again from.
    received: Vec<ChangeId>,
    /// The changes that judge changes which never saw them.
    bounds: Bounds,
    /// This computer's key, when it signs (decisions.md, entry 89).
    signer: Option<Arc<dyn Signer>>,
    /// What checks signatures; without it a change that needs one is kept
    /// aside.
    verifier: Option<Arc<dyn Verifier>>,
    /// How many times everything was folded again.
    folds: u64,
    /// Changes that claimed a number already taken by another change of
    /// the same actor: a forgery that lost its place to the real change, or
    /// two different changes that both pass (a fork, which signing makes
    /// impossible without the key). Listed loudly, never applied.
    forks: Vec<(Change, String)>,
    /// The owner's key as this computer first saw it (docs/research/
    /// owner-key.md, part 2): a different key in the owner's name is
    /// refused here, whatever the folder holds.
    owner_key_pin: Option<PublicKey>,
    /// The highest Lamport clock of any change taken in, refused ones
    /// included: what this actor's next change must be above (a claim is
    /// checked against every change in its `deps`, decisions.md entry 97).
    seen_lamport: u64,
    /// While [`Log::apply_all`] runs: a contest waits for one fold at the end
    /// instead of folding everything for each claim.
    holding_folds: bool,
    /// A contest is waiting for that fold.
    fold_due: bool,
    /// Every change taken in, by number and hash (decisions.md, entry 104).
    chains: Chains,
    /// The hash of each change applied.
    hashes: BTreeMap<ChangeId, ChangeHash>,
    /// What [`Log::last_signed`] found last for each actor, and as of when.
    #[allow(clippy::type_complexity)]
    signed: RefCell<BTreeMap<ActorId, ((ActorId, u64, u64, u64), Option<ChangeHash>)>>,
    /// While everything is folded again: every change is in `chains` already.
    folding: bool,
    /// Never chains this actor's changes ([`Log::write_unchained`]).
    unchained: bool,
}

impl fmt::Debug for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Log")
            .field("actor", &self.actor)
            .field("changes", &self.order.len())
            .field("frontier", &self.frontier)
            .field("pending", &self.pending.len())
            .field("rejected", &self.rejected.len())
            .field("signs", &self.signer.is_some())
            .finish()
    }
}

/// Which of one person's changes a change names, one a number
/// (decisions.md, entry 104).
struct Picks<'a> {
    log: &'a Log,
    /// Who names them.
    by: ActorId,
    who: ActorId,
    /// What `who` signs with.
    key: Option<PublicKey>,
    /// `who`'s changes that aren't in effect, by number. One refused over its
    /// clock isn't among them: another change's could let it in.
    out: BTreeMap<u64, Vec<&'a Change>>,
    /// What `by`'s changes lead to, and the owner's, once it is needed.
    named: OnceCell<[BTreeMap<u64, ChangeHash>; 2]>,
}

impl<'a> Picks<'a> {
    fn new(log: &'a Log, by: ActorId, who: ActorId, key: Option<PublicKey>) -> Picks<'a> {
        let mut out: BTreeMap<u64, Vec<&Change>> = BTreeMap::new();
        for (c, why) in log.rejected.iter().chain(&log.forks) {
            if c.actor == who && !refused::by_clock(why) {
                out.entry(c.seq).or_default().push(c);
            }
        }
        Picks {
            log,
            by,
            who,
            key,
            out,
            named: OnceCell::new(),
        }
    }

    /// The change named under number `seq`: the one in effect; else the one
    /// `who` signed, and of several the one that `by`'s earlier changes lead
    /// to, or else the owner's, or none; else, with `unsigned`, the only one
    /// that is neither signed nor chained.
    fn at(&self, seq: u64, unsigned: bool) -> Option<ChangeHash> {
        let id = ChangeId {
            actor: self.who,
            seq,
        };
        if let Some(c) = self.log.changes.get(&id) {
            let hash = self.log.hashes.get(&id).copied();
            return hash.filter(|_| unsigned || c.sig.is_some());
        }
        let verifier = self.log.verifier.as_ref()?;
        let out = || self.out.get(&seq).into_iter().flatten();
        let signed: BTreeSet<ChangeHash> = out()
            .filter(|c| self.key.is_some_and(|k| verifier.verify(&k, c)))
            .map(|c| verifier.hash(c))
            .collect();
        let only = |set: &BTreeSet<ChangeHash>| set.first().copied().filter(|_| set.len() == 1);
        match signed.len() {
            0 if unsigned => only(
                &out()
                    .filter(|c| c.sig.is_none() && c.chain.is_none())
                    .map(|c| verifier.hash(c))
                    .collect(),
            ),
            0 => None,
            1 => only(&signed),
            _ => self
                .named
                .get_or_init(|| {
                    let owner = self.log.state.owner().unwrap_or(self.by);
                    [self.named_by(self.by), self.named_by(owner)]
                })
                .iter()
                .find_map(|n| n.get(&seq).copied().filter(|h| signed.contains(h))),
        }
    }

    /// What `by`'s changes lead to of `who`'s: at each number, the hash the
    /// first of them that gets there leads to.
    fn named_by(&self, by: ActorId) -> BTreeMap<u64, ChangeHash> {
        let log = self.log;
        let key = log.key_signing(by);
        let theirs = |c: &&Change| {
            log.changes.get(&c.id()) == Some(*c)
                || (log.verifier.as_ref()).is_some_and(|v| key.is_some_and(|k| v.verify(&k, c)))
        };
        let mut own: Vec<&Change> = log
            .all_taken()
            .filter(|c| c.actor == by && c.chain.is_some())
            .filter(theirs)
            .collect();
        own.sort_by_key(|c| c.seq);
        let mut out = BTreeMap::new();
        let mut followed = BTreeSet::new();
        for chain in own.iter().filter_map(|c| c.chain.as_ref()) {
            let last = if self.who == by {
                chain.prev
            } else {
                chain.heads.get(&self.who).copied()
            };
            let runs = chain.saw.get(&self.who).into_iter().flatten();
            for (end, from) in runs.map(|r| (r.end, r.from)).chain(last.map(|h| (h, 1))) {
                for (seq, hash) in log.chains.follow(self.who, from, u64::MAX, end) {
                    out.entry(seq).or_insert(hash);
                    // Where a change leads is the same each time.
                    if from == 1 && !followed.insert(hash) {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Every change named, numbered `upto` at most, as runs. With `chained`,
    /// only chained ones.
    fn runs(&self, upto: u64, chained: bool) -> Vec<chain::Run> {
        let chains = &self.log.chains;
        let mut picks: BTreeMap<u64, ChangeHash> = chains
            .numbers(self.who, upto)
            .filter_map(|seq| Some((seq, self.at(seq, !chained)?)))
            .collect();
        if chained {
            let id = |seq| ChangeId {
                actor: self.who,
                seq,
            };
            picks.retain(|seq, hash| chains.chained(id(*seq), *hash));
        }
        let mut out = Vec::new();
        while let Some((at, end)) = picks.pop_last() {
            let mut from = at;
            for (seq, hash) in chains.follow(self.who, 1, at, end).skip(1) {
                // Another change was picked there, or none.
                if picks.get(&seq) != Some(&hash) {
                    break;
                }
                picks.remove(&seq);
                from = seq;
            }
            out.push(chain::Run { end, from });
        }
        out
    }
}

impl Log {
    /// An empty log for `actor`.
    pub fn new(actor: ActorId, ids: Ids) -> Log {
        Log {
            actor,
            ids,
            state: State::new(),
            changes: BTreeMap::new(),
            order: Vec::new(),
            frontier: Frontier::new(),
            pending: Vec::new(),
            rejected: Vec::new(),
            received: Vec::new(),
            bounds: Bounds::default(),
            signer: None,
            verifier: None,
            folds: 0,
            forks: Vec::new(),
            owner_key_pin: None,
            seen_lamport: 0,
            holding_folds: false,
            fold_due: false,
            chains: Chains::default(),
            hashes: BTreeMap::new(),
            signed: RefCell::default(),
            folding: false,
            unchained: false,
        }
    }

    /// Remembers `key` as the owner's (docs/research/owner-key.md, part 2):
    /// from now on a change by the owner that publishes a different key, or
    /// is signed with one, is kept aside on this computer. Set before the
    /// log is read; the app keeps the key outside the shared folder.
    pub fn pin_owner_key(&mut self, key: PublicKey) {
        self.owner_key_pin = Some(key);
    }

    /// The owner's key this computer remembers, when it does.
    pub fn owner_key_pin(&self) -> Option<PublicKey> {
        self.owner_key_pin
    }

    /// A key in the owner's name, other than the one this computer
    /// remembers, that the folder tried to bring in (and this log kept
    /// aside): the owner's key changed. Nothing is recorded here then.
    pub fn owner_key_changed(&self) -> Option<PublicKey> {
        let pin = self.owner_key_pin?;
        let owner = self.state.owner()?;
        self.rejected
            .iter()
            .chain(self.forks.iter())
            .filter(|(c, _)| c.actor == owner)
            .filter_map(|(c, _)| c.key())
            .find(|k| *k != pin)
    }

    /// Changes that claimed a number another change of the same actor has:
    /// a refused change that a valid one took the place of, or a second
    /// valid change at a number already applied (a fork). Never applied.
    pub fn forks(&self) -> &[(Change, String)] {
        &self.forks
    }

    /// The key published in this actor's name, when it isn't this
    /// computer's own (decisions.md, entry 89): someone else put a key in
    /// for it. This actor then signs nothing and records nothing.
    pub fn key_conflict(&self) -> Option<PublicKey> {
        let mine = self.signer.as_ref()?.public();
        self.state
            .key_of(self.actor)
            .map(|(k, _)| k)
            .filter(|k| *k != mine)
    }

    /// How many times the log has folded everything again because a change
    /// arrived that judged changes applied before it (a removal, the
    /// owner's first role or key): a reader's cue that changes it had may
    /// have been left out since.
    pub fn folds(&self) -> u64 {
        self.folds
    }

    /// Checks signatures with `verifier` from now on.
    pub fn set_verifier(&mut self, verifier: Arc<dyn Verifier>) {
        self.verifier = Some(verifier);
        // What was taken in before there was anything to hash with.
        let taken: Vec<Change> = self
            .changes
            .values()
            .chain(self.rejected.iter().chain(&self.forks).map(|(c, _)| c))
            .cloned()
            .collect();
        for c in taken {
            if let (Some(hash), true) = (self.note_hash(&c), self.changes.get(&c.id()) == Some(&c))
            {
                self.hashes.insert(c.id(), hash);
            }
        }
    }

    /// Signs this actor's changes with `signer` from now on, publishing its
    /// key with the first change that needs it.
    pub fn set_signer(&mut self, signer: Arc<dyn Signer>) {
        self.signer = Some(signer);
    }

    /// Writes this actor's changes as an app from before the chain does
    /// (Method Budget 0.10.0 and older), for tests of budgets they wrote.
    #[doc(hidden)]
    pub fn write_unchained(&mut self) {
        self.unchained = true;
    }

    /// This computer's public key, when it has one.
    pub fn signer_key(&self) -> Option<PublicKey> {
        self.signer.as_ref().map(|s| s.public())
    }

    /// A log whose first change (the genesis) creates everything in
    /// `budget`, by `actor`.
    pub fn adopt(actor: ActorId, ids: Ids, budget: &Budget, label: &str, time: &str) -> Log {
        let mut log = Log::new(actor, ids);
        let empty = Projection::empty();
        log.record(&empty, budget, &[], label, time)
            .expect("the first change always fits an empty state");
        log
    }

    pub fn actor(&self) -> ActorId {
        self.actor
    }

    /// Names the budget's first change before anything is applied (the
    /// log folder's `budget.json` records it): its actor owns the budget,
    /// and a change that hasn't seen it is refused, whatever order the
    /// changes arrive in (decisions.md, entry 78).
    pub fn set_genesis(&mut self, genesis: ChangeId) {
        self.state.set_genesis(genesis);
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Everything applied so far.
    pub fn frontier(&self) -> &Frontier {
        &self.frontier
    }

    /// The highest Lamport clock taken in (applied or refused): this
    /// actor's next change has one more.
    pub fn lamport(&self) -> u64 {
        self.state.lamport().max(self.seen_lamport)
    }

    /// This actor's last sequence number.
    pub fn own_seq(&self) -> u64 {
        self.frontier.get(&self.actor)
    }

    /// The changes applied, in the order they were applied.
    pub fn changes(&self) -> impl Iterator<Item = &Change> {
        self.order.iter().filter_map(|id| self.changes.get(id))
    }

    pub fn change(&self, id: ChangeId) -> Option<&Change> {
        self.changes.get(&id)
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Applied changes outside `frontier`: what a peer at that frontier is
    /// missing, in applied order.
    pub fn since(&self, frontier: &Frontier) -> Vec<&Change> {
        self.changes()
            .filter(|c| !frontier.includes(c.id()))
            .collect()
    }

    /// This actor's own changes with a seq above `seq`, in order: those
    /// applied and those refused (refused after the fact: a removal that
    /// arrived later), so the folder never has a gap in its sequence.
    pub fn own_after(&self, seq: u64) -> Vec<&Change> {
        let mut out: Vec<&Change> = self
            .changes()
            .chain(self.rejected.iter().map(|(c, _)| c))
            .filter(|c| c.actor == self.actor && c.seq > seq)
            .collect();
        out.sort_by_key(|c| c.seq);
        out.dedup_by_key(|c| c.seq);
        out
    }

    /// Changes waiting for their dependencies.
    pub fn pending(&self) -> &[Change] {
        &self.pending
    }

    /// Changes refused, with why.
    pub fn rejected(&self) -> &[(Change, String)] {
        &self.rejected
    }

    /// The budget as it stands, its binding, and what to review.
    pub fn project(&self) -> Projection {
        let mut p = project(&self.state);
        self.concurrency_reviews(&mut p);
        p
    }

    /// Records an edit: the ops that take `before` (the current
    /// projection) to `after` become a change by this actor, applied at
    /// once. `None` when nothing changed. Fails only on a capture bug (an
    /// op the state refuses), which leaves the log untouched.
    pub fn record(
        &mut self,
        before: &Projection,
        after: &Budget,
        hints: &[Hint],
        label: &str,
        time: &str,
    ) -> Result<Option<ChangeId>, LogError> {
        let seq = self.own_seq() + 1;
        let lamport = self.lamport().saturating_add(1);
        let ops = capture::capture(
            &self.state,
            before,
            after,
            hints,
            &mut self.ids,
            self.actor,
            seq,
            lamport,
        );
        if ops.is_empty() {
            return Ok(None);
        }
        let change = self.sealed(
            true,
            Change {
                actor: self.actor,
                seq,
                deps: self.frontier.clone(),
                lamport,
                time: time.to_string(),
                label: label.to_string(),
                ops,
                chain: None,
                sig: None,
            },
        );
        self.check_own(&change)?;
        let id = change.id();
        // Checked just above, so this cannot refuse it.
        let _ = self.apply_now(change);
        Ok(Some(id))
    }

    /// Whether this actor's next change should publish its key: it signs,
    /// has no key in the log yet, and signing has started (or this is the
    /// owner, and roles exist or this change gives the first).
    fn wants_key(&self, change: &Change) -> bool {
        self.signer.is_some()
            && self.state.key_of(self.actor).is_none()
            && (self.bounds.signing.is_some()
                || (self.state.owner() == Some(self.actor)
                    && (self.roles_started() || change.grants())))
    }

    /// One of this actor's own changes, made ready to apply: its key added
    /// when it publishes one (as the last op, so no op's stamp moves), and
    /// chained and signed when this actor signs. `starts`: whether this
    /// change may be the budget's first chained one (decisions.md, entry
    /// 104). A key, a name or a seal the app adds by itself isn't, so opening
    /// a budget from before the chain leaves it readable by older apps.
    fn sealed(&self, starts: bool, mut change: Change) -> Change {
        let Some(signer) = &self.signer else {
            return change;
        };
        if self.key_conflict().is_some() {
            // Never sign as an actor whose published key isn't ours.
            return change;
        }
        if change.key().is_none() && self.wants_key(&change) {
            change.ops.push(Op::Key {
                key: signer.public(),
            });
        }
        if self.state.key_of(self.actor).is_some() || change.key().is_some() {
            change.sig = None;
            if !self.unchained && (starts || self.chains.any()) {
                change.chain = self.chain_for(&change, signer.public());
            }
            change.sig = Some(signer.sign(&change));
        }
        change
    }

    /// What `change`, signed with `key`, names by hash, as this log took
    /// things in. None without anything to hash with.
    #[doc(hidden)]
    pub fn chain_for(&self, change: &Change, key: PublicKey) -> Option<Chain> {
        self.verifier.as_ref()?;
        let by = change.actor;
        let others = || change.deps.0.iter().filter(move |(a, _)| **a != by);
        let mut saw = BTreeMap::new();
        for op in &change.ops {
            let invites: Vec<Uid> = match op {
                Op::Revoke { actor } => {
                    let key = self.key_signing(*actor);
                    for who in self.programs_of(*actor, key) {
                        let upto = change.deps.get(&who);
                        saw.insert(who, Picks::new(self, by, who, key).runs(upto, false));
                    }
                    self.invites_by(*actor)
                }
                Op::CancelInvite { invite } => vec![*invite],
                _ => Vec::new(),
            };
            self.saw_claims(by, &invites, &mut saw);
        }
        // The owner's first role judges what everyone chained before it.
        if self.state.owner() == Some(by) && self.bounds.roles.is_none() && change.grants() {
            for (who, upto) in others() {
                let key = self.key_signing(*who);
                saw.entry(*who)
                    .or_insert_with(|| Picks::new(self, by, *who, key).runs(*upto, true));
            }
        }
        Some(Chain {
            prev: self.last_signed(by, by, change.seq.saturating_sub(1), Some(key)),
            heads: others()
                .filter_map(|(a, s)| Some((*a, self.last_signed(by, *a, *s, None)?)))
                .collect(),
            saw,
        })
    }

    /// Every change taken in: in effect, refused or one of a fork.
    fn all_taken(&self) -> impl Iterator<Item = &Change> {
        let out = self.rejected.iter().chain(&self.forks);
        self.changes.values().chain(out.map(|(c, _)| c))
    }

    /// `person` and their programs: every actor with a change saying it
    /// writes for them, signed with their key, in effect or not.
    fn programs_of(&self, person: ActorId, key: Option<PublicKey>) -> BTreeSet<ActorId> {
        let mut out = BTreeSet::from([person]);
        if let (Some(key), Some(verifier)) = (key, &self.verifier) {
            out.extend(
                self.all_taken()
                    .filter(|c| {
                        c.ops
                            .iter()
                            .any(|op| matches!(op, Op::ActsFor { person: p } if *p == person))
                    })
                    .filter(|c| verifier.verify(&key, c))
                    .map(|c| c.actor),
            );
        }
        out.extend(
            self.state
                .links()
                .keys()
                .filter(|a| self.person_of(**a) == person),
        );
        out
    }

    /// The invites `person`, or a program of theirs, made.
    fn invites_by(&self, person: ActorId) -> Vec<Uid> {
        self.state
            .invites()
            .values()
            .filter(|r| access::person_at(&self.state, r.by, &r.deps) == person)
            .map(|r| r.id)
            .collect()
    }

    /// Adds the claims of `invites` this log has, by actors not in `saw`.
    fn saw_claims(
        &self,
        by: ActorId,
        invites: &[Uid],
        saw: &mut BTreeMap<ActorId, Vec<chain::Run>>,
    ) {
        let claims: BTreeSet<ChangeId> = self
            .all_taken()
            .filter(|c| c.claim().is_some_and(|(i, _)| invites.contains(&i)))
            .map(Change::id)
            .filter(|id| !saw.contains_key(&id.actor))
            .collect();
        for id in claims {
            let picks = Picks::new(self, by, id.actor, self.key_signing(id.actor));
            if let Some(end) = picks.at(id.seq, false) {
                let run = chain::Run { end, from: id.seq };
                saw.entry(id.actor).or_default().push(run);
            }
        }
    }

    /// The key `actor`'s changes are signed with: the one published in their
    /// name, or while that change is out, the one it published.
    fn key_signing(&self, actor: ActorId) -> Option<PublicKey> {
        if let Some((key, _)) = self.state.key_of(actor) {
            return Some(key);
        }
        let verifier = self.verifier.as_ref()?;
        let mut keys: Vec<(u64, PublicKey)> = self
            .rejected
            .iter()
            .chain(&self.forks)
            .filter(|(c, _)| c.actor == actor)
            .filter_map(|(c, _)| Some((c, c.key()?)))
            .filter(|(c, k)| verifier.verify(k, c))
            .map(|(c, k)| (c.seq, k))
            .collect();
        keys.sort();
        let (seq, key) = *keys.first()?;
        keys.iter()
            .all(|(s, k)| *s != seq || *k == key)
            .then_some(key)
    }

    /// The last change `actor` signed, numbered `upto` at most, with `key`
    /// (none: the key they sign with), as a change by `by` names it. In effect
    /// or not: that can turn, and what a change names must not turn with it.
    fn last_signed(
        &self,
        by: ActorId,
        actor: ActorId,
        upto: u64,
        key: Option<PublicKey>,
    ) -> Option<ChangeHash> {
        // The usual case, at no cost: the number's change is in effect.
        let id = ChangeId { actor, seq: upto };
        if self.changes.get(&id).is_some_and(|c| c.sig.is_some()) {
            return self.hashes.get(&id).copied();
        }
        let at = (by, upto, self.chains.count(actor), self.folds);
        let cached = self.signed.borrow().get(&actor).copied();
        if let Some((_, hash)) = cached.filter(|(a, _)| *a == at) {
            return hash;
        }
        let key = key.or_else(|| self.key_signing(actor));
        let hash = key.and_then(|key| {
            let picks = Picks::new(self, by, actor, Some(key));
            self.chains
                .numbers(actor, upto)
                .find_map(|seq| picks.at(seq, false))
        });
        self.signed.borrow_mut().insert(actor, (at, hash));
        hash
    }

    /// `change`'s hash, with the change counted among those taken in.
    fn note_hash(&mut self, change: &Change) -> Option<ChangeHash> {
        if self.folding {
            if let Some(hash) = self.chains.only(change.id()) {
                return Some(hash);
            }
        }
        let hash = self.verifier.as_ref()?.hash(change);
        self.chains.add(change, hash);
        Some(hash)
    }

    /// The chain rules (decisions.md, entry 104; [`chain`]).
    fn check_chain(&self, change: &Change, hash: Option<ChangeHash>) -> Result<(), &'static str> {
        if self.bounds.displaced(&self.chains, change, hash) {
            return Err(chain::why::DISPLACED);
        }
        if self.bounds.must_chain(change) {
            return Err(chain::why::MISSING);
        }
        let Some(c) = &change.chain else {
            return Ok(());
        };
        if change.sig.is_none() {
            return Err(chain::why::UNSIGNED);
        }
        if c.heads
            .keys()
            .any(|a| *a == change.actor || change.deps.get(a) == 0)
        {
            return Err(chain::why::MALFORMED);
        }
        Ok(())
    }

    /// Checks one of this actor's own changes before it is applied: it
    /// must fit the state, be signed when it must, and fit this person's
    /// role. Nothing is recorded when it doesn't.
    fn check_own(&self, change: &Change) -> Result<(), LogError> {
        if self.key_conflict().is_some() {
            return Err(LogError::Unsigned {
                id: change.id(),
                reason: sign::why::KEY_TAKEN.to_string(),
            });
        }
        if self.owner_key_changed().is_some() {
            return Err(LogError::Unsigned {
                id: change.id(),
                reason: sign::why::OWNER_KEY_CHANGED.to_string(),
            });
        }
        // Its number is above every one anybody has seen of this actor's, so
        // no judgement of it turns on its hash.
        self.judge(change, None).map_err(|b| b.1)
    }

    /// Every check a change passes before it is applied, in order: it fits
    /// the state, its signature (decisions.md, entry 89), the changes it
    /// follows (entry 104; `hash` is its own), its author wasn't
    /// removed before it, and its author's role. The reason for the
    /// rejected list and the error, when it doesn't.
    fn judge(
        &self,
        change: &Change,
        hash: Option<ChangeHash>,
    ) -> Result<(), Box<(String, LogError)>> {
        let id = change.id();
        if let Err(m) = self.state.check(change) {
            let reason = m.to_string();
            return Err(Box::new((
                reason.clone(),
                LogError::Malformed { id, reason },
            )));
        }
        if let Err(why) = self.check_signature(change) {
            return Err(Box::new((
                format!("{}{why}", refused::SIGNATURE),
                LogError::Unsigned {
                    id,
                    reason: why.to_string(),
                },
            )));
        }
        if let Err(why) = self.check_chain(change, hash) {
            return Err(Box::new((
                format!("{}{why}", refused::CHAIN),
                LogError::Chain {
                    id,
                    reason: why.to_string(),
                },
            )));
        }
        if self
            .bounds
            .removed(&self.state, &self.chains, change, hash)
            .is_some()
        {
            return Err(Box::new((
                format!(
                    "{}made after its author was removed, without having seen it",
                    refused::REMOVED
                ),
                LogError::Removed { id },
            )));
        }
        if change.claim().is_some() && !self.lamport_after_deps(change) {
            let why = invite::why::LAMPORT;
            return Err(Box::new((
                format!("{}{why}", refused::INVITE),
                LogError::Invite {
                    id,
                    reason: why.to_string(),
                },
            )));
        }
        if let Err(why) = invite::judge(
            &self.state,
            &self.chains,
            &self.bounds,
            change,
            hash,
            self.verifier.as_deref(),
        ) {
            return Err(Box::new((
                format!("{}{why}", refused::INVITE),
                LogError::Invite {
                    id,
                    reason: why.to_string(),
                },
            )));
        }
        access::check_within(&self.state, &self.bounds, change).map_err(|refusal| {
            Box::new((
                format!("{}{}", refused::NOT_ALLOWED, refusal.reason),
                LogError::NotAllowed { id, refusal },
            ))
        })
    }

    /// A change taken in with this id: applied, refused, or one of a fork.
    fn taken(&self, id: ChangeId) -> Option<(&Change, Option<&str>)> {
        if let Some(c) = self.changes.get(&id) {
            return Some((c, None));
        }
        self.rejected
            .iter()
            .chain(self.forks.iter())
            .find(|(c, _)| c.id() == id)
            .map(|(c, why)| (c, Some(why.as_str())))
    }

    /// Whether `change`'s Lamport clock is at most [`MAX_CLOCK_STEP`] above
    /// the highest among its `deps` (a dependency refused for its own clock
    /// doesn't count: its clock was never counted anywhere).
    fn clock_in_step(&self, change: &Change) -> bool {
        let base = change
            .deps
            .0
            .iter()
            .filter(|(_, s)| **s != 0)
            .filter_map(|(a, s)| self.taken(ChangeId { actor: *a, seq: *s }))
            .filter(|(_, why)| !why.is_some_and(|w| w.starts_with(refused::CLOCK)))
            .map(|(c, _)| c.lamport)
            .max()
            .unwrap_or(0);
        change.lamport <= base.saturating_add(MAX_CLOCK_STEP)
    }

    /// Whether `change`'s Lamport clock is above that of every change in its
    /// `deps`, as this log took them in (applied or refused). Checked for
    /// claims only (decisions.md, entry 97): an honest app's changes before
    /// this version could have a `deps` holding a refused change with a
    /// higher clock than any applied, so older changes may not satisfy it.
    fn lamport_after_deps(&self, change: &Change) -> bool {
        change.deps.0.iter().all(|(a, s)| {
            if *s == 0 {
                return true;
            }
            let id = ChangeId { actor: *a, seq: *s };
            let taken = self.changes.get(&id).map(|c| (c, None)).or_else(|| {
                self.rejected
                    .iter()
                    .find(|(c, _)| c.id() == id)
                    .map(|(c, why)| (c, Some(why.as_str())))
            });
            // A dependency refused for its clock was never counted, so a
            // claim needn't be above it (`clock_in_step`).
            taken.is_none_or(|(c, why)| {
                why.is_some_and(|w| w.starts_with(refused::CLOCK)) || change.lamport > c.lamport
            })
        })
    }

    /// The signature rules (decisions.md, entry 89; [`sign`]).
    fn check_signature(&self, change: &Change) -> Result<(), &'static str> {
        let actor = change.actor;
        let published = change.key();
        let had = self.state.key_of(actor);
        // The same key again, chained, is no second key: whoever wrote it had
        // the first out, for a removal since undone, say (entry 104).
        let again = change.chain.is_some() && published == had.map(|(k, _)| k);
        if published.is_some() && had.is_some() && !again {
            return Err(sign::why::TWO_KEYS);
        }
        // A key in the owner's name other than the one this computer
        // remembers (docs/research/owner-key.md, part 2).
        if let (Some(pin), Some(owner)) = (self.owner_key_pin, self.state.owner()) {
            let owners = published.or(had.map(|(k, _)| k));
            if actor == owner && owners.is_some_and(|k| k != pin) {
                return Err(sign::why::OWNER_KEY_CHANGED);
            }
        }
        if !self.bounds.must_sign(&self.state, change) {
            return match change.sig {
                Some(_) => Err(sign::why::NO_KEY),
                None => Ok(()),
            };
        }
        let Some(key) = published.or(had.map(|(k, _)| k)) else {
            return Err(sign::why::MISSING);
        };
        if change.sig.is_none() {
            return Err(sign::why::MISSING);
        }
        let Some(verifier) = &self.verifier else {
            return Err(sign::why::CANT_CHECK);
        };
        if !verifier.verify(&key, change) {
            return Err(sign::why::MISMATCH);
        }
        // A program signs with its person's key, which must be in the log
        // where the program writes from.
        let person = access::person_of_change(&self.state, change);
        let says_whose = change.ops.iter().any(|op| matches!(op, Op::ActsFor { .. }));
        if person != actor && (says_whose || published.is_some()) {
            match self.state.key_of(person) {
                Some((k, at)) if change.deps.includes(at) => {
                    if k != key {
                        return Err(sign::why::NOT_PERSONS_KEY);
                    }
                }
                _ => return Err(sign::why::PERSON_HAS_NO_KEY),
            }
        }
        Ok(())
    }

    /// Records a change made of `ops` by this actor (an undo, a change
    /// built by a tool).
    fn record_ops(&mut self, ops: Vec<Op>, label: &str, time: &str) -> Result<ChangeId, LogError> {
        self.record_sealed(true, ops, label, time)
    }

    /// [`Log::record_ops`] for what the app adds by itself, which never
    /// starts the chain ([`Log::sealed`]).
    fn record_upkeep(
        &mut self,
        ops: Vec<Op>,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_sealed(false, ops, label, time)
    }

    fn record_sealed(
        &mut self,
        starts: bool,
        ops: Vec<Op>,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        let change = self.sealed(
            starts,
            Change {
                actor: self.actor,
                seq: self.own_seq() + 1,
                deps: self.frontier.clone(),
                lamport: self.lamport().saturating_add(1),
                time: time.to_string(),
                label: label.to_string(),
                ops,
                chain: None,
                sig: None,
            },
        );
        self.check_own(&change)?;
        let id = change.id();
        let _ = self.apply_now(change);
        Ok(id)
    }

    /// Applies a change from any actor (this one's own, read back from
    /// disk, included). Out-of-order changes wait in [`Log::pending`]
    /// until what they depend on has arrived; a change that doesn't fit
    /// is refused and listed in [`Log::rejected`].
    pub fn apply(&mut self, change: Change) -> Result<Applied, LogError> {
        let id = change.id();
        if self.frontier.includes(id) {
            let result = self.contest(change);
            self.catch_up();
            return result;
        }
        if !self.ready(&change) {
            // Two different changes with one number may both wait; the
            // first taken holds the place and the other contests it.
            if !self.pending.contains(&change) {
                self.pending.push(change);
            }
            return Ok(Applied::Pending);
        }
        let result = self.apply_now(change);
        let unblocked = self.catch_up();
        result.map(|()| Applied::Applied { unblocked })
    }

    /// Applies many changes at once, as one read of the folder does, and says
    /// what happened to each, in the order given. The result is the one
    /// [`Log::apply`] reaches change by change, but the numbers contested
    /// along the way wait and are settled together at the end, so planting
    /// many forgeries doesn't cost a reader a fold each. That is one fold when
    /// the read brings every claim's dependencies; a fold that lets a waiting
    /// change go on can find another claim and fold again, so this is the
    /// usual cost and not a limit.
    pub fn apply_all(
        &mut self,
        changes: Vec<Change>,
    ) -> Vec<(ChangeId, Result<Applied, LogError>)> {
        let folds = self.folds;
        self.holding_folds = true;
        let mut results: Vec<(Change, Result<Applied, LogError>)> = changes
            .into_iter()
            .map(|change| {
                let result = self.apply(change.clone());
                (change, result)
            })
            .collect();
        while std::mem::take(&mut self.fold_due) {
            self.refold();
            self.catch_up();
        }
        self.holding_folds = false;
        // What a fold settled replaces what was said before it.
        if self.folds != folds {
            let claims: BTreeMap<ChangeId, Vec<&(Change, String)>> =
                self.forks.iter().fold(BTreeMap::new(), |mut all, fork| {
                    all.entry(fork.0.id()).or_insert_with(Vec::new).push(fork);
                    all
                });
            let claim = |c: &Change| {
                claims
                    .get(&c.id())
                    .and_then(|forks| forks.iter().find(|(f, _)| f == c))
                    .map(|(_, why)| why.as_str())
            };
            for (change, result) in &mut results {
                if matches!(result, Ok(Applied::Duplicate)) {
                    continue;
                }
                // Each change counts for itself now: one a change released
                // earlier is said here too, so it isn't counted twice.
                if self.changes.get(&change.id()) == Some(&*change) {
                    *result = Ok(Applied::Applied { unblocked: 0 });
                } else if let Some(why) = claim(change) {
                    *result = if why == FORK_SECOND {
                        Err(LogError::Fork { id: change.id() })
                    } else {
                        Ok(Applied::Duplicate)
                    };
                }
            }
        }
        results
            .into_iter()
            .map(|(change, result)| (change.id(), result))
            .collect()
    }

    /// A change whose number this log has already taken. The same change is
    /// a duplicate. A different one is kept with the other changes that
    /// claim that number and everything is folded again, where the fold
    /// settles the number the same way whatever order they came in: the one
    /// change that passes is taken in and the others listed in
    /// [`Log::forks`]; when none passes, the number is refused; when more
    /// than one passes (a fork, which signing makes impossible without the
    /// key), none is taken in and all are listed.
    fn contest(&mut self, change: Change) -> Result<Applied, LogError> {
        let id = change.id();
        let known = self.changes.get(&id) == Some(&change)
            || self.rejected.iter().any(|(c, _)| *c == change)
            || self.forks.iter().any(|(c, _)| *c == change);
        if known {
            return Ok(Applied::Duplicate);
        }
        self.note_hash(&change);
        self.forks.push((change.clone(), String::new()));
        if self.holding_folds {
            self.fold_due = true;
            return Ok(Applied::Pending);
        }
        self.refold();
        if self.changes.get(&id) == Some(&change) {
            Ok(Applied::Applied { unblocked: 0 })
        } else if self
            .forks
            .iter()
            .any(|(c, why)| *c == change && why == FORK_SECOND)
        {
            Err(LogError::Fork { id })
        } else {
            Ok(Applied::Duplicate)
        }
    }

    /// Takes `first` in the fold, or whichever of it and the other changes
    /// claiming its number (`others`) passes; see [`Log::contest`].
    fn take_contested(&mut self, first: Change, others: Vec<Change>) -> bool {
        if others.is_empty() {
            return self.take(first, false).is_ok();
        }
        let mut all = vec![first];
        all.extend(others);
        let hashes: Vec<Option<ChangeHash>> = all.iter().map(|c| self.note_hash(c)).collect();
        let passing: Vec<usize> = (0..all.len())
            .filter(|i| self.judge(&all[*i], hashes[*i]).is_ok())
            .collect();
        match passing.as_slice() {
            [one] => {
                let winner = all.remove(*one);
                for c in all {
                    self.forks.push((c, FORK_REPLACED.into()));
                }
                self.take(winner, false).is_ok()
            }
            [] => {
                let first = all.remove(0);
                for c in all {
                    self.forks.push((c, FORK_REFUSED_TOO.into()));
                }
                self.take(first, false).is_ok()
            }
            _ => {
                let first = all.remove(0);
                for c in all {
                    self.forks.push((c, FORK_SECOND.into()));
                }
                self.frontier.advance(first.actor, first.seq);
                self.received.push(first.id());
                self.rejected
                    .push((first, format!("{}{FORK_SECOND}", refused::FORK)));
                false
            }
        }
    }

    /// Folds again when a claim on a settled number now has what it depends
    /// on, so it is weighed with the others as if it had come in time.
    fn settle_waiting_claims(&mut self) {
        let due = self
            .forks
            .iter()
            .any(|(c, why)| why == FORK_WAITING && self.frontier.covers(&c.deps));
        if due && self.holding_folds {
            self.fold_due = true;
        } else if due {
            self.refold();
        }
    }

    fn ready(&self, change: &Change) -> bool {
        change.seq == self.frontier.get(&change.actor) + 1 && self.frontier.covers(&change.deps)
    }

    fn apply_now(&mut self, change: Change) -> Result<(), LogError> {
        self.take(change, true)
    }

    /// Applies or refuses one change whose dependencies are in. With
    /// `refold`, a change that adds a bound judging changes already applied
    /// differently makes the log fold everything again.
    fn take(&mut self, change: Change, refold: bool) -> Result<(), LogError> {
        let id = change.id();
        // The number is seen even when the change is refused: the author's
        // next change follows it, and this actor's next `deps` names it.
        // Every computer refuses the same changes, so naming one is harmless.
        self.frontier.advance(change.actor, change.seq);
        self.received.push(id);
        let hash = self.note_hash(&change);
        if !self.clock_in_step(&change) {
            let reason = format!(
                "{}more than {MAX_CLOCK_STEP} above its dependencies",
                refused::CLOCK
            );
            self.rejected.push((change, reason.clone()));
            return Err(LogError::Malformed { id, reason });
        }
        self.seen_lamport = self.seen_lamport.max(change.lamport);
        if let Err(b) = self.judge(&change, hash) {
            let (reason, e) = *b;
            self.rejected.push((change, reason));
            return Err(e);
        }
        self.state.apply(&change);
        self.order.push(id);
        let mut bounds = self.bounds.clone();
        bounds.note(&self.state, &change);
        if let Some(hash) = hash {
            self.hashes.insert(id, hash);
        }
        self.changes.insert(id, change);
        if bounds != self.bounds && refold {
            let old = std::mem::replace(&mut self.bounds, bounds);
            let judged_again = self.order.iter().any(|c| {
                *c != id
                    && self.changes.get(c).is_some_and(|c| {
                        access::Bounds::changes_verdict(
                            &self.state,
                            &self.chains,
                            &self.bounds,
                            &old,
                            c,
                            self.hashes.get(&c.id()).copied(),
                        )
                    })
            });
            // A removal may settle a fork: the change its author had seen
            // stands (decisions.md, entry 104).
            let settles = self.forks.iter().any(|(_, why)| why == FORK_SECOND);
            if judged_again || (settles && !self.holding_folds) {
                self.refold();
            } else if settles {
                self.fold_due = true;
            }
        } else if refold {
            self.bounds = bounds;
        }
        Ok(())
    }

    /// Folds every change taken in again from an empty state, in the order
    /// they were taken, judged with the bounds known now, until the bounds
    /// the fold ends with are the ones it was judged with (a removal can be
    /// undone by its author's own removal). Rare: only when a change arrives
    /// that judges changes applied before it.
    fn refold(&mut self) {
        self.folds += 1;
        self.fold_due = false;
        self.folding = true;
        self.fold_until_settled();
        self.folding = false;
    }

    fn fold_until_settled(&mut self) {
        for _ in 0..16 {
            let mut taken: BTreeMap<ChangeId, Change> = std::mem::take(&mut self.changes);
            for (c, _) in std::mem::take(&mut self.rejected) {
                taken.entry(c.id()).or_insert(c);
            }
            let received = std::mem::take(&mut self.received);
            let genesis = self.state.genesis();
            self.state = State::new();
            if let Some(g) = genesis {
                self.state.set_genesis(g);
            }
            self.order.clear();
            self.hashes.clear();
            self.frontier = Frontier::new();
            let mut fresh = Bounds::default();
            // In the order taken, each once its dependencies are in again (a
            // change that took a refused one's place may depend on later ones).
            let mut waiting: Vec<Change> = received
                .into_iter()
                .filter_map(|id| taken.remove(&id))
                .collect();
            // Every change that claimed a number another has, considered
            // again with the others when that number comes up.
            let mut others: Vec<Change> = std::mem::take(&mut self.forks)
                .into_iter()
                .map(|(c, _)| c)
                .collect();
            let mut claimed: BTreeSet<ChangeId> = others.iter().map(Change::id).collect();
            // Claims not ready when their number was settled.
            let mut unplaced: Vec<Change> = Vec::new();
            loop {
                // Every ready change whose number nobody else claims.
                let mut progress = false;
                let mut rest = Vec::new();
                for c in waiting {
                    if !claimed.contains(&c.id()) && self.ready(&c) {
                        let id = c.id();
                        if self.take(c, false).is_ok() {
                            let c = self.changes.get(&id).expect("just applied");
                            fresh.note(&self.state, c);
                        }
                        progress = true;
                    } else {
                        rest.push(c);
                    }
                }
                waiting = rest;
                if progress {
                    continue;
                }
                // Then the lowest claimed number with a claim ready, settled
                // among all its claims ready by now: decided only once nothing
                // else can go on, so the same claims are there in any order.
                let Some(id) = waiting
                    .iter()
                    .chain(others.iter())
                    .filter(|c| claimed.contains(&c.id()) && self.ready(c))
                    .map(Change::id)
                    .min()
                else {
                    break;
                };
                claimed.remove(&id);
                let mut claims: Vec<Change> = Vec::new();
                let (mine, rest): (Vec<Change>, Vec<Change>) =
                    waiting.into_iter().partition(|c| c.id() == id);
                waiting = rest;
                claims.extend(mine);
                let (mine, rest): (Vec<Change>, Vec<Change>) = std::mem::take(&mut others)
                    .into_iter()
                    .partition(|c| c.id() == id);
                others = rest;
                claims.extend(mine);
                let (ready, late): (Vec<Change>, Vec<Change>) =
                    claims.into_iter().partition(|c| self.ready(c));
                unplaced.extend(late);
                let mut ready = ready.into_iter();
                let first = ready.next().expect("a claim is ready");
                if self.take_contested(first, ready.collect()) {
                    let c = self.changes.get(&id).expect("just applied");
                    fresh.note(&self.state, c);
                }
            }
            for c in waiting {
                if !self.pending.contains(&c) {
                    self.pending.push(c);
                }
            }
            // Claims not placed: still waiting for changes that haven't
            // arrived (settled again when they do), or needing their own
            // number's other claim to have been taken in (refused).
            for c in others.into_iter().chain(unplaced) {
                let why = if self.frontier.covers(&c.deps) {
                    FORK_REFUSED_TOO
                } else {
                    FORK_WAITING
                };
                self.forks.push((c, why.into()));
            }
            if fresh == self.bounds {
                return;
            }
            self.bounds = fresh;
        }
    }

    /// Takes in what was waiting and can go on now, until nothing more can:
    /// a fold may let more of it.
    fn catch_up(&mut self) -> usize {
        let mut applied = 0;
        loop {
            let folds = self.folds;
            applied += self.drain_pending();
            self.settle_waiting_claims();
            if self.folds == folds {
                return applied;
            }
        }
    }

    fn drain_pending(&mut self) -> usize {
        let mut applied = 0;
        loop {
            // A waiting change whose number was taken meanwhile contests it.
            if let Some(i) = self
                .pending
                .iter()
                .position(|c| self.frontier.includes(c.id()))
            {
                let change = self.pending.remove(i);
                if matches!(self.contest(change), Ok(Applied::Applied { .. })) {
                    applied += 1;
                }
                continue;
            }
            let Some(i) = self.pending.iter().position(|c| self.ready(c)) else {
                return applied;
            };
            let change = self.pending.remove(i);
            // A refused change is already listed; keep draining.
            let _ = self.apply_now(change);
            applied += 1;
        }
    }

    /// The ops that would undo this actor's change `id` now, and what
    /// would be skipped. Nothing is recorded.
    pub fn inverse(&self, id: ChangeId) -> Result<Inverse, LogError> {
        let change = self
            .changes
            .get(&id)
            .filter(|c| c.actor == self.actor)
            .ok_or(LogError::NotMine { id })?;
        let p = project(&self.state);
        let describe = |uid: Uid| project::describe(&self.state, &p.binding, uid);
        Ok(undo::inverse(&self.state, change, &describe))
    }

    /// Undoes this actor's change `id`: records a new change that puts
    /// back its previous values where they are still current. Returns the
    /// new change (none when nothing could be put back) and the skips.
    pub fn undo(
        &mut self,
        id: ChangeId,
        time: &str,
    ) -> Result<(Option<ChangeId>, Inverse), LogError> {
        let inv = self.inverse(id)?;
        if inv.ops.is_empty() {
            return Ok((None, inv));
        }
        let label = format!(
            "Undo: {}",
            self.changes
                .get(&id)
                .map(|c| c.label.as_str())
                .unwrap_or("")
        );
        let new = self.record_ops(inv.ops.clone(), &label, time)?;
        Ok((Some(new), inv))
    }

    /// Records one write by this actor: `field` of `entity` set to
    /// `value` (a person picking a value back from the history, or the
    /// one that lost to a concurrent write). `None` when the entity is
    /// unknown.
    pub fn set_field(
        &mut self,
        entity: Uid,
        field: Field,
        value: Value,
        label: &str,
        time: &str,
    ) -> Result<Option<ChangeId>, LogError> {
        if self.state.entity(entity).is_none() {
            return Ok(None);
        }
        let ops = vec![Op::Set {
            entity,
            field,
            value,
        }];
        self.record_ops(ops, label, time).map(Some)
    }

    // Roles (decisions.md, entry 78)

    /// Gives `actor` a role, as a change by this actor. Refused unless
    /// this actor sets roles and may give this one.
    pub fn grant(
        &mut self,
        actor: ActorId,
        role: Role,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.grant_tied(actor, role, None, label, time)
    }

    /// [`Log::grant`], tied to `key` (decisions.md, entry 103): the role
    /// holds only while that is the key published in `actor`'s name.
    pub fn grant_tied(
        &mut self,
        actor: ActorId,
        role: Role,
        key: Option<PublicKey>,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_ops(vec![Op::Grant { actor, role, key }], label, time)
    }

    /// Writes this actor's name and color as a signed change of its own
    /// (decisions.md, entry 103), the name in [`profile::normal_name`]
    /// form. `None` when the log already says so.
    pub fn set_profile(
        &mut self,
        name: &str,
        color: &str,
        label: &str,
        time: &str,
    ) -> Result<Option<ChangeId>, LogError> {
        let name = profile::normal_name(name);
        let color = if profile::COLORS.contains(&color) {
            color
        } else {
            "slate"
        };
        if self.state.profile_of(self.actor) == Some(&(name.clone(), color.to_string())) {
            return Ok(None);
        }
        self.record_upkeep(
            vec![Op::Profile {
                name,
                color: color.to_string(),
            }],
            label,
            time,
        )
        .map(Some)
    }

    /// `actor`'s signed name and color, if it has written one.
    pub fn profile_of(&self, actor: ActorId) -> Option<&(String, String)> {
        self.state.profile_of(actor)
    }

    /// The key `actor`'s current role is tied to, if any (decisions.md,
    /// entry 103): `None` for no role, or a role from before roles were
    /// tied to keys.
    pub fn role_key(&self, actor: ActorId) -> Option<PublicKey> {
        self.state
            .grants()
            .get(&actor)
            .and_then(|r| access::grant_write_at(r, &self.frontier))
            .and_then(|w| w.key)
    }

    /// Removes `actor` (decisions.md, entry 89): a change by this actor
    /// that makes them read only and keeps aside their changes this actor
    /// hasn't seen. Refused unless this actor may set their role.
    pub fn revoke(
        &mut self,
        actor: ActorId,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_ops(vec![Op::Revoke { actor }], label, time)
    }

    /// Publishes this computer's key now, as a change of its own, when it
    /// should have one in the log and hasn't (signing has started, or this
    /// is the owner of a budget with roles). `None` when there is nothing
    /// to publish.
    pub fn publish_key(&mut self, label: &str, time: &str) -> Result<Option<ChangeId>, LogError> {
        let probe = Change {
            actor: self.actor,
            seq: 0,
            deps: Frontier::new(),
            lamport: 0,
            time: String::new(),
            label: String::new(),
            ops: Vec::new(),
            chain: None,
            sig: None,
        };
        if !self.wants_key(&probe) {
            return Ok(None);
        }
        self.record_upkeep(Vec::new(), label, time).map(Some)
    }

    /// Publishes this computer's key now, whatever the budget's roles: the
    /// change a budget started again begins with after its genesis (docs/
    /// research/owner-key.md, part 1). The owner's first key starts signing.
    /// `None` when there is no key to publish or one is in already.
    pub fn publish_key_now(
        &mut self,
        label: &str,
        time: &str,
    ) -> Result<Option<ChangeId>, LogError> {
        let Some(signer) = &self.signer else {
            return Ok(None);
        };
        if self.state.key_of(self.actor).is_some() {
            return Ok(None);
        }
        let key = signer.public();
        self.record_ops(vec![Op::Key { key }], label, time)
            .map(Some)
    }

    /// `actor`'s published key.
    pub fn key_of(&self, actor: ActorId) -> Option<PublicKey> {
        self.state.key_of(actor).map(|(k, _)| k)
    }

    /// Whether signing has started for this budget: the owner's key is in
    /// the log.
    pub fn signing_started(&self) -> bool {
        self.bounds.signing.is_some()
    }

    /// Whether `actor` (a person) was removed and not given a role since.
    pub fn removed(&self, actor: ActorId) -> bool {
        self.state
            .grants()
            .get(&actor)
            .and_then(|r| access::grant_write_at(r, &self.frontier))
            .is_some_and(|w| w.removed)
    }

    /// The bounds the log judges with (the owner's first role and key, and
    /// every removal).
    pub fn bounds(&self) -> &Bounds {
        &self.bounds
    }

    /// Who started sharing.
    pub fn owner(&self) -> Option<ActorId> {
        self.state.owner()
    }

    /// `actor`'s role now, as this log knows it.
    pub fn role_of(&self, actor: ActorId) -> Role {
        access::role_at(&self.state, actor, &self.frontier)
    }

    /// Whether the owner has given anyone a role: from then on, someone
    /// without one reads only.
    pub fn roles_started(&self) -> bool {
        access::started(&self.state, &self.frontier)
    }

    /// Everyone given a role, with the current one.
    pub fn members(&self) -> Vec<(ActorId, Role)> {
        self.state
            .grants()
            .keys()
            .map(|a| (*a, self.role_of(*a)))
            .collect()
    }

    // Invites (decisions.md, entry 97)

    /// Invites someone new, as a change by this actor: whoever presents the
    /// secret whose public key is `key` gets `role`, once, until `expires`
    /// (RFC 3339). Refused unless this actor may give that role to a
    /// newcomer. `id` is fresh and random.
    pub fn invite(
        &mut self,
        id: Uid,
        role: Role,
        expires: &str,
        key: PublicKey,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        let op = Op::Invite {
            id,
            role,
            expires: expires.to_string(),
            key,
        };
        self.record_ops(vec![op], label, time)
    }

    /// Takes up invite `invite` as this actor: `proof` is the invite key's
    /// signature of [`invite::claim_message`] for this actor. This actor's
    /// key goes in the same change when it has none in the log yet. Refused
    /// with why ([`LogError::Invite`]) when the claim wouldn't stand.
    pub fn claim(
        &mut self,
        invite: Uid,
        proof: Signature,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_ops(vec![Op::Claim { invite, proof }], label, time)
    }

    /// Cancels invite `invite`, as a change by this actor: claims this
    /// computer hasn't seen are refused everywhere. Refused unless this
    /// actor made it or may give its role.
    pub fn cancel_invite(
        &mut self,
        invite: Uid,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_ops(vec![Op::CancelInvite { invite }], label, time)
    }

    /// Seals invites this actor may cancel (decisions.md, entry 97): one
    /// whose claim is in, so no other claim made outside what this computer
    /// has seen can take its place, and one unused past its expiry by this
    /// computer's clock (`now`, seconds since 1970 UTC). One cancel per
    /// invite, none when one is in already. Returns the cancels recorded.
    pub fn seal_invites(&mut self, now: i64, time: &str) -> Vec<ChangeId> {
        let role = self.role_of(self.actor);
        let me = self.person_of(self.actor);
        let due: Vec<Uid> = self
            .state
            .invites()
            .values()
            .filter(|r| r.cancelled.is_none())
            .filter(|r| {
                r.claimed.is_some()
                    || invite::rfc3339_secs(&r.expires).is_none_or(|until| now > until)
            })
            .filter(|r| {
                access::person_at(&self.state, r.by, &r.deps) == me
                    || (role.sets_roles() && may_give(&role, &Role::ReadOnly, &r.role))
            })
            .map(|r| r.id)
            .collect();
        let mut out = Vec::new();
        for id in due {
            let label = if self
                .state
                .invites()
                .get(&id)
                .is_some_and(|r| r.claimed.is_some())
            {
                "Sealed a used invite"
            } else {
                "Sealed an expired invite"
            };
            let ops = vec![Op::CancelInvite { invite: id }];
            if let Ok(c) = self.record_upkeep(ops, label, time) {
                out.push(c);
            }
        }
        out
    }

    /// The person who joined through invite `invite`, when its claim is in.
    pub fn invite_claimant(&self, invite: Uid) -> Option<ActorId> {
        self.state
            .invites()
            .get(&invite)
            .and_then(|r| r.claimed)
            .map(|c| c.actor)
    }

    /// Says, as a change by this actor, that it writes for `person` (a
    /// command line or agent with an actor of its own; decisions.md, entry
    /// 78). Refused once this actor writes for someone.
    pub fn acts_for(
        &mut self,
        person: ActorId,
        label: &str,
        time: &str,
    ) -> Result<ChangeId, LogError> {
        self.record_ops(vec![Op::ActsFor { person }], label, time)
    }

    /// The person `actor` writes for, or `actor` itself.
    pub fn person_of(&self, actor: ActorId) -> ActorId {
        access::person_at(&self.state, actor, &self.frontier)
    }

    /// The applied changes from the `from`th one on, in applied order
    /// (what arrived since the log had `from` changes).
    pub fn changes_from(&self, from: usize) -> impl Iterator<Item = &Change> {
        self.order
            .iter()
            .skip(from)
            .filter_map(|id| self.changes.get(id))
    }

    /// Every write to one field of an entity, oldest first: who set it,
    /// when (its change's time), and to what.
    pub fn blame(&self, entity: Uid, field: Field) -> Vec<(Stamp, String, Value)> {
        let Some(e) = self.state.entity(entity) else {
            return Vec::new();
        };
        let Some(reg) = e.fields.get(&field) else {
            return Vec::new();
        };
        reg.history()
            .iter()
            .map(|(s, v)| {
                let time = self
                    .changes
                    .get(&s.change())
                    .map(|c| c.time.clone())
                    .unwrap_or_default();
                (*s, time, v.clone())
            })
            .collect()
    }

    /// Review items that need the changes' dependencies: values that lost
    /// to a concurrent write, moves that lost, deletes that won over
    /// concurrent edits.
    fn concurrency_reviews(&self, p: &mut Projection) {
        let deps = |s: Stamp| self.changes.get(&s.change()).map(|c| &c.deps);
        // The loser's change is unknown to the winner: neither saw the other.
        let concurrent = |winner: Stamp, loser: Stamp| -> bool {
            winner.change() != loser.change()
                && deps(winner).is_some_and(|d| !d.includes(loser.change()))
                && deps(loser).is_some_and(|d| !d.includes(winner.change()))
        };
        let mut items = Vec::new();
        for (uid, e) in self.state.entities() {
            if *uid == Uid::ROOT && e.fields.is_empty() {
                continue;
            }
            let live = p.binding.keys.contains_key(uid) || *uid == Uid::ROOT;
            if live {
                for (field, reg) in &e.fields {
                    let (ws, wv) = reg.current();
                    let lost: Vec<(Stamp, Value)> = reg
                        .losers()
                        .iter()
                        .filter(|(ls, _)| concurrent(*ws, *ls))
                        .cloned()
                        .collect();
                    if !lost.is_empty() {
                        items.push(Review::Overwritten {
                            entity: *uid,
                            field: *field,
                            kept: (*ws, wv.clone()),
                            lost,
                        });
                    }
                }
                if let Some(reg) = &e.place {
                    let ws = reg.stamp();
                    let lost: Vec<Stamp> = reg
                        .losers()
                        .iter()
                        .map(|(s, _)| *s)
                        .filter(|ls| concurrent(ws, *ls))
                        .collect();
                    if !lost.is_empty() {
                        items.push(Review::MovedTwice {
                            entity: *uid,
                            kept: ws,
                            lost,
                        });
                    }
                }
            } else if e.is_deleted() {
                let ds = e.deleted.stamp();
                let edits: Vec<Stamp> = e
                    .fields
                    .values()
                    .flat_map(|r| r.history().iter().map(|(s, _)| *s))
                    .chain(
                        e.place
                            .iter()
                            .flat_map(|r| r.history().iter().map(|(s, _)| *s)),
                    )
                    .filter(|s| concurrent(ds, *s))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                if !edits.is_empty() {
                    items.push(Review::DeletedWhileEdited {
                        entity: *uid,
                        deleted: ds,
                        edits,
                    });
                }
            }
        }
        for review in items {
            let sentence = project::sentence_for(&self.state, &p.binding, &review);
            p.review.push(ReviewItem { review, sentence });
        }
    }
}
