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
//! - A head is the hash of the last change of that person's **in effect**
//!   where the author wrote. A number whose change was refused is skipped:
//!   otherwise a forged change, refused everywhere, could stand in the chain
//!   in the place of a real one.
//! - The chain starts at each person's first change that carries one. What
//!   came before it goes by its number, as it did.
//! - A change that should be on the chain but can't be followed to from the
//!   head, because the change between isn't here, isn't on it. It is weighed
//!   again if the missing change arrives.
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// Its author's change before it: none when it is the first in effect.
    pub prev: Option<ChangeHash>,
    /// For each actor in `deps`, the last change of theirs in effect.
    pub heads: BTreeMap<ActorId, ChangeHash>,
}

/// Why a change doesn't follow the chain, in words for the list of changes
/// kept aside. Each starts the reason after [`super::refused::CHAIN`].
pub mod why {
    pub const PREV: &str = "it doesn't follow its author's change before it";
    pub const MISSING: &str = "it doesn't name the change before it, and changes after it do";
    pub const UNSIGNED: &str = "it names the change before it but isn't signed";
    pub const MALFORMED: &str = "it names a change by someone it hadn't seen";
    pub const DISPLACED: &str = "the owner had seen a different change with its number";
}

/// What a change had seen: numbers, and hashes when it is chained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub deps: Frontier,
    /// `None` for a change from before the chain: numbers only.
    pub heads: Option<BTreeMap<ActorId, ChangeHash>>,
}

impl Seen {
    pub fn of(change: &Change) -> Seen {
        Seen {
            deps: change.deps.clone(),
            heads: change.chain.as_ref().map(|c| c.heads.clone()),
        }
    }

    /// Whether it had seen the change `id` whose hash is `hash`: by number
    /// alone when this one isn't chained, or there is no hash to go by.
    pub fn saw(&self, chains: &Chains, id: ChangeId, hash: Option<ChangeHash>) -> bool {
        if !self.deps.includes(id) {
            return false;
        }
        match (&self.heads, hash) {
            (Some(heads), Some(hash)) => {
                let upto = self.deps.get(&id.actor);
                chains.holds(id.actor, upto, heads.get(&id.actor).copied(), id.seq, hash)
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

/// The changes a head leads to.
#[derive(Clone, Default)]
struct Trace {
    on: BTreeMap<u64, ChangeHash>,
    /// Numbers up to this one are from before the chain.
    by_number: u64,
}

/// Every change taken in under each number, applied, refused or one of a
/// fork, with what it links to. It depends only on which changes have
/// arrived, never on their order.
#[derive(Clone, Default)]
pub struct Chains {
    claims: BTreeMap<ChangeId, BTreeMap<ChangeHash, Link>>,
    /// Traces already followed, by actor, number and head.
    #[allow(clippy::type_complexity)]
    traces: RefCell<BTreeMap<(ActorId, u64, Option<ChangeHash>), Trace>>,
}

impl Chains {
    pub(super) fn add(&mut self, change: &Change, hash: ChangeHash) {
        let link = match &change.chain {
            None => Link::Start,
            Some(c) => Link::To(c.prev),
        };
        let claims = self.claims.entry(change.id()).or_default();
        if claims.insert(hash, link).is_none() {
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

    fn trace(&self, actor: ActorId, upto: u64, head: Option<ChangeHash>) -> Trace {
        let mut out = Trace::default();
        let (mut want, mut to) = (head, upto);
        while let Some(hash) = want {
            let Some((seq, link)) = self.find(actor, 1, to, hash) else {
                break;
            };
            out.on.insert(seq, hash);
            to = seq - 1;
            want = match link {
                Link::Start => {
                    out.by_number = to;
                    None
                }
                Link::To(prev) => prev,
            };
        }
        out
    }

    /// Whether `actor`'s change `seq`, whose hash is `hash`, is on the chain
    /// that ends in `head`, at or below the number `upto`.
    fn holds(
        &self,
        actor: ActorId,
        upto: u64,
        head: Option<ChangeHash>,
        seq: u64,
        hash: ChangeHash,
    ) -> bool {
        if seq > upto {
            return false;
        }
        let mut traces = self.traces.borrow_mut();
        let t = traces
            .entry((actor, upto, head))
            .or_insert_with(|| self.trace(actor, upto, head));
        seq <= t.by_number || t.on.get(&seq) == Some(&hash)
    }

    /// Whether `change`, which is chained, follows its author's last change
    /// in effect before it (`last`: its number and hash, and whether it is
    /// chained itself). Between the two there may be refused changes, which
    /// the chain goes through or skips.
    pub(super) fn follows(&self, change: &Change, last: Option<(u64, ChangeHash, bool)>) -> bool {
        let Some(chain) = &change.chain else {
            return false;
        };
        let floor = last.map_or(1, |(s, _, _)| s);
        let (mut want, mut to) = (chain.prev, change.seq.saturating_sub(1));
        loop {
            let Some(hash) = want else {
                return last.is_none();
            };
            let Some((seq, link)) = self.find(change.actor, floor, to, hash) else {
                return false;
            };
            if let Some((s, h, _)) = last.filter(|(s, _, _)| *s == seq) {
                return s == seq && h == hash;
            }
            match link {
                // A refused change from before the chain.
                Link::Start => return last.is_none_or(|(_, _, chained)| !chained),
                Link::To(prev) => {
                    want = prev;
                    to = seq - 1;
                }
            }
        }
    }
}
