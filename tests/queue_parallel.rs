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
