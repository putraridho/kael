use super::*;

#[tokio::test]
async fn a_stalled_jev_connection_falls_back_locally_instead_of_hanging() {
    let url = stalled_jev().await;
    let router = Router::new(TypeSafe::with_url("test-key", &url), 1.0)
        .with_jev_timeout(std::time::Duration::from_millis(200))
        .with_top_threshold(Some(0.9));
    let started = std::time::Instant::now();
    let unclear = router.code_want("the numbers on the quarterly dashboard look off compared with last month somehow", "", 2).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "took {:?}", started.elapsed());
    assert_eq!(unclear.tier, 2, "unclear prompts fall back to the passed fallback tier");
    assert!(!unclear.confident);
    assert!(unclear.reason.starts_with("jev unavailable (timed out"), "{}", unclear.reason);
    assert!(unclear.signals.is_null());

    let concrete = router.code_want("make the button blue", "", 2).await;
    assert_eq!(concrete.tier, 1);
    assert!(concrete.confident);
    assert!(concrete.reason.starts_with("jev unavailable (timed out"), "{}", concrete.reason);
    assert!(concrete.signals.is_null());
}

#[tokio::test]
async fn unconfigured_jev_falls_back_to_local_judge_tiers() {
    let code_router = Router::new(TypeSafe::unconfigured(), 1.0);
    let hard_debug = code_router.code_want(
        "the worker crashes with a panic in the scheduler after about ten minutes and only on the second run of the nightly job",
        "",
        1,
    ).await;
    assert_eq!(hard_debug.tier, 2);
    assert!(hard_debug.confident);
    assert!(hard_debug.signals.is_null());

    let review = code_router.code_want("please review the changes in the parser module", "", 1).await;
    assert_eq!(review.tier, 2);
    assert!(review.confident);

    let security = code_router.code_want("hash passwords with bcrypt", "", 1).await;
    assert_eq!(security.tier, 2);
    assert!(security.confident);

    for prompt in [
        "explain the build pipeline",
        "rename the helper to parse_header",
        "add pagination to the orders endpoint",
        "add a loading state to the checkout button component",
    ] {
        let w = code_router.code_want(prompt, "", 2).await;
        assert_eq!(w.tier, 1, "{prompt}: {}", w.reason);
        assert!(w.confident, "{prompt}: {}", w.reason);
        assert!(w.signals.is_null());
    }

    let cheap_router = Router::new(TypeSafe::unconfigured(), 0.5);
    assert_eq!(cheap_router.code_want("explain the build pipeline", "", 2).await.tier, 0);
    assert_eq!(cheap_router.code_want("rename the helper to parse_header", "", 2).await.tier, 0);

    assert!(code_router.worker_want("explain the build pipeline", false).await.is_none());
}

/// Answers like [`answer_all`], but the tier question says `reasoning` at 0.9.
fn reasoning_hard(req: &Value) -> (u16, String) {
    let mut answers = serde_json::Map::new();
    for (name, q) in req["questions"].as_object().unwrap() {
        let a = match (q["type"].as_str(), name.as_str()) {
            (Some("choice"), _) => json!({ "choice": "reasoning", "confidence": 0.9, "probabilities": { "reasoning": 0.9 } }),
            (_, "very_hard") => json!({ "noul": 0.95 }),
            _ => json!({ "noul": 0.1 }),
        };
        answers.insert(name.clone(), a);
    }
    (200, json!({ "answers": answers }).to_string())
}

#[tokio::test]
async fn code_want_asks_every_question_in_one_request_and_goes_top_when_very_hard() {
    let (url, seen) = fake_jev(reasoning_hard).await;
    let router = router_at(&url, 2000).with_strong_threshold(0.85).with_top_threshold(Some(0.9));
    let w = router.code_want("design the retry and backoff strategy for the sync engine", "", 1).await;
    assert_eq!(w.tier, 3, "{}", w.reason);
    assert!(w.reason.starts_with("very hard (hard p 0.95): confidently reasoning"), "{}", w.reason);
    assert_eq!(w.signals.to_json()["hard_p"], 0.95);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one HTTP request, not one per question");
    let mut asked: Vec<&str> = seen[0]["questions"].as_object().unwrap().keys().map(String::as_str).collect();
    asked.sort();
    let mut expected = [Q_TIER, Q_EDIT, Q_SECURITY, Q_HARD];
    expected.sort();
    assert_eq!(asked, expected);
    assert_eq!(seen[0]["questions"][Q_TIER], code_tier_question(), "the same question `classify` and `tune` ask");
}

#[tokio::test]
async fn without_a_top_tier_very_hard_is_not_asked_and_everyday_work_stays_mid() {
    let (url, seen) = fake_jev(answer_all).await;
    let w = router_at(&url, 2000).code_want("make the sidebar collapse", "", 2).await;
    assert_eq!(w.tier, 1, "{}", w.reason);
    assert!(w.signals.to_json().get("hard_p").is_none());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0]["questions"].get(Q_HARD).is_none());
}

#[tokio::test]
async fn security_keywords_skip_the_tier_questions_but_still_ask_very_hard_under_a_top_tier() {
    let (url, seen) = fake_jev(reasoning_hard).await;
    let w = router_at(&url, 2000).with_top_threshold(Some(0.9)).code_want("rotate the JWT signing key and hash passwords with argon2", "", 1).await;
    assert_eq!(w.tier, 3, "{}", w.reason);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["questions"].as_object().unwrap().keys().collect::<Vec<_>>(), [Q_HARD]);
    }
    let (url, seen) = fake_jev(reasoning_hard).await;
    let w = router_at(&url, 2000).code_want("rotate the JWT signing key and hash passwords with argon2", "", 1).await;
    assert_eq!((w.tier, w.reason.as_str()), (2, "security-sensitive"));
    assert!(seen.lock().unwrap().is_empty(), "nothing to ask");
}

#[tokio::test]
async fn code_mode_sends_the_picture_with_its_batch() {
    use crate::domain::routing_image::{ImageFormat, RoutingImage};
    let (url, seen) = fake_jev(reasoning_hard).await;
    let shot = RoutingImage { format: ImageFormat::Jpeg, bytes: b"hi".to_vec() };
    let w = router_at(&url, 2000).with_strong_threshold(0.85).code_want_seeing("fix this", "", 1, std::slice::from_ref(&shot)).await;
    assert_eq!(w.tier, 2, "{}", w.reason);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "still one request");
    assert_eq!(seen[0]["assets"]["attached-image-1"]["format"], "jpeg");
}

#[tokio::test]
async fn hard_work_is_not_called_security_work_and_security_work_says_so_in_its_reason() {
    use crate::application::judge::code_want::tier_want;
    use crate::domain::want::SECURITY_REASONS;
    let (url, _) = fake_jev(reasoning_hard).await;
    let jev = router_at(&url, 2000).with_strong_threshold(0.85).with_top_threshold(Some(0.9));
    let offline = Router::new(TypeSafe::unconfigured(), 1.0);
    for (request, security) in [
        ("design the retry and backoff strategy for the sync engine", false),
        ("please review the changes in the parser module", false),
        ("hash passwords with bcrypt", true),
    ] {
        for router in [&jev, &offline] {
            let want = router.code_want(request, "", 1).await;
            assert!(want.tier >= 1 && want.security == security, "{request}: {}", want.reason);
            assert_eq!(SECURITY_REASONS.iter().any(|r| want.reason.contains(r)), security, "{request}: {}", want.reason);
        }
    }
    let edits_auth = |confidence: f64, choice: &str| json!({ Q_TIER: { "choice": choice, "confidence": confidence, "probabilities": {} }, Q_EDIT: { "noul": 0.9 }, Q_SECURITY: { "noul": 0.1 } });
    for answers in [edits_auth(0.9, "reasoning"), edits_auth(0.9, "standard")] {
        let want = tier_want(&answers, Security::Weak, 0.85).unwrap();
        assert!(want.security && want.reason.contains("changes auth/session code"), "{}", want.reason);
        assert!(!tier_want(&answers, Security::None, 0.85).unwrap().security);
    }
}
