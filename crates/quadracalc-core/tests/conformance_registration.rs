//! Linux-visible guard that every shared conformance scenario in
//! `tests/conformance/mod.rs` is registered in every platform runner
//! (issue #79).
//!
//! `tests/conformance/mod.rs`'s own scenarios are `#[path]`-included by
//! four runners: this crate's own `tests/conformance_tui.rs`,
//! `quadracalc-gtk`'s `tests/conformance_gtk.rs`, `quadracalc-mac`'s
//! `tests/conformance_mac.rs` and `quadracalc-win`'s
//! `tests/conformance_win.rs`. A scenario a runner forgets to call
//! becomes dead code in that runner's test binary, and CI's `-D warnings`
//! turns that into a hard error — but the mac and win runner files are
//! themselves `#![cfg(target_os = …)]`/feature-gated, so the Test stage's
//! Linux plain `cargo test -p quadracalc-core` run never compiles them
//! and so never sees the gap. It only surfaces later, on GitHub's own
//! macOS/Windows CI, after review.
//!
//! This test reads all five files as plain source text with
//! `include_str!` (no `syn`, no regex — the shape it parses is
//! deliberately narrow, see below) and cross-checks names, so the gap is
//! visible here on Linux, before a PR is even opened.
//!
//! What counts as "registered": the literal substring `scenarios::NAME(`
//! somewhere in the runner file — a real call, whether or not the
//! `#[test]` wrapping it carries `#[ignore]` (an ignored test still
//! compiles and still references the scenario, so it carries no dead-code
//! risk; `mac_menu_save_with_no_file_opens_save_as` is exactly this
//! shape). A scenario with no such call anywhere in a runner is a gap,
//! and the gap fails this test unless it's listed in [`EXCLUDED`] with a
//! reason.
//!
//! [`EXCLUDED`] is for a scenario a runner genuinely cannot call at all
//! (not even inside an `#[ignore]`d test) — say because the driver trait
//! bound the scenario needs isn't implemented on that backend. To keep
//! the platform build warning-free without a real call, reference the
//! scenario a different way: a `#[allow(dead_code)]`-free
//! `let _ = scenarios::name;` stub (takes the function item as a value,
//! which counts as a use) or a `#[cfg]` arm that calls it on some other
//! configuration. Either form satisfies the "still referenced" check
//! below; an excluded entry with no call and no such reference at all
//! fails too, naming the runner and scenario, same as an unlisted gap.
//! An excluded entry that *is* registered (a real `scenarios::NAME(`
//! call exists after all) also fails, so the list can't go stale once
//! someone adds the call.
//!
//! One `EXCLUDED` entry exists today (the TUI has no title bar); otherwise every scenario in every runner,
//! including the ones that reach a real native dialog the headless
//! driver can't drive, is registered as an `#[ignore]`d call rather than
//! left out — see `menu_save_with_no_file_opens_save_as`'s own doc in
//! `tests/conformance/mod.rs` for why that shape was chosen over
//! exclusion wherever it's possible to compile the call at all.

use std::collections::BTreeSet;

/// Deliberate gaps: `(runner file name, scenario name, reason)`. Checked
/// two ways — see this file's own module doc above — so this list can
/// neither go stale (an entry that becomes registered fails) nor paper
/// over a silent dead-code risk (an entry with no reference at all
/// fails).
const EXCLUDED: &[(&str, &str, &str)] = &[
    (
        "conformance_tui.rs",
        "title_bar_icon_row_undoes_an_edit",
        "a terminal has no client-side title bar row to hold the icon buttons",
    ),
    (
        "conformance_tui.rs",
        "title_bar_keyboard_reaches_undo",
        "a terminal has no client-side title bar row to hold the icon buttons",
    ),
    (
        "conformance_tui.rs",
        "title_bar_hover_repaints_once",
        "a terminal has no client-side title bar row to hold the icon buttons",
    ),
];

const MOD_RS: &str = include_str!("conformance/mod.rs");
const TUI_RS: &str = include_str!("conformance_tui.rs");
const GTK_RS: &str = include_str!("../../quadracalc-gtk/tests/conformance_gtk.rs");
const MAC_RS: &str = include_str!("../../quadracalc-mac/tests/conformance_mac.rs");
const WIN_RS: &str = include_str!("../../quadracalc-win/tests/conformance_win.rs");

const RUNNERS: &[(&str, &str)] = &[
    ("conformance_tui.rs", TUI_RS),
    ("conformance_gtk.rs", GTK_RS),
    ("conformance_mac.rs", MAC_RS),
    ("conformance_win.rs", WIN_RS),
];

/// Every `pub fn NAME` at the top level of `tests/conformance/mod.rs` —
/// one entry per shared scenario. Plain line scanning: every scenario
/// function in that file starts a line (after indentation) with
/// `pub fn `, immediately followed by its name and then `(` or `<` (a
/// generic parameter list) — the one shape this file's own scenarios
/// use, per its module doc's "generic over `D: ConformanceDriver`"
/// convention. A helper fn (`locate`, `ctrl_shift_p`, …) is never `pub`,
/// so it's excluded by this scan without any extra filtering.
fn scenario_names(mod_src: &str) -> Vec<String> {
    mod_src
        .lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix("pub fn ")?;
            let end = rest.find(['(', '<']).unwrap_or(rest.len());
            Some(rest[..end].to_string())
        })
        .collect()
}

/// True if an identifier character (`[A-Za-z0-9_]`) — used to find the
/// exact end of an identifier that starts right after a `scenarios::`
/// marker, regardless of what immediately follows it in the source.
fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Every scenario name mentioned at all after a `scenarios::` marker in
/// `src`, paired with whether that particular mention is an actual call
/// (immediately followed by `(`). A name can appear more than once (most
/// scenarios are called from exactly one `#[test]`, but nothing stops a
/// second mention); any one call-shaped mention is enough to register it.
fn scenario_mentions(src: &str) -> Vec<(String, bool)> {
    let marker = "scenarios::";
    let mut mentions = Vec::new();
    let mut search_from = 0;
    while let Some(rel) = src[search_from..].find(marker) {
        let start = search_from + rel + marker.len();
        let end = src[start..]
            .find(|c: char| !is_ident_char(c))
            .map(|i| start + i)
            .unwrap_or(src.len());
        let name = &src[start..end];
        if !name.is_empty() {
            let is_call = src[end..].starts_with('(');
            mentions.push((name.to_string(), is_call));
        }
        search_from = end.max(start + 1);
    }
    mentions
}

/// One line per gap: `scenario_names` cross-checked against every
/// runner's own `scenario_mentions`, with [`EXCLUDED`] resolving (and
/// itself validated against) the deliberate ones. Pulled out of the
/// `#[test]` itself so [`removing_a_registration_is_caught_by_the_parser`]
/// below can exercise it directly on a small fixture instead of the real
/// multi-thousand-line runner files.
fn find_gaps(
    scenarios: &[String],
    runners: &[(&str, &str)],
    excluded: &[(&str, &str, &str)],
) -> Vec<String> {
    let mut gaps = Vec::new();
    for &(runner_name, runner_src) in runners {
        let mentions = scenario_mentions(runner_src);
        let called: BTreeSet<&str> = mentions
            .iter()
            .filter(|(_, is_call)| *is_call)
            .map(|(name, _)| name.as_str())
            .collect();
        let referenced: BTreeSet<&str> = mentions.iter().map(|(name, _)| name.as_str()).collect();

        for scenario in scenarios {
            let is_called = called.contains(scenario.as_str());
            let exclusion = excluded
                .iter()
                .find(|(r, s, _)| *r == runner_name && *s == scenario);

            match (is_called, exclusion) {
                (true, Some(_)) => gaps.push(format!(
                    "{runner_name} registers scenario {scenario} but EXCLUDED still lists \
                     it — drop the stale EXCLUDED entry"
                )),
                (true, None) => {}
                (false, Some(_)) if referenced.contains(scenario.as_str()) => {}
                (false, Some((_, _, reason))) => gaps.push(format!(
                    "{runner_name} lists scenario {scenario} in EXCLUDED ({reason:?}) but \
                     never references it at all — add a dead-code-free stub \
                     (`let _ = scenarios::{scenario};`) or a #[cfg] arm that calls it"
                )),
                (false, None) => gaps.push(format!(
                    "{runner_name} does not register scenario {scenario} — add a \
                     {runner_name}'s own #[test] calling scenarios::{scenario}, or list it \
                     in EXCLUDED with a reason"
                )),
            }
        }
    }
    gaps
}

#[test]
fn every_scenario_is_registered_or_excluded_in_every_runner() {
    let scenarios = scenario_names(MOD_RS);
    assert!(
        !scenarios.is_empty(),
        "parsed zero scenarios out of conformance/mod.rs — the `pub fn ` line scan is \
         broken, not that the file is actually empty"
    );

    let gaps = find_gaps(&scenarios, RUNNERS, EXCLUDED);
    assert!(
        gaps.is_empty(),
        "every shared conformance scenario must be registered in every platform runner \
         (or listed in EXCLUDED with a reason):\n{}",
        gaps.join("\n")
    );
}

/// Demonstrates the failure mode on a small fixture rather than the real
/// multi-thousand-line runner files: drop one `scenarios::` call from a
/// mac-shaped fixture and confirm [`find_gaps`] names both the runner and
/// the missing scenario.
#[test]
fn removing_a_registration_is_caught_by_the_parser() {
    let mod_src = "pub fn foo<D>(d: &mut D) {}\npub fn bar<D>(d: &mut D) {}\n";
    let scenarios = scenario_names(mod_src);
    assert_eq!(scenarios, vec!["foo".to_string(), "bar".to_string()]);

    let complete_mac = "fn mac_foo() { scenarios::foo(&mut driver); }\n\
                         fn mac_bar() { scenarios::bar(&mut driver); }\n";
    let gaps = find_gaps(&scenarios, &[("conformance_mac.rs", complete_mac)], &[]);
    assert!(
        gaps.is_empty(),
        "both scenarios are registered, so there should be no gaps: {gaps:?}"
    );

    // The same fixture with `bar`'s own registration removed — the shape
    // of a runner that forgot to call a newly-added scenario.
    let missing_bar = "fn mac_foo() { scenarios::foo(&mut driver); }\n";
    let gaps = find_gaps(&scenarios, &[("conformance_mac.rs", missing_bar)], &[]);
    assert_eq!(
        gaps.len(),
        1,
        "removing bar's call should surface exactly one gap: {gaps:?}"
    );
    assert!(
        gaps[0].contains("conformance_mac.rs") && gaps[0].contains("bar"),
        "the gap message should name both the runner and the missing scenario: {}",
        gaps[0]
    );
    assert!(
        !gaps[0].contains("foo"),
        "foo is still registered, so it must not be named as a gap: {}",
        gaps[0]
    );
}

/// A stale `EXCLUDED` entry — the scenario it names is actually
/// registered after all — must fail too, so the list can't drift out of
/// sync with the real calls.
#[test]
fn a_stale_exclusion_is_caught_by_the_parser() {
    let scenarios = vec!["foo".to_string()];
    let registered = "fn mac_foo() { scenarios::foo(&mut driver); }\n";
    let excluded = &[("conformance_mac.rs", "foo", "no longer true")];
    let gaps = find_gaps(&scenarios, &[("conformance_mac.rs", registered)], excluded);
    assert_eq!(
        gaps.len(),
        1,
        "an EXCLUDED entry for a scenario that's actually called should itself be a gap: \
         {gaps:?}"
    );
    assert!(gaps[0].contains("stale") || gaps[0].contains("still lists"));
}

/// An `EXCLUDED` entry with no reference at all — not even a dead-code
/// stub — still fails, naming the runner and scenario, same as an
/// unlisted gap: exclusion isn't a way to make a scenario invisible to
/// this check, only a way to document why a real call isn't there.
#[test]
fn an_exclusion_with_no_reference_at_all_is_still_a_gap() {
    let scenarios = vec!["foo".to_string()];
    let empty = "fn mac_unrelated() {}\n";
    let excluded = &[("conformance_mac.rs", "foo", "driver can't do this yet")];
    let gaps = find_gaps(&scenarios, &[("conformance_mac.rs", empty)], excluded);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].contains("conformance_mac.rs") && gaps[0].contains("foo"));
}

/// An `EXCLUDED` entry backed only by a dead-code-free stub reference
/// (not a real call) is accepted — the documented escape hatch for a
/// scenario a runner genuinely cannot call.
#[test]
fn an_exclusion_backed_by_a_stub_reference_is_accepted() {
    let scenarios = vec!["foo".to_string()];
    let stub_only = "fn mac_unrelated() { let _ = scenarios::foo; }\n";
    let excluded = &[("conformance_mac.rs", "foo", "driver can't do this yet")];
    let gaps = find_gaps(&scenarios, &[("conformance_mac.rs", stub_only)], excluded);
    assert!(gaps.is_empty(), "{gaps:?}");
}
