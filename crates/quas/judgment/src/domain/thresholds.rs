//! The calibrated cutoffs of routing and orchestration (docs/guide.md says how each was set).

/// `needs_changes` probability at or above which a code turn counts as editing.
pub const CODE_EDIT_P: f64 = 0.5;
/// Code mode: `security_review` probability at or above which a turn goes strong
/// even with no security keyword ("can a viewer see X?", "who can call this?").
/// On lunagraph (2,296 prompts, 408 Sonnet answers graded against the code), the
/// keyword-less security questions Sonnet missed and Opus fixed scored 0.86-0.97;
/// 0.85 catches all but one at 0.60, for 0.9% more turns on Opus than 0.90.
pub const CODE_SECURITY_P: f64 = 0.85;
/// Code mode: an edit whose only security signal is a weak keyword ("session", "token",
/// "sandbox", "permission") counts as security work only when Jev rates it at least this likely
/// to be about security. Those words name ordinary plumbing too: on 2026-12-13 the rule sent an
/// ACP `session/resume` fix, a reasoning-effort option and a Codex network setting to Opus,
/// and Sonnet did each correctly when pinned. On lunagraph, 34 of the 52 weak-keyword edits
/// scored below 0.5; Sonnet was correct on all 10 graded ones in every band (a small sample),
/// so no miss Opus fixed is lost. Without Jev's answer the keyword alone still decides.
pub const WEAK_SECURITY_P: f64 = 0.5;
/// Code mode default for `CODE_STRONG_THRESHOLD`: Jev `reasoning` confidence at or
/// above which a turn goes strong. On lunagraph, Sonnet's answers with reasoning
/// confidence 0.75-0.85 were 31 correct and 2 partial that Opus didn't fix either;
/// its misses Opus fixed scored 0.89 and 0.92. Raising it from 0.75 cut Opus turns
/// from 32% to 28% with no fixable miss lost.
pub const CODE_STRONG_THRESHOLD: f64 = 0.85;

/// Orchestrate mode default for `ORCH_TRIGGER_P`: `multi_part` probability at or above
/// which a prompt is orchestrated. Scored on 1,551 distinct logged prompts (2026-11-16,
/// `orch_tune`): 12 (0.8%) scored 0.70 or more, and all but one short follow-up were
/// real multi-part work (rebuild an app, 14 tickets, 20 page variants, four issues in
/// one PR). The 0.60-0.70 band starts mixing in follow-ups and single asks.
pub const ORCH_TRIGGER_P: f64 = 0.70;

/// Kael's default for the same cutoff (`JEV_ORCH_TRIGGER_P`), lower than the gateway's:
/// with orchestration switched on, the person has asked for it, and at 0.70 it almost never
/// fired. The 0.60-0.70 band brings in more real multi-part work along with some follow-ups;
/// the sequence veto still keeps ordered steps out.
pub const CODE_ORCH_TRIGGER_P: f64 = 0.60;

/// `sequential` probability at or above which a multi-part request is NOT orchestrated:
/// steps that must run in order ("run the tests, then check the report, then refactor",
/// "do 1 -> 2 -> 3") gain nothing from parallel workers. A veto, not a rescaling, so
/// the calibrated `multi_part` scores of genuinely parallel work are untouched.
pub const SEQUENTIAL_VETO_P: f64 = 0.70;

/// `swarm` probability at or above which a request that is orchestrated anyway runs as a swarm.
/// A swarm starts many more workers, so Jev has to be very sure. NOT calibrated: no graded
/// prompts yet (`eval/team/jobs.jsonl` and `cargo xtask team-accuracy` measure it).
pub const SWARM_P: f64 = 0.90;

/// `risky` probability at or above which Kael asks whether to grill orchestrated work. A wrong
/// yes costs one question, a wrong no merges risky work on its tests alone. NOT calibrated,
/// like [`SWARM_P`].
pub const GRILL_RISK_P: f64 = 0.70;

/// Default of the gateway's `FABLE_THRESHOLD` environment variable (the one name users
/// set; this constant says "top" because it is the top tier, whatever model fills it):
/// `very_hard` probability at or above which a turn that would go to Opus goes to
/// Fable instead. `kael` routing uses the same value, not configurable. NOT
/// calibrated: there is no graded Opus-versus-Fable comparison yet, and Fable's price is
/// unknown. The cutoff is high so few turns qualify; the gateway logs `hard_p` on every Opus-bound turn so it can
/// be tuned from real usage. `JEV_FABLE=off` disables the tier.
pub const TOP_THRESHOLD: f64 = 0.90;

/// Most consecutive easier turns (confident or not) a tier is held for. Stepping down
/// rebuilds the context once at the lower model's cache-write price; holding pays the
/// stronger model's premium on every request of every held turn. With the prices Claude
/// Code reported on 2026-11-16 (per million tokens: cache write Sonnet 4.02, cache read
/// Sonnet 0.117 and Opus 0.232, output Sonnet about 10 and Opus about 20; Opus is about 2x
/// Sonnet, not the 5x first assumed), a held turn of 8 requests and 2,000 output tokens
/// costs `8 x context x 0.115 + 0.02` dollars more per million context tokens, against
/// `context x 4.02` for the rebuild. That is repaid after 3 to 4 held turns at any context
/// size from 50,000 to 200,000 tokens, so the hold stays at 3 turns and the step down comes
/// on the 4th. A turn with fewer requests makes holding cheaper, one with more makes it
/// dearer. On the logged turns, 5 of 24 holds ran 4-9 turns, all of them
/// unclear/low-confidence ones that never counted toward `downgrade_after`.
pub const MAX_HOLD: u32 = 4;

/// Default `JEV_TIMEOUT_MS`: the longest a routing judgment may take before the turn
/// goes ahead on the current model. A judgment normally takes ~0.5 s (three questions
/// in parallel); without a limit a stalled connection held the turn until it broke.
pub const JEV_TIMEOUT_MS: u64 = 3000;
