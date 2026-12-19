// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn row(id: &str, expires: i64) -> PlanRow {
    PlanRow {
        id: id.into(),
        kind: PlanKind::Cleanup,
        created_at: Timestamp(10),
        expires_at: Timestamp(expires),
        ops_json: "[1]".into(),
        issues_json: "[]".into(),
        validated_at: Some(Timestamp(11)),
        status: PlanStatus::Open,
    }
}

#[test]
fn a_plan_round_trips() {
    let mut db = StateDb::open_in_memory().unwrap();
    db.put_plan(&row("p1", 100)).unwrap();
    assert_eq!(db.plan("p1").unwrap(), Some(row("p1", 100)));
    assert_eq!(db.plan("nope").unwrap(), None);
}

#[test]
fn a_plan_is_claimed_once() {
    let mut db = StateDb::open_in_memory().unwrap();
    db.put_plan(&row("p1", 100)).unwrap();
    let resolved = PlanBody {
        ops_json: "[2]".into(),
        issues_json: "[3]".into(),
        validated_at: Some(Timestamp(50)),
    };
    assert!(db.claim_plan("p1", &resolved).unwrap());
    assert!(
        !db.claim_plan("p1", &resolved).unwrap(),
        "a second claim loses"
    );
    let stored = db.plan("p1").unwrap().unwrap();
    assert_eq!(stored.status, PlanStatus::Applied);
    assert_eq!(stored.ops_json, "[2]", "the plan that ran is the one kept");
}

#[test]
fn a_released_plan_is_open_again_as_it_was() {
    let mut db = StateDb::open_in_memory().unwrap();
    let original = row("p1", 100);
    db.put_plan(&original).unwrap();
    let resolved = PlanBody {
        ops_json: "[2]".into(),
        issues_json: "[]".into(),
        validated_at: None,
    };
    assert!(db.claim_plan("p1", &resolved).unwrap());
    db.release_plan("p1", &PlanBody::of(&original)).unwrap();
    assert_eq!(db.plan("p1").unwrap(), Some(original));
}

#[test]
fn only_open_plans_are_discarded_or_expired() {
    let mut db = StateDb::open_in_memory().unwrap();
    db.put_plan(&row("a", 100)).unwrap();
    db.put_plan(&row("b", 100)).unwrap();
    assert!(
        db.set_open_plan_status("a", PlanStatus::Discarded, Timestamp(30))
            .unwrap()
    );
    assert!(
        !db.set_open_plan_status("a", PlanStatus::Expired, Timestamp(30))
            .unwrap()
    );
    assert_eq!(db.plan("a").unwrap().unwrap().status, PlanStatus::Discarded);
    assert_eq!(db.plan("b").unwrap().unwrap().status, PlanStatus::Open);
}

#[test]
fn the_sweep_expires_open_plans_past_their_time_and_prunes_old_closed_ones() {
    let mut db = StateDb::open_in_memory().unwrap();
    db.put_plan(&row("late", 100)).unwrap();
    db.put_plan(&row("fresh", 1_000)).unwrap();
    assert_eq!(db.expire_plans(Timestamp(100)).unwrap(), 1);
    assert_eq!(
        db.plan("late").unwrap().unwrap().status,
        PlanStatus::Expired
    );
    assert_eq!(db.plan("fresh").unwrap().unwrap().status, PlanStatus::Open);

    // Closed plans are pruned by when they closed; an open one never is.
    assert_eq!(db.prune_plans(Timestamp(100)).unwrap(), 0);
    assert_eq!(db.prune_plans(Timestamp(101)).unwrap(), 1);
    assert!(db.plan("late").unwrap().is_none());
    assert!(db.plan("fresh").unwrap().is_some());
}

#[test]
fn a_plan_is_pruned_a_while_after_it_closed_not_after_it_was_made() {
    let mut db = StateDb::open_in_memory().unwrap();
    db.put_plan(&row("p", 1_000)).unwrap(); // made at 10
    assert!(
        db.set_open_plan_status("p", PlanStatus::Discarded, Timestamp(500))
            .unwrap()
    );
    assert_eq!(db.prune_plans(Timestamp(500)).unwrap(), 0, "closed at 500");
    assert_eq!(db.prune_plans(Timestamp(501)).unwrap(), 1);

    db.put_plan(&row("q", 1_000)).unwrap();
    let body = PlanBody {
        ops_json: "[]".into(),
        issues_json: "[]".into(),
        validated_at: None,
    };
    assert!(db.claim_plan("q", &body).unwrap());
    db.close_plan("q", Timestamp(700)).unwrap();
    assert_eq!(db.prune_plans(Timestamp(700)).unwrap(), 0);
    assert_eq!(db.prune_plans(Timestamp(701)).unwrap(), 1);
}

#[test]
fn only_the_newest_open_plans_are_kept() {
    let mut db = StateDb::open_in_memory().unwrap();
    for (n, id) in ["a", "b", "c", "d"].into_iter().enumerate() {
        let mut r = row(id, 10_000);
        r.created_at = Timestamp(n as i64);
        db.put_plan(&r).unwrap();
    }
    assert_eq!(db.discard_oldest_open_plans(2, Timestamp(50)).unwrap(), 2);
    let status = |id: &str| db.plan(id).unwrap().unwrap().status;
    assert_eq!(status("a"), PlanStatus::Discarded);
    assert_eq!(status("b"), PlanStatus::Discarded);
    assert_eq!(status("c"), PlanStatus::Open);
    assert_eq!(status("d"), PlanStatus::Open);
}

#[test]
fn a_batch_for_a_plan_is_found() {
    let db = StateDb::open_in_memory().unwrap();
    assert!(!db.has_batch_for_plan("p").unwrap());
    db.conn()
        .execute("INSERT INTO batch (plan_id, source_kind, status, created_at, op_count, bytes) VALUES ('p', 'cleanup', 'running', 1, 1, 0)", [])
        .unwrap();
    assert!(db.has_batch_for_plan("p").unwrap());
}
