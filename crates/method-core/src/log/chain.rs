//! Chained changes (decisions.md, entry 104): each signed change names, by
//! hash, the change its author made before it and the last one it had taken
//! in from everyone else.
//!
//! A change is known by its author and number, and `deps` says only numbers.
//! A change that judges changes which never saw it (a removal, a cancelled
//! invite) has to say exactly which ones it had, so a chained one also lists
//! them by hash ([`Chain::saw`]): a different change under one of their
//! numbers was not seen, on every computer, whichever of the two arrives
//! first, and the one the remover had taken in stands.
//!
//! - **What a person signed is named, in effect or not.** Whether a change is
//!   in effect can turn more than once, as removals are made and undone;
//!   whether it is signed with its author's key can't. One that isn't is
//!   never named for theirs.
//! - **Nothing is refused for what it names.** The links only make the list
//!   short: a [`Run`] is a change and the ones it leads to, down to a number.
//!   It stops where the remover's own copy of the chain did.
//! - **One change a number** ([`super::Log`] picks it): the one in effect, or
//!   the only one, or the one the remover, or else the owner, named before.
//! - A run whose end isn't here covers nothing until it arrives.
//!
//! What a hash is made over is `method-format`'s business, like what a
//! signature is ([`super::Verifier::hash`]): the change's line in the file,
//! its signature included.

use std::cell::RefCell;
use std::collections::BTreeMap;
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chain {
    /// The last change its author signed before it: none when it is the
    /// first, where their chain starts.
    pub prev: Option<ChangeHash>,
    /// For each other actor in `deps`, the last change they signed.
    pub heads: BTreeMap<ActorId, ChangeHash>,
    /// In a change that judges others, exactly which of their changes it had,
    /// for each actor it judges.
    pub saw: BTreeMap<ActorId, Vec<Run>>,
}

/// A change and the ones it leads to by [`Chain::prev`], down to a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Run {
    pub end: ChangeHash,
    /// The lowest number in it.
    pub from: u64,
}

/// Why a change doesn't fit the chain, in words for the list of changes
/// kept aside. Each starts the reason after [`super::refused::CHAIN`].
pub mod why {
    pub const MISSING: &str = "it doesn't name the changes before it, and it must in this budget";
    pub const UNSIGNED: &str = "it names the changes before it but isn't signed";
    pub const MALFORMED: &str = "it names a change by someone it hadn't seen";
    pub const DISPLACED: &str = "the owner had seen a different change with its number";
}

/// What a change had seen: numbers, and exactly what when it is chained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Who made it: what they had seen of their own goes by number.
    by: ActorId,
    pub deps: Frontier,
    /// `None` for a change from before the chain: numbers only.
    pub saw: Option<BTreeMap<ActorId, Vec<Run>>>,
}

impl Seen {
    pub fn of(change: &Change) -> Seen {
        Seen {
            by: change.actor,
            deps: change.deps.clone(),
            saw: change.chain.as_ref().map(|c| c.saw.clone()),
        }
    }

    /// Whether it had seen `change`, whose hash is `hash`: by number alone
    /// when this one isn't chained, or there is no hash to go by.
    pub fn saw(&self, chains: &Chains, change: &Change, hash: Option<ChangeHash>) -> bool {
        self.deps.includes(change.id())
            && match (&self.saw, hash) {
                (Some(saw), Some(hash)) if change.actor != self.by => saw
                    .get(&change.actor)
                    .is_some_and(|runs| chains.holds(runs, change, hash)),
                _ => true,
            }
    }

    /// Whether `change` is a chained one with a number this one had seen, by
    /// someone it lists, and isn't the one it had seen there.
    pub fn displaces(&self, chains: &Chains, change: &Change, hash: Option<ChangeHash>) -> bool {
        change.chain.is_some()
            && self
                .saw
                .as_ref()
                .is_some_and(|saw| saw.contains_key(&change.actor))
            && self.deps.includes(change.id())
            && !self.saw(chains, change, hash)
    }
}

/// Every change taken in under each number, applied, refused or one of a
/// fork, with what it links to. It depends only on which changes have
/// arrived, never on their order.
#[derive(Clone, Default)]
pub struct Chains {
    /// Each with whether it is chained, and the one it follows.
    #[allow(clippy::type_complexity)]
    claims: BTreeMap<ChangeId, BTreeMap<ChangeHash, (bool, Option<ChangeHash>)>>,
    /// Runs already followed: the hash at each number.
    #[allow(clippy::type_complexity)]
    traces: RefCell<BTreeMap<(ActorId, Run), BTreeMap<u64, ChangeHash>>>,
    /// Whether any of them is chained.
    any: bool,
    /// How many there are of each actor's.
    counts: BTreeMap<ActorId, u64>,
}

impl Chains {
    pub(super) fn add(&mut self, change: &Change, hash: ChangeHash) {
        let prev = change.chain.as_ref().and_then(|c| c.prev);
        let claims = self.claims.entry(change.id()).or_default();
        if claims
            .insert(hash, (change.chain.is_some(), prev))
            .is_none()
        {
            self.any |= change.chain.is_some();
            *self.counts.entry(change.actor).or_default() += 1;
            self.traces.get_mut().retain(|(a, _), _| *a != change.actor);
        }
    }

    /// The hash of the one change taken in under `id`, when there is only one.
    pub(super) fn only(&self, id: ChangeId) -> Option<ChangeHash> {
        let claims = self.claims.get(&id)?;
        (claims.len() == 1)
            .then(|| claims.keys().next().copied())
            .flatten()
    }

    /// The changes `hash` leads to, itself included, numbered `from` to `to`,
    /// the last first: each one's number and hash.
    pub(super) fn follow(
        &self,
        actor: ActorId,
        from: u64,
        to: u64,
        hash: ChangeHash,
    ) -> impl Iterator<Item = (u64, ChangeHash)> + '_ {
        let id = move |seq| ChangeId { actor, seq };
        let (mut want, mut to) = (Some(hash), to);
        std::iter::from_fn(move || {
            let hash = want.take()?;
            if from.max(1) > to {
                return None;
            }
            let (seq, prev) = self
                .claims
                .range(id(from.max(1))..=id(to))
                .rev()
                .find_map(|(i, c)| c.get(&hash).map(|(_, prev)| (i.seq, *prev)))?;
            want = prev;
            to = seq - 1;
            Some((seq, hash))
        })
    }

    /// Whether `change`, whose hash is `hash`, is in one of `runs` of its
    /// author's.
    fn holds(&self, runs: &[Run], change: &Change, hash: ChangeHash) -> bool {
        let mut traces = self.traces.borrow_mut();
        runs.iter().filter(|r| r.from <= change.seq).any(|run| {
            let at = traces.entry((change.actor, *run)).or_insert_with(|| {
                self.follow(change.actor, run.from, u64::MAX, run.end)
                    .collect()
            });
            at.get(&change.seq) == Some(&hash)
        })
    }

    /// Whether the change `id` whose hash is `hash` is chained.
    pub(super) fn chained(&self, id: ChangeId, hash: ChangeHash) -> bool {
        let claim = self.claims.get(&id).and_then(|c| c.get(&hash));
        claim.is_some_and(|(chained, _)| *chained)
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
}
