//! The boot screen: shown on a terminal while Kael asks the provider CLIs whether they are
//! ready (a cold start, which can take seconds), and erased the moment they have answered.
//!
//! Centered horizontally and vertically within the terminal, showcasing the Kael 3×3 dot-and-ring
//! icon (`assets/icon/kael-icon.svg`), live streaming provider telemetry, and a real progress
//! meter in Flashboard's ink-only palette and motion language:
//!
//! ```text
//!                                     ●  ○  ●
//!                                     ●  ●  ○
//!                                     ●  ○  ●
//!
//!                                 K A E L   1.66.2
//!                          the right model for every turn
//!                      ──────────────────────────────────────
//!
//!                      ✓ claude   ✓ codex   ● gemini   ○ grok
//!                      ● deepseek   ◌ oathbreaker   ● nanogpt
//!
//!                ●●●●●○○○○○  checking your AI accounts · 4/7 · 0.6s
//! ```
//!
//! The six K dots move through three phases: K-stroke ignition (`0..216ms`), calm living
//! resonance with a 180ms stroke ripple whenever a provider reports ready, and solid ink
//! pre-flight lock-in once probing settles. Still under reduced motion or with colour off.

use std::time::Duration;

use kael_backend::ProviderId;
use kael_providers::domain::availability::{Availability, State};

use super::look::{self, Look, Role};
use super::motion::{Edge, Motion, INK_TIME};
use super::{display_width, truncate_to_width};

/// The Kael mark: a K on a 3×3 dot grid matching `assets/icon/kael-icon.svg`.
/// Six filled circles (`true`, [`Role::Ink`]) form the K; three hollow rings (`false`,
/// [`Role::Faint`]) complete the 3×3 grid.
const MARK: [[bool; 3]; 3] = [
    [true, false, true],
    [true, true, false],
    [true, false, true],
];

/// K-stroke ignition order for each `(row, col)` cell of [`MARK`]:
/// spine `(0,0) -> (1,0) -> (2,0)` (steps 0..=2), pivot `(1,1)` (step 3), diagonal arms
/// `(0,2)` and `(2,2)` together (step 4), while the three hollow rings `(0,1)`, `(1,2)`, `(2,1)`
/// settle gently across steps 2..=4.
const STROKE_ORDER: [[u32; 3]; 3] = [
    [0, 2, 4],
    [1, 3, 3],
    [2, 4, 4],
];

/// The six filled K-dot coordinates in stroke order, used for the calm living resonance wave.
const K_DOTS: [(usize, usize); 6] = [(0, 0), (1, 0), (2, 0), (1, 1), (0, 2), (2, 2)];

/// Delay between successive ignition steps; the full 3×3 mark settles in 216 ms (`4 * 24 + 120`),
/// within Flashboard's one-third-of-a-second motion budget.
const NODE_STEP: Duration = Duration::from_millis(24);
/// When the initial K-stroke ignition finishes (`4 * NODE_STEP + INK_TIME = 216ms`).
const IGNITION_END: Duration = Duration::from_millis(4 * 24 + INK_TIME.as_millis() as u64);
/// Duration of one step of the calm living resonance sweep along [`K_DOTS`].
const RESONANCE_STEP: Duration = Duration::from_millis(160);
/// Total duration of the provider-ready acknowledgement ripple along [`STROKE_ORDER`] (5 steps × 36ms).
const RIPPLE_DURATION: Duration = Duration::from_millis(180);
/// One step of the provider-ready ripple (`180 / 5 = 36ms`).
const RIPPLE_STEP: Duration = Duration::from_millis(36);

/// Single-glyph filled dot and hollow ring (1 col × 1 row).
const DOT: [&str; 1] = ["●"];
const RING: [&str; 1] = ["○"];

/// Horizontal gap between columns in the 3×3 mark (total mark: 7 cols × 3 rows).
const MARK_COL_GAP: &str = "  ";
/// Display width of one row of the 3×3 mark (`●  ○  ●`).
const MARK_WIDTH: usize = 7;
/// Horizontal gap between provider chips on each telemetry row (gives both rows exactly 38 cols).
const CHIP_GAP: &str = "   ";

/// Brand wordmark set beneath or beside the icon.
const BRAND: &str = "K A E L";
/// Tagline shown beneath the brand.
const TAGLINE: &str = "the right model for every turn";
/// Status label beside the animated meter.
const STATUS: &str = "checking your AI accounts";
/// Dots in the meter.
const METER: usize = 10;
/// Divider rule width in the full layout (38 cols, matching both 38-col provider rows).
const FULL_RULE_WIDTH: usize = 38;

/// Minimum width for the full 12-row layout (fits `80×24` with generous vertical breathing room).
pub const FULL_MIN_WIDTH: usize = 44;
/// Minimum height for the full 12-row layout.
pub const FULL_MIN_HEIGHT: usize = 12;
/// Narrower than this (or shorter than [`MIN_HEIGHT`]), the screen is one centered meter line.
pub const MIN_WIDTH: usize = 40;
/// Shorter than this, the screen is one centered meter line (compact lockup is 6 rows).
pub const MIN_HEIGHT: usize = 7;

/// The 7 providers in balanced display order: top row of 4 (38 cols), bottom row of 3 (38 cols).
const DISPLAY_PROVIDERS: [(ProviderId, &str); 7] = [
    (ProviderId::Claude, "claude"),
    (ProviderId::Codex, "codex"),
    (ProviderId::Gemini, "gemini"),
    (ProviderId::Grok, "grok"),
    (ProviderId::DeepSeek, "deepseek"),
    (ProviderId::Oathbreaker, "oathbreaker"),
    (ProviderId::NanoGpt, "nanogpt"),
];

/// Live status of a single provider probe on the boot screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeStatus {
    Checking,
    Ready,
    NeedsLogin,
    Off,
    TimedOut,
}

impl From<State> for ProbeStatus {
    fn from(state: State) -> Self {
        match state {
            State::Ready => Self::Ready,
            State::NotLoggedIn | State::NoPlan => Self::NeedsLogin,
            State::NotInstalled | State::NoKey => Self::Off,
            State::Unknown => Self::TimedOut,
        }
    }
}

/// One provider entry in the boot screen's live telemetry matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeChip {
    pub provider: ProviderId,
    pub name: &'static str,
    pub status: ProbeStatus,
    pub plan: Option<String>,
    pub answered_at: Option<Duration>,
}

/// Pure, time-stamped snapshot of provider probe telemetry driving the boot screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootState {
    pub providers: Vec<ProbeChip>,
    /// Elapsed time when the most recent provider reported [`ProbeStatus::Ready`], driving the
    /// 180ms K-stroke acknowledgement ripple.
    pub last_ready_at: Option<Duration>,
    /// Elapsed time when probing finished and the screen entered its pre-flight lock-in state.
    pub settled_at: Option<Duration>,
}

impl BootState {
    /// Initial boot state with the 7 canonical providers in balanced display order, all checking.
    pub fn default_providers() -> Self {
        let providers = DISPLAY_PROVIDERS
            .into_iter()
            .map(|(provider, name)| ProbeChip {
                provider,
                name,
                status: ProbeStatus::Checking,
                plan: None,
                answered_at: None,
            })
            .collect();
        Self { providers, last_ready_at: None, settled_at: None }
    }

    /// Record one provider's probe result as it streams in at elapsed time `at`.
    pub fn record(&mut self, avail: &Availability, at: Duration) {
        let status = ProbeStatus::from(avail.state);
        if let Some(chip) = self.providers.iter_mut().find(|c| c.provider == avail.provider) {
            chip.status = status;
            chip.plan = avail.plan.clone();
            chip.answered_at = Some(at);
        }
        if status == ProbeStatus::Ready {
            self.last_ready_at = Some(at);
        }
    }

    /// Mark probing settled at elapsed time `at`, locking the Kael mark into solid ink.
    pub fn finish(&mut self, at: Duration) {
        self.settled_at = Some(at);
    }

    pub fn total(&self) -> usize {
        self.providers.len()
    }

    pub fn done_count(&self) -> usize {
        self.providers.iter().filter(|p| p.status != ProbeStatus::Checking).count()
    }

    pub fn ready_count(&self) -> usize {
        self.providers.iter().filter(|p| p.status == ProbeStatus::Ready).count()
    }

    pub fn is_settled(&self) -> bool {
        self.settled_at.is_some()
    }
}

/// The rows of the boot screen `since` it first showed, horizontally centered within
/// `width` columns and responsively sized for `(width, height)`.
pub fn screen(
    look: &Look,
    motion: Motion,
    version: &str,
    since: Duration,
    state: &BootState,
    width: usize,
    height: usize,
) -> Vec<String> {
    if width == 0 || height == 0 {
        return Vec::new();
    }

    let meter_row = center_line(&meter_line(look, motion, since, state, width), width);
    if width < MIN_WIDTH || height < MIN_HEIGHT {
        return vec![meter_row];
    }

    if width >= FULL_MIN_WIDTH && height >= FULL_MIN_HEIGHT {
        return full_screen(look, motion, version, since, state, width, meter_row);
    }

    compact_screen(look, motion, version, since, state, width, meter_row)
}

/// Center `rows` vertically within `height` terminal rows by prepending blank lines.
pub fn center_vertically(mut rows: Vec<String>, height: usize) -> Vec<String> {
    if height == 0 || rows.is_empty() {
        return Vec::new();
    }
    if rows.len() >= height {
        rows.truncate(height);
        return rows;
    }
    let top = (height - rows.len()) / 2;
    let mut out = Vec::with_capacity(top + rows.len());
    out.resize(top, String::new());
    out.extend(rows);
    out
}

/// Full layout (12 rows): centered 3×3 K dot-and-ring mark, blank, `K A E L   {version}`,
/// tagline, 38-col centre-drawn rule, blank, 2 centered provider telemetry rows, blank, meter.
fn full_screen(
    look: &Look,
    motion: Motion,
    version: &str,
    since: Duration,
    state: &BootState,
    width: usize,
    meter_row: String,
) -> Vec<String> {
    let mut rows = Vec::with_capacity(12);

    for row in render_mark_rows(look, motion, since, state) {
        rows.push(center_line(&row, width));
    }

    rows.push(String::new());
    rows.push(center_line(&title_line(look, motion, version, since, state, NODE_STEP * 4), width));
    rows.push(center_line(&tagline_line(look, motion, since, state, NODE_STEP * 5), width));

    let rule_w = FULL_RULE_WIDTH.min(width);
    let rule_raw = look.rule_ink(&look::rule(rule_w));
    let rule_drawn = if state.is_settled() {
        rule_raw
    } else {
        motion.draw_rule(&rule_raw, rule_w, since.saturating_sub(NODE_STEP * 5), Edge::Centre)
    };
    rows.push(center_line(&rule_drawn, width));

    rows.push(String::new());
    let [top_chips, bottom_chips] = provider_matrix_rows(look, motion, since, state);
    rows.push(center_line(&top_chips, width));
    rows.push(center_line(&bottom_chips, width));

    rows.push(String::new());
    rows.push(meter_row);
    rows
}

/// Compact layout (6 rows): 3×3 single-glyph mark beside `K A E L   {version}` and tagline
/// centered as one aligned block, compact provider status line, blank, centered meter.
fn compact_screen(
    look: &Look,
    motion: Motion,
    version: &str,
    since: Duration,
    state: &BootState,
    width: usize,
    meter_row: String,
) -> Vec<String> {
    let mark = render_mark_rows(look, motion, since, state);
    let title = title_line(look, motion, version, since, state, NODE_STEP * 4);
    let tagline = tagline_line(look, motion, since, state, NODE_STEP * 5);

    // At width = 40, `7 + 2 + 30 = 39` keeps the tagline cleanly unclipped; wider gets 3 spaces.
    let gap = if width <= MIN_WIDTH { "  " } else { "   " };
    let block_w = MARK_WIDTH + gap.len() + display_width(&title).max(display_width(&tagline));
    let pad = " ".repeat(width.saturating_sub(block_w) / 2);

    vec![
        truncate_to_width(&format!("{pad}{}{gap}{title}", mark[0]), width),
        truncate_to_width(&format!("{pad}{}{gap}{tagline}", mark[1]), width),
        truncate_to_width(&format!("{pad}{}", mark[2]), width),
        center_line(&compact_summary_line(look, motion, since, state, width), width),
        String::new(),
        meter_row,
    ]
}

fn render_mark_rows(look: &Look, motion: Motion, since: Duration, state: &BootState) -> Vec<String> {
    let mut rows = Vec::with_capacity(3);
    for (r, mark_row) in MARK.iter().enumerate() {
        let mut line = String::new();
        for (c, &filled) in mark_row.iter().enumerate() {
            if c > 0 {
                line.push_str(MARK_COL_GAP);
            }
            let glyph = if filled { DOT[0] } else { RING[0] };
            line.push_str(&look.paint(cell_role(r, c, motion, since, state), glyph));
        }
        rows.push(line);
    }
    rows
}

/// Pure 3-phase colour role for one cell `(row, col)` of the 3×3 Kael mark:
/// 1. Pre-flight lock-in (`settled_at.is_some()`) or `Motion::STILL`: solid `Ink` / `Faint`.
/// 2. Ignition (`0..216ms`): K-stroke ink-in along [`STROKE_ORDER`].
/// 3. Living resonance + provider-ready ripple (while probing after ignition):
///    - On `last_ready_at`, a 180ms stroke ripple sweeps `STROKE_ORDER` (`0..=4`).
///    - Otherwise, 1 of the 6 K-dots gently softens `Ink -> Secondary` every 160ms.
fn cell_role(row: usize, col: usize, motion: Motion, since: Duration, state: &BootState) -> Role {
    let filled = MARK[row][col];
    let target = if filled { Role::Ink } else { Role::Faint };
    if motion.is_still() || state.is_settled() {
        return target;
    }

    if since < IGNITION_END {
        let delay = NODE_STEP * STROKE_ORDER[row][col];
        return motion.ink_in(since.saturating_sub(delay), target);
    }

    if let Some(ready_at) = state.last_ready_at {
        if let Some(elapsed) = since.checked_sub(ready_at) {
            if elapsed < RIPPLE_DURATION {
                let active_step = (elapsed.as_millis() / RIPPLE_STEP.as_millis()) as u32;
                if filled && STROKE_ORDER[row][col] == active_step {
                    return Role::Secondary;
                }
                return target;
            }
        }
    }

    if filled {
        let phase = ((since - IGNITION_END).as_millis() / RESONANCE_STEP.as_millis()) as usize % K_DOTS.len();
        if K_DOTS[phase] == (row, col) {
            return Role::Secondary;
        }
    }

    target
}

fn title_line(look: &Look, motion: Motion, version: &str, since: Duration, state: &BootState, delay: Duration) -> String {
    let (name_role, ver_role) = if state.is_settled() {
        (Role::Ink, Role::Faint)
    } else {
        let elapsed = since.saturating_sub(delay);
        (motion.ink_in(elapsed, Role::Ink), motion.ink_in(elapsed, Role::Faint))
    };
    let name = if name_role == Role::Ink { look.strong(BRAND) } else { look.paint(name_role, BRAND) };
    if version.is_empty() {
        name
    } else {
        format!("{name}   {}", look.paint(ver_role, version))
    }
}

fn tagline_line(look: &Look, motion: Motion, since: Duration, state: &BootState, delay: Duration) -> String {
    let role = if state.is_settled() {
        Role::Secondary
    } else {
        motion.ink_in(since.saturating_sub(delay), Role::Secondary)
    };
    look.paint(role, TAGLINE)
}

/// Two balanced provider telemetry rows: first 4 chips on row 0, remaining 3 chips on row 1.
fn provider_matrix_rows(look: &Look, motion: Motion, since: Duration, state: &BootState) -> [String; 2] {
    let split = state.providers.len().min(4);
    let top = join_chips(&state.providers[..split], 0, look, motion, since);
    let bottom = join_chips(&state.providers[split..], split, look, motion, since);
    [top, bottom]
}

fn join_chips(chips: &[ProbeChip], offset: usize, look: &Look, motion: Motion, since: Duration) -> String {
    chips
        .iter()
        .enumerate()
        .map(|(i, chip)| render_chip(chip, offset + i, look, motion, since))
        .collect::<Vec<_>>()
        .join(CHIP_GAP)
}

/// Render a single provider telemetry chip using Flashboard status marks and roles.
fn render_chip(chip: &ProbeChip, index: usize, look: &Look, motion: Motion, since: Duration) -> String {
    match chip.status {
        ProbeStatus::Checking => {
            let pulse_t = since + Duration::from_millis(index as u64 * 55);
            let dot_role = if since < IGNITION_END {
                motion.ink_in(since.saturating_sub(NODE_STEP * 5), motion.pulse(pulse_t))
            } else {
                motion.pulse(pulse_t)
            };
            let name_role = if since < IGNITION_END {
                motion.ink_in(since.saturating_sub(NODE_STEP * 5), Role::Secondary)
            } else {
                Role::Secondary
            };
            format!("{} {}", look.paint(dot_role, "●"), look.paint(name_role, chip.name))
        }
        ProbeStatus::Ready => format!("{} {}", look.added("✓"), look.ink(chip.name)),
        ProbeStatus::NeedsLogin => format!("{} {}", look.decide("◌"), look.faint(chip.name)),
        ProbeStatus::Off => format!("{} {}", look.empty("○"), look.faint(chip.name)),
        ProbeStatus::TimedOut => format!("{} {}", look.alert("✗"), look.faint(chip.name)),
    }
}

/// Single-line provider telemetry summary for the compact layout (`width >= 40`), cascading
/// cleanly across progressively shorter forms so provider names never clip mid-word.
fn compact_summary_line(look: &Look, motion: Motion, since: Duration, state: &BootState, width: usize) -> String {
    if state.providers.is_empty() {
        return String::new();
    }
    let ready: Vec<&str> = state.providers.iter().filter(|p| p.status == ProbeStatus::Ready).map(|p| p.name).collect();
    let checking = state.providers.iter().filter(|p| p.status == ProbeStatus::Checking).count();
    let login = state.providers.iter().filter(|p| p.status == ProbeStatus::NeedsLogin).count();
    let timed_out = state.providers.iter().filter(|p| p.status == ProbeStatus::TimedOut).count();

    if !state.is_settled() && checking > 0 {
        let checking_part = format!("{} {}", look.paint(motion.pulse(since), "●"), look.secondary(&format!("{checking} checking")));
        if !ready.is_empty() {
            for max_names in [2usize, 1] {
                let mut parts = Vec::new();
                for &name in ready.iter().take(max_names) {
                    parts.push(format!("{} {}", look.added("✓"), look.ink(name)));
                }
                if ready.len() > max_names {
                    parts.push(look.secondary(&format!("+{}", ready.len() - max_names)));
                }
                parts.push(checking_part.clone());
                let cand = parts.join("  ");
                if display_width(&cand) <= width {
                    return cand;
                }
            }
            let counts = format!("{} {}  {checking_part}", look.added("✓"), look.ink(&format!("{} ready", ready.len())));
            if display_width(&counts) <= width {
                return counts;
            }
        }
        return checking_part;
    }

    if !ready.is_empty() {
        let ready_part = format!("{} {}", look.added("✓"), look.ink(&format!("{} ready", ready.len())));
        let login_part = (login > 0).then(|| format!("{} {}", look.decide("◌"), look.faint(&format!("{login} login"))));
        let timeout_part = (timed_out > 0).then(|| format!("{} {}", look.alert("✗"), look.faint(&format!("{timed_out} timeout"))));

        let mut all = vec![ready_part.clone()];
        if let Some(p) = &login_part {
            all.push(p.clone());
        }
        if let Some(p) = &timeout_part {
            all.push(p.clone());
        }
        let full = all.join("  ");
        if display_width(&full) <= width {
            return full;
        }
        if let Some(p) = login_part {
            let two = format!("{ready_part}  {p}");
            if display_width(&two) <= width {
                return two;
            }
        }
        return ready_part;
    }

    if login > 0 {
        format!("{} {}", look.decide("◌"), look.faint(&format!("{login} need login")))
    } else {
        format!("{} {}", look.empty("○"), look.faint("no provider ready"))
    }
}

fn meter_line(look: &Look, motion: Motion, since: Duration, state: &BootState, width: usize) -> String {
    let dots = progress_dots(look, motion, since, state);
    if state.is_settled() {
        return settled_meter_line(look, motion, since, state, width, &dots);
    }
    let label_role = motion.ink_in(since.saturating_sub(NODE_STEP * 6), Role::Secondary);
    let total = state.total();
    let done = state.done_count();

    let label = if total == 0 {
        STATUS.to_string()
    } else if motion.is_still() && since.is_zero() {
        let with_count = format!("{STATUS} · {done}/{total}");
        if METER + 2 + display_width(&with_count) <= width {
            with_count
        } else {
            STATUS.to_string()
        }
    } else {
        let full = format!("{STATUS} · {done}/{total} · {:.1}s", since.as_secs_f64());
        let mid = format!("{STATUS} · {done}/{total}");
        if METER + 2 + display_width(&full) <= width {
            full
        } else if METER + 2 + display_width(&mid) <= width {
            mid
        } else {
            STATUS.to_string()
        }
    };

    format!("{dots}  {}", look.paint(label_role, &label))
}

fn settled_meter_line(
    look: &Look,
    motion: Motion,
    since: Duration,
    state: &BootState,
    width: usize,
    dots: &str,
) -> String {
    let ready_names: Vec<&str> = state
        .providers
        .iter()
        .filter(|p| p.status == ProbeStatus::Ready)
        .map(|p| p.name)
        .collect();
    let settled_dur = state.settled_at.unwrap_or(since);
    let show_time = !motion.is_still() || !settled_dur.is_zero();
    let time_suffix = if show_time { format!(" · {:.1}s", settled_dur.as_secs_f64()) } else { String::new() };

    if ready_names.is_empty() {
        let full = format!("{dots}  {}{}{}", look.ink("no provider ready"), look.secondary(" · /doctor"), look.faint(&time_suffix));
        if display_width(&full) <= width {
            return full;
        }
        let with_hint = format!("{dots}  {}{}", look.ink("no provider ready"), look.secondary(" · /doctor"));
        if display_width(&with_hint) <= width {
            return with_hint;
        }
        return format!("{dots}  {}", look.ink("no provider ready"));
    }

    let head = format!("{} ready", ready_names.len());
    let all_names = ready_names.join(", ");
    let full = format!("{dots}  {}{}{}", look.ink(&head), look.secondary(&format!(" · {all_names}")), look.faint(&time_suffix));
    if display_width(&full) <= width {
        return full;
    }

    if ready_names.len() > 3 {
        let short_names = format!("{} +{}", ready_names[..3].join(", "), ready_names.len() - 3);
        let medium = format!("{dots}  {}{}{}", look.ink(&head), look.secondary(&format!(" · {short_names}")), look.faint(&time_suffix));
        if display_width(&medium) <= width {
            return medium;
        }
    }

    let compact = format!("{dots}  {}{}", look.ink(&head), look.faint(&time_suffix));
    if display_width(&compact) <= width {
        return compact;
    }

    format!("{dots}  {}", look.ink(&head))
}

/// Real proportional progress meter while probing (with at least 1 animated pulse dot while
/// checking, or looping dots if `total == 0`), and a full 10-dot status meter once settled.
fn progress_dots(look: &Look, motion: Motion, since: Duration, state: &BootState) -> String {
    if state.is_settled() {
        let role = if state.ready_count() > 0 { Role::Added } else { Role::Decide };
        return look::dots(METER, METER, role, look);
    }
    let total = state.total();
    if total == 0 {
        return look::dots(motion.loop_fill(since, METER), METER, Role::Ink, look);
    }
    let done = state.done_count();
    let solid = ((done * METER) / total).min(METER);
    if motion.is_still() {
        return look::dots(solid.max(1), METER, Role::Ink, look);
    }
    if done >= total || solid >= METER {
        return look::dots(METER, METER, Role::Ink, look);
    }
    let lead = look.ink(&look::FULL_DOT.repeat(solid));
    let pulse_dot = look.paint(motion.pulse(since), look::FULL_DOT);
    let rem = METER - solid - 1;
    let tail = if look.style.enabled {
        look.empty(&look::FULL_DOT.repeat(rem))
    } else {
        look::OPEN_DOT.repeat(rem)
    };
    format!("{lead}{pulse_dot}{tail}")
}

/// Center `line` within `width` columns using [`display_width`] so ANSI escapes do not skew
/// padding, and truncate cleanly if `line` exceeds `width`.
fn center_line(line: &str, width: usize) -> String {
    if width == 0 || line.is_empty() {
        return String::new();
    }
    let w = display_width(line);
    if w >= width {
        return truncate_to_width(line, width);
    }
    let pad = (width - w) / 2;
    format!("{}{line}", " ".repeat(pad))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::motion::{LOOP_STEP, PULSE, RULE_DRAW};
    use crate::render::style::Style;
    use crate::render::{strip_ansi, ColorDepth};

    fn plain() -> Look {
        Look::new(Style::off())
    }

    fn dark() -> Look {
        Look::with(Style::on(), ColorDepth::TrueColor, look::DARK)
    }

    fn avail(provider: ProviderId, state: State) -> Availability {
        Availability { provider, state, plan: None, models: None, detail: String::new(), verified: true }
    }

    fn mid_probe_state() -> BootState {
        let mut s = BootState::default_providers();
        s.record(&avail(ProviderId::Claude, State::Ready), Duration::from_millis(240));
        s.record(&avail(ProviderId::Codex, State::Ready), Duration::from_millis(310));
        s.record(&avail(ProviderId::Grok, State::NotInstalled), Duration::from_millis(340));
        s.record(&avail(ProviderId::Oathbreaker, State::NotLoggedIn), Duration::from_millis(420));
        s
    }

    fn settled_state() -> BootState {
        let mut s = mid_probe_state();
        s.record(&avail(ProviderId::Gemini, State::Ready), Duration::from_millis(620));
        s.record(&avail(ProviderId::DeepSeek, State::NoKey), Duration::from_millis(680));
        s.record(&avail(ProviderId::NanoGpt, State::Unknown), Duration::from_millis(740));
        s.finish(Duration::from_millis(800));
        s
    }

    #[test]
    fn full_3x3_mark_and_telemetry_matrix_align_cleanly_at_80x24_and_120x36() {
        let expected_mark = [
            "●  ○  ●",
            "●  ●  ○",
            "●  ○  ●",
        ];

        let state = mid_probe_state();
        for (width, height) in [(80, 24), (120, 36)] {
            let rows = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(600), &state, width, height);
            assert_eq!(rows.len(), 12, "full 3x3 layout is 12 rows (fits 80x24 with 6-row top/bottom margin)");

            for (i, expected) in expected_mark.iter().enumerate() {
                assert_eq!(display_width(expected), MARK_WIDTH);
                let expected_pad = (width - MARK_WIDTH) / 2;
                assert_eq!(rows[i], format!("{}{expected}", " ".repeat(expected_pad)), "row {i} at {width}x{height}");
            }

            assert!(rows[3].is_empty());
            assert_eq!(rows[4].trim(), "K A E L   1.66.2");
            assert_eq!(rows[5].trim(), TAGLINE);
            assert_eq!(rows[6].trim(), "─".repeat(FULL_RULE_WIDTH));
            assert!(rows[7].is_empty());
            assert_eq!(rows[8].trim(), "✓ claude   ✓ codex   ● gemini   ○ grok");
            assert_eq!(rows[9].trim(), "● deepseek   ◌ oathbreaker   ● nanogpt");
            assert_eq!(display_width(rows[8].trim()), FULL_RULE_WIDTH, "top provider row matches rule width");
            assert_eq!(display_width(rows[9].trim()), FULL_RULE_WIDTH, "bottom provider row matches rule width");
            assert!(rows[10].is_empty());
            assert_eq!(rows[11].trim(), "●●●●●○○○○○  checking your AI accounts · 4/7 · 0.6s");

            for (i, row) in rows.iter().enumerate() {
                let w = display_width(row);
                assert!(w < width, "row {i} width {w} should be < {width}: {row:?}");
                if !row.is_empty() {
                    let content_w = display_width(row.trim_start());
                    let lead = row.chars().take_while(|&c| c == ' ').count();
                    assert_eq!(lead, (width - content_w) / 2, "row {i} left pad at {width}x{height}");
                }
            }
        }
    }

    #[test]
    fn ansi_codes_do_not_skew_horizontal_centering_across_all_tiers() {
        let state = mid_probe_state();
        for (w, h) in [(80, 24), (80, 9), (44, 12), (40, 7)] {
            let plain_rows = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(500), &state, w, h);
            let dark_rows = screen(&dark(), Motion::STILL, "1.66.2", Duration::from_millis(500), &state, w, h);
            assert_eq!(plain_rows.len(), dark_rows.len(), "row count mismatch at {w}x{h}");
            for (i, (p, d)) in plain_rows.iter().zip(dark_rows.iter()).enumerate() {
                assert_eq!(display_width(p), display_width(d), "display_width mismatch on row {i} at {w}x{h}");
                let p_lead = p.chars().take_while(|&c| c == ' ').count();
                let d_lead = d.chars().take_while(|&c| c == ' ').count();
                assert_eq!(p_lead, d_lead, "leading spaces mismatch on row {i} at {w}x{h}");
            }
        }
    }

    #[test]
    fn flashboard_palette_paints_icon_ink_only_and_status_marks_semantically() {
        let lk = dark();
        let state = settled_state();
        let rows = screen(&lk, Motion::MOVING, "1.66.2", Duration::from_millis(800), &state, 80, 24);

        // Icon: filled dots Ink, hollow rings Faint (never status colors).
        assert!(rows[0].contains(&lk.ink(DOT[0])));
        assert!(rows[0].contains(&lk.faint(RING[0])));
        assert!(!rows[0].contains(&lk.added(DOT[0])));

        // Telemetry chips: Ready=✓ green+ink, NeedsLogin=◌ amber+faint, Off=○ empty+faint, TimedOut=✗ rust+faint.
        assert!(rows[8].contains(&format!("{} {}", lk.added("✓"), lk.ink("claude"))));
        assert!(rows[8].contains(&format!("{} {}", lk.added("✓"), lk.ink("codex"))));
        assert!(rows[8].contains(&format!("{} {}", lk.added("✓"), lk.ink("gemini"))));
        assert!(rows[8].contains(&format!("{} {}", lk.empty("○"), lk.faint("grok"))));
        assert!(rows[9].contains(&format!("{} {}", lk.empty("○"), lk.faint("deepseek"))));
        assert!(rows[9].contains(&format!("{} {}", lk.decide("◌"), lk.faint("oathbreaker"))));
        assert!(rows[9].contains(&format!("{} {}", lk.alert("✗"), lk.faint("nanogpt"))));

        // Settled meter: all 10 dots in Role::Added + ready summary.
        assert!(rows[11].contains(&lk.added("●●●●●●●●●●")));
        assert_eq!(strip_ansi(&rows[11]).trim(), "●●●●●●●●●●  3 ready · claude, codex, gemini · 0.8s");

        // Zero-ready settled state uses Role::Decide (amber) and suggests /doctor.
        let mut none_ready = BootState::default_providers();
        for (p, _) in DISPLAY_PROVIDERS {
            none_ready.record(&avail(p, State::NotInstalled), Duration::from_millis(300));
        }
        none_ready.finish(Duration::from_millis(300));
        let zero_rows = screen(&lk, Motion::MOVING, "1.66.2", Duration::from_millis(300), &none_ready, 80, 24);
        assert!(zero_rows[11].contains(&lk.decide("●●●●●●●●●●")));
        assert_eq!(strip_ansi(&zero_rows[11]).trim(), "●●●●●●●●●●  no provider ready · /doctor · 0.3s");
    }

    #[test]
    fn three_phase_icon_motion_ignition_resonance_ripple_and_lock_in() {
        let mut state = BootState::default_providers();

        // Phase 1: Ignition (0..216ms) follows K-stroke order.
        assert!(IGNITION_END <= Duration::from_millis(333));
        assert_eq!(cell_role(0, 0, Motion::MOVING, Duration::ZERO, &state), Role::Empty);
        assert_eq!(cell_role(0, 0, Motion::MOVING, INK_TIME, &state), Role::Ink);
        assert_eq!(cell_role(0, 2, Motion::MOVING, INK_TIME, &state), Role::Empty);
        assert_eq!(cell_role(0, 1, Motion::MOVING, INK_TIME, &state), Role::Faint);

        // Phase 2a: Living resonance after ignition — exactly 1 K-dot softens Ink -> Secondary every 160ms.
        let t_res0 = IGNITION_END;
        assert_eq!(cell_role(0, 0, Motion::MOVING, t_res0, &state), Role::Secondary);
        assert_eq!(cell_role(1, 0, Motion::MOVING, t_res0, &state), Role::Ink);
        assert_eq!(cell_role(0, 1, Motion::MOVING, t_res0, &state), Role::Faint);
        let t_res1 = IGNITION_END + RESONANCE_STEP;
        assert_eq!(cell_role(0, 0, Motion::MOVING, t_res1, &state), Role::Ink);
        assert_eq!(cell_role(1, 0, Motion::MOVING, t_res1, &state), Role::Secondary);

        // Phase 2b: Provider-ready acknowledgement ripple sweeps STROKE_ORDER over 180ms on K-dots ONLY.
        // Hollow rings MUST stay Role::Faint throughout so the K silhouette never inverts.
        let ready_at = Duration::from_millis(500);
        state.record(&avail(ProviderId::Claude, State::Ready), ready_at);
        // Step 0 (0..36ms): spine top (0,0) ripples to Secondary while (1,0) stays Ink (overrides resonance).
        assert_eq!(cell_role(0, 0, Motion::MOVING, ready_at, &state), Role::Secondary);
        assert_eq!(cell_role(1, 0, Motion::MOVING, ready_at, &state), Role::Ink);
        // Step 2 (72..108ms): (2,0) dot ripples to Secondary; rings stay Role::Faint.
        let step2 = ready_at + RIPPLE_STEP * 2;
        assert_eq!(cell_role(2, 0, Motion::MOVING, step2, &state), Role::Secondary);
        // Step 4 (144..180ms): both arms (0,2)/(2,2) ripple simultaneously to Secondary.
        let step4 = ready_at + RIPPLE_STEP * 4;
        assert_eq!(cell_role(0, 2, Motion::MOVING, step4, &state), Role::Secondary);
        assert_eq!(cell_role(2, 2, Motion::MOVING, step4, &state), Role::Secondary);
        // Verify all 3 hollow rings stay strictly Role::Faint across every step of the ripple.
        for step in 0..5 {
            let t = ready_at + RIPPLE_STEP * step;
            for (r, c) in [(0, 1), (1, 2), (2, 1)] {
                assert_eq!(cell_role(r, c, Motion::MOVING, t, &state), Role::Faint, "ring ({r},{c}) must stay Faint at ripple step {step}");
            }
        }

        // Phase 3: Pre-flight lock-in — all 6 K-dots solid Ink, all 3 rings Faint.
        state.finish(ready_at + RIPPLE_STEP * 2);
        for r in 0..3 {
            for c in 0..3 {
                let want = if MARK[r][c] { Role::Ink } else { Role::Faint };
                assert_eq!(cell_role(r, c, Motion::MOVING, ready_at + RIPPLE_STEP * 2, &state), want);
            }
        }

        // Motion::STILL is always locked to target roles regardless of time or state.
        let fresh = BootState::default_providers();
        for r in 0..3 {
            for c in 0..3 {
                let want = if MARK[r][c] { Role::Ink } else { Role::Faint };
                assert_eq!(cell_role(r, c, Motion::STILL, Duration::ZERO, &fresh), want);
            }
        }
    }

    #[test]
    fn compact_and_tiny_responsive_tiers_fit_cleanly_without_clipping() {
        let state = mid_probe_state();

        // Compact tier: 80×9 (6 rows, 3×3 single-glyph mark + summary + meter).
        let compact = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(600), &state, 80, 9);
        assert_eq!(compact.len(), 6);
        assert_eq!(compact[0].trim(), "●  ○  ●   K A E L   1.66.2");
        assert_eq!(compact[1].trim(), "●  ●  ○   the right model for every turn");
        assert_eq!(compact[2].trim(), "●  ○  ●");
        assert_eq!(compact[3].trim(), "✓ claude  ✓ codex  ● 3 checking");
        assert!(compact[4].is_empty());
        assert_eq!(compact[5].trim(), "●●●●●○○○○○  checking your AI accounts · 4/7 · 0.6s");

        // Width = 40 compact keeps the full tagline unclipped.
        let compact_40 = screen(&plain(), Motion::STILL, "1.66.2", Duration::ZERO, &state, 40, 7);
        assert_eq!(compact_40.len(), 6);
        assert!(compact_40[1].contains(TAGLINE), "tagline must not clip at width=40: {:?}", compact_40[1]);
        assert!(compact_40.iter().all(|r| display_width(r) <= 40));

        // Width = 40 compact with long ready provider names cascades cleanly without mid-word clipping.
        let mut long_names = BootState::default_providers();
        long_names.record(&avail(ProviderId::DeepSeek, State::Ready), Duration::from_millis(120));
        long_names.record(&avail(ProviderId::Oathbreaker, State::Ready), Duration::from_millis(180));
        long_names.record(&avail(ProviderId::NanoGpt, State::Ready), Duration::from_millis(220));
        let compact_long = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(300), &long_names, 40, 7);
        assert_eq!(compact_long[3].trim(), "✓ deepseek  +2  ● 4 checking");
        assert!(display_width(&compact_long[3]) <= 40);

        // Zero-ready settled state at width = 37 falls back cleanly before clipping `/doctor`.
        let mut none_ready = BootState::default_providers();
        for (p, _) in DISPLAY_PROVIDERS {
            none_ready.record(&avail(p, State::NotInstalled), Duration::from_millis(300));
        }
        none_ready.finish(Duration::from_millis(300));
        let zero_37 = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(300), &none_ready, 37, 24);
        assert_eq!(zero_37.len(), 1);
        assert_eq!(zero_37[0].trim(), "●●●●●●●●●●  no provider ready");
        assert!(!zero_37[0].contains("/doct"), "must not clip /doctor mid-word: {:?}", zero_37[0]);

        // Tiny tier: narrow (30×24), very short (80×4), and degenerate sizes including 0×0.
        let tiny_narrow = screen(&plain(), Motion::STILL, "1.66.2", Duration::ZERO, &state, 30, 24);
        assert_eq!(tiny_narrow.len(), 1);
        assert_eq!(display_width(&tiny_narrow[0]), 30);

        let tiny_short = screen(&plain(), Motion::STILL, "1.66.2", Duration::ZERO, &state, 80, 4);
        assert_eq!(tiny_short.len(), 1);
        assert_eq!(tiny_short[0].trim(), "●●●●●○○○○○  checking your AI accounts · 4/7");

        for (w, h) in [(48, 20), (44, 15), (42, 24), (40, 7), (30, 24), (80, 4), (15, 10), (1, 1), (0, 10), (10, 0), (0, 0)] {
            let rows = screen(&plain(), Motion::STILL, "1.66.2", Duration::from_millis(500), &state, w, h);
            assert!(rows.len() <= h, "rows {} > height {h} for {w}x{h}", rows.len());
            for row in &rows {
                assert!(display_width(row) <= w, "row width > {w} for {w}x{h}: {row:?}");
            }
        }
    }

    #[test]
    fn style_off_produces_zero_escape_bytes_across_states_and_times() {
        for state in [BootState::default_providers(), mid_probe_state(), settled_state()] {
            for (w, h) in [(80, 24), (80, 15), (80, 9), (40, 7), (30, 24), (80, 4)] {
                for t in [Duration::ZERO, Duration::from_millis(60), Duration::from_millis(240), Duration::from_millis(600)] {
                    let rows = screen(&plain(), Motion::MOVING, "1.66.2", t, &state, w, h);
                    for row in &rows {
                        assert!(!row.contains('\x1b'), "unexpected escape byte in {row:?} at {w}x{h} {t:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn progress_meter_reflects_live_counts_and_loops_when_provider_list_empty() {
        let lk = dark();
        let fresh = BootState::default_providers();
        // 0/7 done while moving: 1 pulsing dot + 9 empty dots.
        let p0 = progress_dots(&lk, Motion::MOVING, Duration::ZERO, &fresh);
        assert_eq!(strip_ansi(&p0).chars().count(), METER);
        assert!(p0.starts_with(&lk.ink("●")));
        let p0_dim = progress_dots(&lk, Motion::MOVING, PULSE, &fresh);
        assert!(p0_dim.starts_with(&lk.faint("●")));

        // 4/7 done: 5 solid + 1 pulsing + 4 empty = 10 dots.
        let mid = mid_probe_state();
        let p4 = progress_dots(&plain(), Motion::STILL, Duration::ZERO, &mid);
        assert_eq!(p4, "●●●●●○○○○○");

        // Empty provider list falls back to loop_fill.
        let empty = BootState { providers: Vec::new(), last_ready_at: None, settled_at: None };
        assert_eq!(progress_dots(&plain(), Motion::MOVING, LOOP_STEP * 0, &empty), "●○○○○○○○○○");
        assert_eq!(progress_dots(&plain(), Motion::MOVING, LOOP_STEP * 9, &empty), "●●●●●●●●●●");
        assert_eq!(progress_dots(&plain(), Motion::MOVING, LOOP_STEP * 10, &empty), "○○○○○○○○○○");
    }

    #[test]
    fn vertical_centering_pads_top_and_clamps_to_height() {
        let state = BootState::default_providers();
        // Full 12-row boot screen centered in 24 rows prepends 6 blank rows (6 top, 6 bottom).
        let boot_rows = screen(&plain(), Motion::STILL, "1.66.2", Duration::ZERO, &state, 80, 24);
        assert_eq!(boot_rows.len(), 12);
        let vcentered = center_vertically(boot_rows, 24);
        assert_eq!(vcentered.len(), 18);
        assert_eq!(&vcentered[..6], &["", "", "", "", "", ""]);

        // Rule settles within 1/3s entrance budget.
        assert!(NODE_STEP * 5 + RULE_DRAW <= Duration::from_millis(333));

        assert_eq!(center_vertically(vec!["a".into(), "b".into(), "c".into()], 2), vec!["a", "b"]);
        assert!(center_vertically(vec!["a".into()], 0).is_empty());
        assert!(center_vertically(Vec::new(), 10).is_empty());
    }
}
