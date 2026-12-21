use super::*;

#[tokio::test]
async fn a_stalled_jev_connection_keeps_the_current_model_instead_of_hanging() {
    let url = stalled_jev().await;
    let router = Router::new(TypeSafe::with_url("test-key", &url), 1.0)
        .with_jev_timeout(std::time::Duration::from_millis(200))
        .with_top_threshold(Some(0.9));
    let started = std::time::Instant::now();
    let w = router.code_want("why does the upload hang on large files", "", 2).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "took {:?}", started.elapsed());
    assert_eq!(w.tier, 2, "keeps the fallback (current) tier");
    assert!(!w.confident);
    assert!(w.reason.starts_with("jev unavailable (timed out"), "{}", w.reason);
    assert!(w.signals.is_null());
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
