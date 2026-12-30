use cpt::{audit, queue, CompartmentId};
#[test]
fn concurrent_replies_accept_exactly_one_answer() {
    for _ in 0..10 {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let s = root.join("state");
        let c = root.join("config");
        std::fs::create_dir_all(&c).unwrap();
        let name = CompartmentId::new("company-a").unwrap();
        let id = queue::put(root, &s, &name, queue::Kind::Answer, "test", &[], "bench", false, 123).unwrap();
        let bar = std::sync::Barrier::new(16);
        let results = std::thread::scope(|scope| {
            let tasks = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        bar.wait();
                        queue::answer(root, &s, &c, &id, "reply", "", "person:bench", "terminal", 124).map_err(|e| e.to_string())
                    })
                })
                .collect::<Vec<_>>();
            tasks.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
        let errors = results.into_iter().filter_map(Result::err).collect::<std::collections::HashSet<_>>();
        assert_eq!(errors.len(), 1);
        assert!(errors.iter().all(|e| e.contains("answered")), "{errors:?}");
        assert_eq!(queue::get(&s, &id).unwrap().state, queue::State::Answered);
        assert_eq!(audit::verify(root).unwrap().lines, 1);
    }
}

#[test]
fn concurrent_insertions_keep_every_id_and_subject() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let state = root.join("state");
    let compartment = CompartmentId::new("company-a").unwrap();
    let barrier = std::sync::Barrier::new(16);
    let insert = |i| {
        barrier.wait();
        let source = format!("source-{i}");
        let id = queue::put(root, &state, &compartment, queue::Kind::Answer, "test", &[], &source, false, 123).unwrap();
        (id, source)
    };
    let entries = std::thread::scope(|scope| {
        let threads = (0..16).map(|i| scope.spawn(move || insert(i))).collect::<Vec<_>>();
        threads.into_iter().map(|task| task.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(queue::all(&state).unwrap().len(), entries.len());
    for (id, source) in entries {
        assert_eq!(queue::get(&state, &id).unwrap().from, source);
    }
}

#[path = "support/tree.rs"]
mod tree;

#[test]
fn failed_decision_after_sync_leaves_exactly_one_open_question() {
    use cpt::work::{self, Criterion};
    let t = tree::Tree::new();
    t.label("b", "b", "");
    let p = work::Place { root: t.root.clone(), dir: t.root.join("b"), compartment: CompartmentId::new("b").unwrap() };
    let wid = work::open(&p, "work", vec![Criterion::Ask("ready?".into())], "person:t").unwrap();
    work::deliver(&p, &wid, "", "person:t").unwrap();
    let q = queue::sync(&t.root, &t.state, 10).unwrap().pop().unwrap();
    let lock = t.root.join(audit::AUDIT_DIR).join("acceptance").join(format!("b-{wid}.lock"));
    std::thread::scope(|scope| {
        let guard = cpt::platform::lock_file(&lock).unwrap();
        let worker = scope.spawn(|| queue::answer(&t.root, &t.state, &t.config, &q.id, "accept", "", "person:t", "terminal", 11));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while queue::get(&t.state, &q.id).unwrap().state != queue::State::Answered {
            assert!(std::time::Instant::now() < deadline && !worker.is_finished());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // The same snapshot occurs when a claimant stops before doing the work.
        queue::sync(&t.root, &t.state, 12).unwrap();
        drop(guard);
        assert!(worker.join().unwrap().unwrap_err().to_string().contains("check to run"));
    });
    let list = queue::sync(&t.root, &t.state, 13).unwrap();
    let open = list.iter().filter(|x| x.subject == q.subject && x.state == queue::State::Open).collect::<Vec<_>>();
    assert_eq!(open.len(), 1);
    queue::answer(&t.root, &t.state, &t.config, &open[0].id, "rework", "", "person:t", "terminal", 14).unwrap();
    assert_eq!(work::show(&p, &wid).unwrap().status, work::Status::Open);
    assert!(!queue::sync(&t.root, &t.state, 15).unwrap().iter().any(|x| x.subject == q.subject && x.state == queue::State::Open));
}

#[cfg(unix)]
#[test]
fn restart_after_claim_does_not_execute_the_interrupted_decision() {
    use cpt::work::{self, Criterion, Status};
    let t = tree::Tree::new();
    t.label("b", "b", "");
    let p = work::Place { root: t.root.clone(), dir: t.root.join("b"), compartment: CompartmentId::new("b").unwrap() };
    let wid = work::open(&p, "work", vec![Criterion::Ask("ready?".into())], "person:t").unwrap();
    work::deliver(&p, &wid, "", "person:t").unwrap();
    let now = cpt::clock::now_unix();
    let q = queue::sync(&t.root, &t.state, now).unwrap().pop().unwrap();
    let token = tree::console_grant(&t.state, &t.root);
    let answer = |id: &str, word: &str| {
        let mut cmd = t.cpt("");
        cmd.args(["queue", "answer", id, word]).env(cpt::console::ENV, &token).stdin(std::process::Stdio::null());
        cmd
    };
    let guard = cpt::platform::lock_file(&t.root.join(audit::AUDIT_DIR).join("acceptance").join(format!("b-{wid}.lock"))).unwrap();
    let mut child = answer(&q.id, "reject").spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let claimed = loop {
        if queue::get(&t.state, &q.id).is_ok_and(|x| x.state == queue::State::Answered) {
            break true;
        }
        if child.try_wait().unwrap().is_some() || std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let killed = child.kill();
    let status = child.wait().unwrap();
    drop(guard);
    assert!(claimed && killed.is_ok() && !status.success(), "{status}");
    assert_eq!(work::show(&p, &wid).unwrap().status, Status::Delivered);
    let fresh = queue::sync(&t.root, &t.state, now + 1).unwrap();
    let open = fresh.iter().filter(|x| x.state == queue::State::Open && x.subject == q.subject).collect::<Vec<_>>();
    assert_eq!(open.len(), 1);
    assert_ne!(open[0].id, q.id);
    assert!(!answer(&q.id, "reject").output().unwrap().status.success());
    assert!(answer(&open[0].id, "rework").output().unwrap().status.success());
    assert_eq!(work::show(&p, &wid).unwrap().status, Status::Open);
    let rows = audit::read(&t.root, None, None).unwrap();
    assert_eq!(rows.iter().filter(|x| x["event"] == "verdict" && x["work"] == wid).count(), 1);
    audit::verify(&t.root).unwrap();
}
