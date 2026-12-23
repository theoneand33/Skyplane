//! The loop that hands out a compositor's events, with a program that plays the compositor's part.

use cg_desktop::wayland::dispatch;
use std::cell::Cell;
use std::future::poll_fn;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::pin::pin;
use std::time::Duration;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle};

/// How many globals the compositor offered.
struct Offered(tokio::sync::watch::Sender<usize>);

impl Dispatch<WlRegistry, ()> for Offered {
    fn event(offered: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { .. } = event {
            offered.0.send_modify(|count| *count += 1);
        }
    }
}

/// The registry, which is the first object a client makes, offers a `wl_seat`.
fn offer(compositor: &mut UnixStream, name: u32) {
    const REGISTRY: u32 = 2;
    const LENGTH: u32 = 28;
    let head = [REGISTRY, LENGTH << 16, name, 8].map(u32::to_ne_bytes);
    compositor.write_all(&[head.as_flattened(), b"wl_seat\0", &1_u32.to_ne_bytes()].concat()).unwrap();
}

/// A loop that never rests also never gives its thread back, so it has one of its own here.
#[test]
fn it_hands_out_every_event_and_rests_between_them() {
    let (report, reported) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        report.send(runtime.block_on(polls_while_nothing_comes()))
    });
    let polls = reported.recv_timeout(Duration::from_secs(20)).expect("the loop leaves time for other work");
    // Waking for the pause itself polls it too.
    assert!(polls <= 3, "polled {polls} times though nothing came");
}

async fn polls_while_nothing_comes() -> usize {
    let (ours, mut compositor) = UnixStream::pair().unwrap();
    let connection = Connection::from_socket(ours).unwrap();
    let queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let (sender, mut offered) = tokio::sync::watch::channel(0);

    let mut events = pin!(dispatch(connection, queue, Offered(sender)));
    let polls = Cell::new(0);
    let counted = poll_fn(|context| {
        polls.set(polls.get() + 1);
        events.as_mut().poll(context)
    });
    let play = async {
        for name in 1..=3 {
            offer(&mut compositor, name);
            let arrived = offered.wait_for(|count| *count == name as usize);
            tokio::time::timeout(Duration::from_secs(5), arrived).await.expect("the event").unwrap();
        }
        let before = polls.get();
        tokio::time::sleep(Duration::from_millis(200)).await;
        polls.get() - before
    };
    tokio::select! {
        ended = counted => panic!("the compositor is still there: {ended:?}"),
        polls = play => polls,
    }
}
