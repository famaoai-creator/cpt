//! A program that uses another extension's: what each registration declares, and which
//! provider a use has now — or the one reason it has none (`docs/development/notes/capability-use-concept.md`).
//!
//! The host reads the registrations, whether the person accepted each, and whether a
//! program is the one pinned. Nothing here chooses for the person: two providers are an
//! answer (`ambiguous`), and a provider that cannot be used is never replaced by another.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most contracts a registration may provide, and the most uses it may declare.
pub const MAX_DECLARED: usize = 32;
/// The most words of a provider's command, and the longest of them.
pub const MAX_COMMAND: usize = 32;
pub const MAX_WORD: usize = 1000;
/// The longest `why`: a kit's requirement and a program's use alike.
pub const MAX_WHY: usize = 200;

/// How much something is needed (a kit's definition type, a program's use).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Need {
    Required,
    Optional,
}

/// `[cpt.provides."<contract>"]`: the program that keeps the contract.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Provide {
    /// An absolute program and its fixed arguments.
    pub command: Vec<String>,
    pub sha256: String,
}

/// `[cpt.uses.<name>]`: the person lets this program use whoever keeps the contract.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Use {
    pub contract: String,
    pub need: Need,
    #[serde(default)]
    pub why: Option<String>,
    /// The extension to use, when more than one keeps the contract.
    #[serde(default)]
    pub provider: Option<String>,
    /// The same for one compartment, before `provider`.
    #[serde(default)]
    pub provider_for: BTreeMap<String, String>,
}

/// One extension's registration, as far as this goes.
#[derive(Debug, Clone, Copy)]
pub struct Registration<'a> {
    pub name: &'a str,
    pub scopes: &'a [String],
    /// Whether the person accepted the file as it is.
    pub accepted: bool,
    pub provides: &'a BTreeMap<String, Provide>,
    pub uses: &'a BTreeMap<String, Use>,
}

/// Whether a use can be had, or why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The program's registration, or its provider's, waits for the person.
    NotAccepted,
    /// The program does not declare this use.
    NotDeclared,
    /// No extension declares the contract (or the one named does not).
    Absent,
    /// The program, or every provider, is not for this compartment.
    OutOfScope,
    /// More than one provider, and none is named.
    Ambiguous,
    /// The provider's program is not the one pinned, or is not there.
    Changed,
    Ready,
}

/// What came of a use in one compartment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer<'a> {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub need: Option<Need>,
    /// The provider, once it is settled which one it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'a str>,
    /// Those to name one of ([`State::Ambiguous`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<&'a str>,
    /// The registrations that wait for the person: the one meant, or, when no provider is
    /// found, every one (it may be the provider, being changed).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<&'a str>,
    /// What is wrong with the program ([`State::Changed`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How to run it ([`State::Ready`]).
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub run: Option<&'a Provide>,
}

/// Whether `scopes` hold compartment `c` (`"*"`: every compartment).
pub fn covers(scopes: &[String], c: &str) -> bool {
    scopes.iter().any(|s| s == "*" || s == c)
}

/// What use `name` of `consumer` has in `compartment`, of the registrations `all`. `pin`
/// says whether a provider's program is the one pinned, and is asked of the settled one only.
///
/// The provider is settled from what is declared before it is checked: were those that
/// cannot be used now left out first, another would take its place unseen.
pub fn resolve<'a>(
    all: &[Registration<'a>],
    consumer: &Registration<'a>,
    name: &str,
    compartment: &str,
    pin: impl FnOnce(&Provide) -> Result<(), String>,
) -> Answer<'a> {
    let mut answer =
        Answer { state: State::NotAccepted, contract: None, need: None, provider: None, candidates: Vec::new(), pending: Vec::new(), reason: None, run: None };
    let wanted = consumer.uses.get(name);
    // Said also of a file that waits: a required use is not taken for one there is no word of.
    answer.contract = wanted.map(|w| w.contract.as_str());
    answer.need = wanted.map(|w| w.need);
    if !consumer.accepted {
        answer.pending.push(consumer.name);
        return answer;
    }
    let Some(wanted) = wanted else { return Answer { state: State::NotDeclared, ..answer } };
    let named = wanted.provider_for.get(compartment).or(wanted.provider.as_ref());
    let declared: Vec<(&Registration<'a>, &'a Provide)> = all
        .iter()
        .filter(|r| r.name != consumer.name && named.is_none_or(|n| n == r.name))
        .filter_map(|r| Some((r, r.provides.get(&wanted.contract)?)))
        .collect();
    if declared.is_empty() {
        answer.pending = all.iter().filter(|r| !r.accepted).map(|r| r.name).collect();
        return Answer { state: State::Absent, ..answer };
    }
    let here: Vec<_> = declared.into_iter().filter(|(r, _)| covers(consumer.scopes, compartment) && covers(r.scopes, compartment)).collect();
    let (provider, provide) = match here.as_slice() {
        [] => return Answer { state: State::OutOfScope, ..answer },
        [one] => *one,
        many => return Answer { state: State::Ambiguous, candidates: many.iter().map(|(r, _)| r.name).collect(), ..answer },
    };
    answer.provider = Some(provider.name);
    if !provider.accepted {
        answer.pending.push(provider.name);
        return answer;
    }
    match pin(provide) {
        Err(reason) => Answer { state: State::Changed, reason: Some(reason), ..answer },
        Ok(()) => Answer { state: State::Ready, run: Some(provide), ..answer },
    }
}

/// Those of `edges` (who uses, who provides) that come back to themselves: A uses B, which
/// uses A, and each call would start the next.
pub fn in_a_ring<'a>(edges: &BTreeSet<(&'a str, &'a str)>) -> BTreeSet<&'a str> {
    let from = |a: &str| edges.iter().filter(move |(x, _)| *x == a).map(|(_, y)| *y).collect::<Vec<_>>();
    edges
        .iter()
        .map(|(start, _)| *start)
        .filter(|start| {
            let (mut seen, mut next) = (BTreeSet::new(), from(start));
            while let Some(n) = next.pop() {
                if seen.insert(n) {
                    next.extend(from(n));
                }
            }
            seen.contains(start)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT: &str = "cpt.transcribe/1";

    struct Ext {
        name: &'static str,
        scopes: Vec<String>,
        accepted: bool,
        provides: BTreeMap<String, Provide>,
        uses: BTreeMap<String, Use>,
    }

    impl Ext {
        fn new(name: &'static str, scopes: &[&str]) -> Ext {
            Ext { name, scopes: scopes.iter().map(|s| s.to_string()).collect(), accepted: true, provides: BTreeMap::new(), uses: BTreeMap::new() }
        }
        fn provider(name: &'static str, scopes: &[&str]) -> Ext {
            let provide = Provide { command: vec![format!("/{name}")], sha256: "a".repeat(64) };
            Ext { provides: [(CONTRACT.to_owned(), provide)].into(), ..Ext::new(name, scopes) }
        }
        fn consumer(provider: Option<&str>) -> Ext {
            let wanted = Use {
                contract: CONTRACT.into(),
                need: Need::Optional,
                why: None,
                provider: provider.map(str::to_owned),
                provider_for: [("b".to_owned(), "cloud".to_owned())].into(),
            };
            Ext { uses: [("transcribe".to_owned(), wanted)].into(), ..Ext::new("meeting", &["a", "b"]) }
        }
        fn as_registration(&self) -> Registration<'_> {
            Registration { name: self.name, scopes: &self.scopes, accepted: self.accepted, provides: &self.provides, uses: &self.uses }
        }
    }

    /// The state in compartment `c`, and the provider settled on.
    fn ask(exts: &[Ext], c: &str) -> (State, Option<String>) {
        let all: Vec<_> = exts.iter().map(Ext::as_registration).collect();
        let a = resolve(&all, &all[0], "transcribe", c, |p| if p.command[0] == "/broken" { Err("not it".into()) } else { Ok(()) });
        assert_eq!(a.run.is_some(), a.state == State::Ready, "only a ready one says how to run it");
        (a.state, a.provider.map(str::to_owned))
    }

    #[test]
    fn each_reason_is_told_apart() {
        let consumer = || Ext::consumer(None);
        let voice = |scopes: &[&str]| Ext::provider("voice", scopes);
        assert_eq!(ask(&[consumer(), voice(&["a"])], "a"), (State::Ready, Some("voice".into())));
        assert_eq!(ask(&[consumer(), voice(&["*"])], "a").0, State::Ready);
        assert_eq!(ask(&[Ext { accepted: false, ..consumer() }, voice(&["a"])], "a"), (State::NotAccepted, None));
        assert_eq!(ask(&[Ext::new("meeting", &["a"]), voice(&["a"])], "a").0, State::NotDeclared);
        assert_eq!(ask(&[consumer(), Ext::new("voice", &["a"])], "a").0, State::Absent);
        assert_eq!(ask(&[consumer(), voice(&["b"])], "a").0, State::OutOfScope);
        assert_eq!(ask(&[consumer(), voice(&["*"])], "c").0, State::OutOfScope, "the program's own scopes count too");
        assert_eq!(ask(&[consumer(), voice(&["a"]), Ext::provider("cloud", &["*"])], "a").0, State::Ambiguous);
        assert_eq!(ask(&[consumer(), Ext { accepted: false, ..voice(&["a"]) }], "a"), (State::NotAccepted, Some("voice".into())));
        assert_eq!(ask(&[consumer(), Ext::provider("broken", &["a"])], "a"), (State::Changed, Some("broken".into())));
    }

    #[test]
    fn a_provider_that_cannot_be_used_is_not_replaced_by_another() {
        let both = |provider| [Ext::consumer(provider), Ext::provider("voice", &["a"]), Ext::provider("cloud", &["*"])];
        let mut exts = both(None);
        exts[1].accepted = false;
        assert_eq!(ask(&exts, "a").0, State::Ambiguous, "not the one that happens to be accepted");
        let mut exts = both(Some("voice"));
        assert_eq!(ask(&exts, "a"), (State::Ready, Some("voice".into())));
        exts[1].accepted = false;
        assert_eq!(ask(&exts, "a"), (State::NotAccepted, Some("voice".into())));
        exts[1].provides.clear();
        assert_eq!(ask(&exts, "a"), (State::Absent, None));
    }

    #[test]
    fn a_ring_is_found_and_what_only_leads_to_it_is_not_in_it() {
        assert_eq!(in_a_ring(&[("a", "b"), ("b", "c"), ("c", "b"), ("d", "e")].into()), ["b", "c"].into());
        assert!(in_a_ring(&[("a", "b"), ("b", "c"), ("a", "c")].into()).is_empty());
    }

    #[test]
    fn a_compartment_may_have_its_own_provider() {
        let exts = [Ext::consumer(Some("voice")), Ext::provider("voice", &["*"]), Ext::provider("cloud", &["*"])];
        assert_eq!(ask(&exts, "a"), (State::Ready, Some("voice".into())));
        assert_eq!(ask(&exts, "b"), (State::Ready, Some("cloud".into())));
    }

    #[test]
    fn an_absent_provider_names_what_waits_for_the_person() {
        let waiting = Ext { accepted: false, ..Ext::new("voice", &["a"]) };
        let exts = [Ext::consumer(None), waiting];
        let all: Vec<_> = exts.iter().map(Ext::as_registration).collect();
        let a = resolve(&all, &all[0], "transcribe", "a", |_| Ok(()));
        assert_eq!((a.state, a.pending), (State::Absent, vec!["voice"]));
        let exts = [Ext { accepted: false, ..Ext::consumer(None) }];
        let all: Vec<_> = exts.iter().map(Ext::as_registration).collect();
        let a = resolve(&all, &all[0], "transcribe", "a", |_| Ok(()));
        assert_eq!((a.state, a.need), (State::NotAccepted, Some(Need::Optional)), "the need is told all the same");
    }
}
