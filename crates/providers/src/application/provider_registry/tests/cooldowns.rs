//! Cooldowns: persisting them, and seeing other processes' limits.

use std::path::PathBuf;

use super::*;
use crate::domain::reset_time::cooldowns::Cooldowns;

    #[test]
    fn cool_down_persists_to_the_given_path() {
        let path = std::env::temp_dir().join(format!("jev-providers-test-{}.json", std::process::id()));
        let mut rt = runtime();
        rt.cooldown_path = Some(path.clone());
        rt.cool_down(Codex, Some("1760003600"), NOW);
        let loaded = rt.host.load_cooldowns(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(loaded.active(Codex, NOW), Some(3_600_000));
        assert!(rt.cooldowns.active(Codex, NOW).is_some());
    }

    fn shared_path(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("jev-providers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cooldowns.json");
        (dir, path)
    }

    #[test]
    fn two_processes_see_each_others_cooldowns_without_restarting() {
        let (dir, path) = shared_path("two");
        let (mut a, mut b) = (runtime(), runtime());
        a.cooldown_path = Some(path.clone());
        b.cooldown_path = Some(path.clone());
        assert!(a.usable(NOW).contains(some_model(Claude)));

        a.cool_down(Codex, None, NOW);
        b.cool_down(Claude, None, NOW);

        let on_disk = a.host.load_cooldowns(&path);
        assert!(on_disk.active(Codex, NOW).is_some() && on_disk.active(Claude, NOW).is_some());
        let usable = a.usable(NOW + 1);
        assert!(!usable.contains(some_model(Claude)));
        assert!(!usable.contains(some_model(Codex)));
        assert!(b.cooldowns.active(Codex, NOW).is_some());
        assert!(!b.usable(NOW + 1).contains(some_model(Codex)));
        assert!(a.usable(NOW + 2 * 60 * MINUTE_MS).contains(some_model(Claude)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usable_reads_the_cooldown_file_only_when_it_changed() {
        let (dir, path) = shared_path("mtime");
        let mut a = runtime();
        a.cooldown_path = Some(path.clone());
        let reloads = |rt: &Runtime| rt.disk.lock().unwrap().reloads();
        a.usable(NOW);
        a.usable(NOW);
        assert_eq!(reloads(&a), 0, "no file, nothing to read");

        let mut other = Cooldowns::default();
        other.start_in(Claude, None, NOW, &|_, _| None, &|_| false);
        a.host.save_cooldowns(&path, &other, NOW).unwrap();
        assert!(!a.usable(NOW + 1).contains(some_model(Claude)));
        assert_eq!(reloads(&a), 1);
        for _ in 0..5 {
            a.usable(NOW + 1);
        }
        assert_eq!(reloads(&a), 1, "unchanged file: no reload");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_garbage_cooldown_file_is_tolerated_by_usable_and_cool_down() {
        let (dir, path) = shared_path("garbage");
        std::fs::write(&path, "{ definitely not json").unwrap();
        let mut a = runtime();
        a.cooldown_path = Some(path.clone());
        assert!(a.usable(NOW).contains(some_model(Claude)));
        a.cool_down(Claude, None, NOW);
        assert!(!a.usable(NOW + 1).contains(some_model(Claude)));
        assert!(a.host.load_cooldowns(&path).active(Claude, NOW).is_some(), "rewritten as valid json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cool_down_without_a_path_still_cools() {
        let mut rt = runtime();
        rt.cool_down(Claude, None, NOW);
        assert!(rt.cooldowns.active(Claude, NOW).is_some());
    }

    #[test]
    fn clear_cooldown_removes_provider_from_memory_and_disk_without_affecting_others() {
        let (dir, path) = shared_path("clear");
        let mut rt = runtime();
        let now = rt.host.now_ms();
        rt.cooldown_path = Some(path.clone());
        rt.cool_down(Claude, None, now);
        rt.cool_down(Codex, None, now);
        assert!(rt.cooldown_left(Claude, now).is_some());
        assert!(rt.cooldown_left(Codex, now).is_some());

        rt.clear_cooldown(Claude);

        assert!(rt.cooldown_left(Claude, now).is_none());
        assert!(rt.usable(now + 1).contains(some_model(Claude)));
        assert!(rt.cooldown_left(Codex, now).is_some());
        let on_disk = rt.host.load_cooldowns(&path);
        assert!(on_disk.active(Claude, now).is_none());
        assert!(on_disk.active(Codex, now).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn note_plan_with_headroom_clears_active_cooldown() {
        use kael_backend::domain::plan_usage::{PlanUsage, PlanWindow};

        let (dir, path) = shared_path("headroom");
        let mut rt = runtime();
        let now = rt.host.now_ms();
        rt.cooldown_path = Some(path.clone());
        rt.note_plan(Claude, PlanUsage::single("seven_day", 0.95, None));
        rt.cool_down(Claude, None, now);
        assert!(rt.cooldown_left(Claude, now).is_some());

        rt.note_plan(Claude, PlanUsage::single("seven_day", 1.0, None));
        assert!(rt.cooldown_left(Claude, now).is_some());

        rt.note_plan(Claude, PlanUsage {
            window: "seven_day".into(),
            utilization: 0.95,
            resets_at: None,
            other: Some(PlanWindow { window: "five_hour".into(), utilization: 0.09, resets_at: None }),
        });
        assert!(rt.cooldown_left(Claude, now).is_none());
        assert!(rt.host.load_cooldowns(&path).active(Claude, now).is_none());

        rt.cool_down(Claude, None, now);
        assert!(rt.cooldown_left(Claude, now).is_some());
        rt.note_plan(Claude, PlanUsage {
            window: "seven_day".into(),
            utilization: 0.95,
            resets_at: None,
            other: Some(PlanWindow { window: "five_hour".into(), utilization: 0.09, resets_at: None }),
        });
        assert!(rt.cooldown_left(Claude, now).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cool_down_falls_back_to_exhausted_plan_reset_time() {
        use kael_backend::domain::plan_usage::{PlanUsage, PlanWindow};

        let mut rt = runtime();
        let now = rt.host.now_ms();
        let short_s = now / 1000 + 2 * 3600 + 600;
        let long_s = now / 1000 + 3 * 86_400;
        rt.note_plan(Claude, PlanUsage::single("five_hour", 1.0, Some(short_s)));

        // Missing reset text falls back to the exhausted window's reset.
        rt.cool_down(Claude, None, now);
        let left = rt.cooldown_left(Claude, now).expect("cooldown active");
        assert!((2 * 3_600_000 + 598_000..=2 * 3_600_000 + 600_000).contains(&left), "got {left}");

        // Unreadable reset text (e.g. ambiguous zone abbreviation) also falls back to the exhausted plan.
        rt.cool_down(Claude, Some("2:10pm (PST)"), now);
        let left = rt.cooldown_left(Claude, now).expect("cooldown active");
        assert!((2 * 3_600_000 + 598_000..=2 * 3_600_000 + 600_000).contains(&left), "got {left}");

        // When both windows are exhausted, the later reset wins.
        rt.note_plan(Claude, PlanUsage {
            window: "five_hour".into(),
            utilization: 1.01,
            resets_at: Some(short_s),
            other: Some(PlanWindow { window: "seven_day".into(), utilization: 1.0, resets_at: Some(long_s) }),
        });
        rt.cool_down(Claude, None, now);
        let left = rt.cooldown_left(Claude, now).expect("cooldown active");
        assert!((3 * 86_400_000 - 2_000..=3 * 86_400_000).contains(&left), "got {left}");
    }
