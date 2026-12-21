//! Spend spare subscription allowance only when a known window is near reset and every
//! other active window has room. A reset timestamp and finite utilization are required.

use kael_backend::PlanUsage;

fn near_reset(name: &str, remaining: u64) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "5h" | "5-hour" | "5 hour" | "five_hour" => remaining <= 30 * 60,
        "week" | "weekly" | "7d" | "7-day" | "seven_day" => remaining <= 12 * 3600,
        _ => false,
    }
}

pub fn expiring_headroom(plan: &PlanUsage, now_s: u64) -> bool {
    let mut windows = vec![(plan.window.as_str(), plan.utilization, plan.resets_at)];
    if let Some(other) = &plan.other {
        windows.push((&other.window, other.utilization, other.resets_at));
    }
    let mut spare = false;
    for (name, used, reset) in windows {
        let Some(reset) = reset else { return false };
        if !used.is_finite() || !(0.0..=1.0).contains(&used) { return false; }
        if reset <= now_s { return false; }
        if used >= 0.8 { return false; }
        spare |= used < 0.5 && near_reset(name, reset - now_s);
    }
    spare
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::PlanWindow;

    #[test]
    fn both_windows_and_the_reset_must_allow_spending() {
        let mut p = PlanUsage::single("5h", 0.2, Some(1000));
        assert!(expiring_headroom(&p, 100));
        assert!(!expiring_headroom(&p, 1000));
        assert!(!expiring_headroom(&p, 0u64.saturating_add(1001)));
        p.other = Some(PlanWindow { window: "week".into(), utilization: 0.85, resets_at: Some(10000) });
        assert!(!expiring_headroom(&p, 100));
        p.other.as_mut().unwrap().utilization = 0.4;
        assert!(expiring_headroom(&p, 100));
        p.other.as_mut().unwrap().resets_at = None;
        assert!(!expiring_headroom(&p, 100));
        p.other = None;
        p.utilization = f64::NAN;
        assert!(!expiring_headroom(&p, 100));
    }
}
