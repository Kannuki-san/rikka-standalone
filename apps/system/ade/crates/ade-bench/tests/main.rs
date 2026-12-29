use std::sync::mpsc::{Sender, channel};

use ade_bench::{Bench, Craft, Engine, Told, replaceable};
use rikka_tool::Reply;

struct Counter {
    count: u32,
    told: Sender<String>,
}

impl Craft for Counter {
    type Order = u32;

    const NAME: &'static str = "counting workshop";

    fn begins(&self, order: &u32) {
        let _ = self.told.send(format!("begins {order}"));
    }

    fn carry_out(&mut self, order: u32) -> Told<Reply> {
        assert_ne!(order, 13, "an unlucky order");
        self.count += order;
        Ok(Reply::new(self.count.to_string()))
    }

    fn ends(&self, is_refused: bool) {
        let _ = self.told.send(format!("ends, refused: {is_refused}"));
    }

    fn refresh(&mut self) {
        self.count = 0;
    }

    fn rest(self) {
        let _ = self.told.send("rests".to_owned());
    }
}

#[test]
fn orders_are_carried_out_in_turn_and_outlive_a_panic() {
    let (told, seen) = channel();
    let bench = Bench::open(|_| Counter { count: 0, told }).expect("a bench");
    let ask = |order: u32| {
        let (answer, answered) = channel();
        bench.order(order, move |reply| {
            let _ = answer.send(reply.map(|reply| reply.text().to_owned()));
        });
        answered.recv().expect("an answer")
    };
    assert_eq!(ask(2).as_deref(), Ok("2"));
    let refusal = ask(13).expect_err("it panics");
    assert!(refusal.contains("counting workshop"), "{refusal}");
    assert_eq!(ask(3).as_deref(), Ok("5"));
    let refresh = bench.refresher();
    refresh();
    assert_eq!(ask(1).as_deref(), Ok("1"));

    drop(bench);
    refresh();
    let seen: Vec<String> = seen.try_iter().collect();
    assert_eq!(
        seen[..4],
        [
            "begins 2",
            "ends, refused: false",
            "begins 13",
            "ends, refused: true"
        ]
    );
    assert_eq!(seen.last().map(String::as_str), Some("rests"));
}

#[test]
fn an_engine_is_opened_once_and_keeps_its_refusal() {
    let mut open = Engine::new(|| Ok(1));
    *open.get().expect("it opens") += 1;
    assert_eq!(open.get(), Ok(&mut 2));
    let mut broken = Engine::<u32>::new(|| Err("no device".to_owned()));
    for _ in 0..2 {
        let refusal = broken.get().expect_err("it does not open");
        assert!(refusal.contains("no device"), "{refusal}");
    }
}

#[test]
fn a_file_is_replaced_only_when_told_to() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("new/film.mp4");
    replaceable(&path, false).expect("nothing is there");
    std::fs::write(&path, "film").expect("the folder was made");
    assert!(replaceable(&path, false).is_err());
    replaceable(&path, true).expect("told to");
}
