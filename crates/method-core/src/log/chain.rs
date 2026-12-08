//! Chained changes (decisions.md, entry 104): each signed change names, by
//! hash, the change its author made before it and the last one it had taken
//! in from everyone else.
//!
//! A change is known by its author and number, and `deps` says only numbers.
//! With the hashes ([`Chain`]), what a change had seen is an exact set: the
//! change each head names, the one that change names before it, and so on.
//! [`Seen::saw`] answers whether one particular change is in that set, and
//! a removal, a cancelled invite and the owner's first role and key are
//! judged with it ([`super::Bounds`]). So a different change under a number
//! the remover had seen is refused on every computer, whichever of the two
//! arrives first, and the one the remover had taken in stands.
//!
//! - What is named is what a person **signed**, in effect or not. Whether a
//!   change is in effect can turn more than once, as removals are made and
//!   undone; whether it is signed with its author's key can't. A change
//!   that isn't is never named, so nothing put under someone's number by
//!   others is ever in their chain.
//! - A change is never refused for which of its author's signed changes it
//!   names. A removal names every end of the removed person's chain it had
//!   ([`Chain::heads`] may hold several), so it covers all it had seen
//!   however that person linked it.
//! - The chain starts at each person's first change that carries one. What
//!   came before it goes by its number, as it did, and only for changes that
//!   aren't chained.
//! - A change that should be on the chain but can't be followed to from a
//!   head, because the change between isn't here, isn't on it. It is weighed
//!   again if the missing change arrives.
//!
//! What a hash is made over is `method-format`'s business, like what a
//! signature is ([`super::Verifier::hash`]): the change's line in the file,
//! its signature included.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::clock::{ChangeId, Frontier};
use super::ids::{hex, unhex, ActorId};
use super::op::Change;

/// The SHA-256 of a change as signed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChangeHash(pub [u8; 32]);

impl ChangeHash {
    /// The 64 hex characters of the hash.
    pub fn hex(&self) -> String {
        hex(&self.0)
    }

    /// Reads 64 hex characters.
    pub fn parse(s: &str) -> Option<ChangeHash> {
        unhex(s)?.try_into().ok().map(ChangeHash)
    }
}

impl fmt::Debug for ChangeHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "hash:{}", self.hex())
    }
}

/// What a chained change names by hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// The last change its author signed before it: none when it is the first.
    pub prev: Option<ChangeHash>,
    /// For each other actor in `deps`, the last change they signed; in a change
    /// that judges others ([`judges`]), every end of their chain.
    pub heads: BTreeMap<ActorId, Vec<ChangeHash>>,
}

/// Why a change doesn't follow the chain, in words for the list of changes
/// kept aside. Each starts the reason after [`super::refused::CHAIN`].
pub mod why {
    pub const PREV: &str = "it follows another change than the one before it";
    pub const MISSING: &str = "it doesn't name the change before it, and changes after it do";
    pub const UNSIGNED: &str = "it names the change before it but isn't signed";
    pub const MALFORMED: &str = "it names a change by someone it hadn't seen";
    pub const DISPLACED: &str = "the owner had seen a different change with its number";
}

/// What a change had seen: numbers, and hashes when it is chained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Who made it: what they had seen of their own goes by number.
    by: ActorId,
    pub deps: Frontier,
    /// `None` for a change from before the chain: numbers only.
    pub heads: Option<BTreeMap<ActorId, Vec<ChangeHash>>>,
}

impl Seen {
    pub fn of(change: &Change) -> Seen {
        Seen {
            by: change.actor,
            deps: change.deps.clone(),
            heads: change.chain.as_ref().map(|c| c.heads.clone()),
        }
    }

    /// Whether it had seen `change`, whose hash is `hash`: by number alone
    /// when this one isn't chained, or there is no hash to go by.
    pub fn saw(&self, chains: &Chains, change: &Change, hash: Option<ChangeHash>) -> bool {
        let id = change.id();
        if !self.deps.includes(id) {
            return false;
        }
        match (&self.heads, hash) {
            (Some(heads), Some(hash)) if id.actor != self.by => {
                let upto = self.deps.get(&id.actor);
                let heads = heads.get(&id.actor).map_or(&[][..], Vec::as_slice);
                chains.holds(upto, heads, change, hash)
            }
            _ => true,
        }
    }
}

/// How a change taken in is linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// Not chained: everything before it goes by its number.
    Start,
    /// Chained, to this one of its author's before it.
    To(Option<ChangeHash>),
}

/// The changes some heads lead to.
#[derive(Clone, Default)]
pub(super) struct Trace {
    on: BTreeMap<u64, BTreeSet<ChangeHash>>,
    /// Changes numbered up to this one are from before the chain.
    by_number: u64,
}

impl Trace {
    pub(super) fn has(&self, seq: u64, hash: ChangeHash, chained: bool) -> bool {
        match self.on.get(&seq) {
            Some(on) => on.contains(&hash),
            None => seq <= self.by_number && !chained,
        }
    }
}

/// Whether `change` judges changes that never saw it ([`super::Bounds`]), so
/// that what it had seen must be named in full.
pub fn judges(change: &Change) -> bool {
    change.grants()
        || change.key().is_some()
        || change
            .ops
            .iter()
            .any(|op| matches!(op, super::Op::CancelInvite { .. }))
}

/// Every change taken in under each number, applied, refused or one of a
/// fork, with what it links to. It depends only on which changes have
/// arrived, never on their order.
#[derive(Clone, Default)]
pub struct Chains {
    claims: BTreeMap<ChangeId, BTreeMap<ChangeHash, Link>>,
    /// Traces already followed, by actor, number and head.
    #[allow(clippy::type_complexity)]
    traces: RefCell<BTreeMap<(ActorId, u64, Vec<ChangeHash>), Trace>>,
    /// Whether any of them is chained.
    any: bool,
    /// How many there are of each actor's.
    counts: BTreeMap<ActorId, u64>,
}

impl Chains {
    pub(super) fn add(&mut self, change: &Change, hash: ChangeHash) {
        let link = match &change.chain {
            None => Link::Start,
            Some(c) => Link::To(c.prev),
        };
        let claims = self.claims.entry(change.id()).or_default();
        if claims.insert(hash, link).is_none() {
            self.any |= link != Link::Start;
            *self.counts.entry(change.actor).or_default() += 1;
            self.traces
                .get_mut()
                .retain(|(a, upto, _), _| *a != change.actor || *upto < change.seq);
        }
    }

    /// The hash of the one change taken in under `id`, when there is only one.
    pub(super) fn only(&self, id: ChangeId) -> Option<ChangeHash> {
        let claims = self.claims.get(&id)?;
        (claims.len() == 1)
            .then(|| claims.keys().next().copied())
            .flatten()
    }

    /// The last change by `actor` numbered `from` to `to` whose hash is `hash`.
    fn find(&self, actor: ActorId, from: u64, to: u64, hash: ChangeHash) -> Option<(u64, Link)> {
        if from > to {
            return None;
        }
        let id = |seq| ChangeId { actor, seq };
        self.claims
            .range(id(from)..=id(to))
            .rev()
            .find_map(|(i, c)| c.get(&hash).map(|l| (i.seq, *l)))
    }

    /// Adds what `head` leads to, at or below the number `upto`, to `out`.
    pub(super) fn follow(&self, actor: ActorId, upto: u64, head: ChangeHash, out: &mut Trace) {
        let (mut want, mut to) = (Some(head), upto);
        while let Some(hash) = want {
            let Some((seq, link)) = self.find(actor, 1, to, hash) else {
                return;
            };
            if !out.on.entry(seq).or_default().insert(hash) {
                return;
            }
            to = seq - 1;
            want = match link {
                Link::To(Some(prev)) => Some(prev),
                Link::Start | Link::To(None) => {
                    out.by_number = out.by_number.max(to);
                    None
                }
            };
        }
    }

    /// Whether `change`, whose hash is `hash`, is on a chain of its author's
    /// that ends in one of `heads`, at or below the number `upto`. With no
    /// head at all, nothing of theirs was signed: the rest goes by number.
    fn holds(&self, upto: u64, heads: &[ChangeHash], change: &Change, hash: ChangeHash) -> bool {
        let mut traces = self.traces.borrow_mut();
        let t = traces
            .entry((change.actor, upto, heads.to_vec()))
            .or_insert_with(|| {
                let mut t = Trace::default();
                if heads.is_empty() {
                    t.by_number = upto;
                }
                for h in heads {
                    self.follow(change.actor, upto, *h, &mut t);
                }
                t
            });
        change.seq <= upto && t.has(change.seq, hash, change.chain.is_some())
    }

    /// Whether a change by `actor` numbered below `seq` has hash `hash`.
    pub(super) fn knows(&self, actor: ActorId, seq: u64, hash: ChangeHash) -> bool {
        self.find(actor, 1, seq.saturating_sub(1), hash).is_some()
    }

    /// Whether `actor`'s change `seq` with hash `hash` is chained.
    pub(super) fn chained(&self, actor: ActorId, seq: u64, hash: ChangeHash) -> bool {
        let id = ChangeId { actor, seq };
        let link = self.claims.get(&id).and_then(|c| c.get(&hash));
        link.is_some_and(|l| *l != Link::Start)
    }

    /// Whether any change taken in is chained.
    pub(super) fn any(&self) -> bool {
        self.any
    }

    /// How many changes of `actor`'s were taken in.
    pub(super) fn count(&self, actor: ActorId) -> u64 {
        self.counts.get(&actor).copied().unwrap_or(0)
    }

    /// The numbers of `actor`'s up to `upto`, highest first.
    pub(super) fn numbers(&self, actor: ActorId, upto: u64) -> impl Iterator<Item = u64> + '_ {
        let id = |seq| ChangeId { actor, seq };
        self.claims
            .range(id(0)..=id(upto))
            .rev()
            .map(|(i, _)| i.seq)
    }

    /// Whether `actor`'s number `seq` was taken by a chained change and by no
    /// other.
    pub(super) fn surely_chained(&self, actor: ActorId, seq: u64) -> bool {
        self.claims
            .get(&ChangeId { actor, seq })
            .is_some_and(|c| c.len() == 1 && c.values().all(|l| *l != Link::Start))
    }
}
