//! Many hosts, each sampling on its own clock, draw the window together.

use super::super::{Error, GPU, Monitor, Reading, SystemLoad, Taken, cadence, gpu_wanted};
use super::Sample;
use crate::{
    host_feed::{Feed, Pool},
    usage::Host,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_millis(16);

/// `count` remote hosts whose answers the test publishes itself.
fn hosts(count: usize) -> (SystemLoad, Vec<Host>, Vec<Arc<Feed<Taken>>>) {
    let pool = Pool::default();
    let mut load = SystemLoad::default();
    let mut hosts = Vec::new();
    let mut feeds = Vec::new();
    for index in 0..count {
        let host = Host::Ssh(format!("build-{index:02}"));
        let worker = pool.read(&host, 4, |feed| {
            feeds.push(feed);
            true
        });
        load.monitors.insert(
            host.clone(),
            Monitor {
                worker,
                reading: Reading::default(),
                only: false,
            },
        );
        hosts.push(host);
    }
    (load, hosts, feeds)
}

fn sample(cpu: f32) -> crate::Result<Taken> {
    Ok(Taken {
        sample: Sample {
            cpu: Some(cpu),
            ..Sample::default()
        },
        bedside: false,
        trend: super::super::history::Trend::default(),
        interval: Some(cadence::DEFAULT),
        glance: None,
    })
}

#[test]
fn newer_samples_of_many_hosts_draw_once_per_interval() {
    let (mut load, hosts, feeds) = hosts(14);
    let start = Instant::now();
    for feed in &feeds {
        assert!(feed.publish(sample(1.)));
    }
    assert!(
        load.poll_at(hosts.clone(), false, start),
        "first samples show at once"
    );
    // Each host's next sample lands on a frame of its own.
    let mut at = start;
    let mut draws = 0;
    for (index, feed) in feeds.iter().enumerate() {
        assert!(feed.publish(sample(index as f32)));
        at += FRAME;
        draws += usize::from(load.poll_at(hosts.clone(), false, at));
    }
    assert_eq!(draws, 0, "newer samples wait for the interval");
    assert_eq!(
        load.get(&hosts[13])
            .and_then(Reading::latest)
            .and_then(|s| s.cpu),
        Some(13.),
        "but are taken meanwhile"
    );
    assert!(
        load.poll_at(hosts.clone(), false, start + cadence::DEFAULT),
        "all are drawn together"
    );
    assert!(
        !load.poll_at(hosts, false, start + cadence::DEFAULT + FRAME),
        "nothing is left to draw"
    );
}

#[test]
fn a_failure_or_a_dropped_host_draws_at_once() {
    let (mut load, hosts, feeds) = hosts(2);
    let start = Instant::now();
    for feed in &feeds {
        assert!(feed.publish(sample(1.)));
    }
    assert!(load.poll_at(hosts.clone(), false, start));
    let unreachable = Error::Remote(Box::new(sheprd_usage::Error::Unreachable.into()));
    assert!(feeds[0].publish(Err(unreachable.into())));
    assert!(
        load.poll_at(hosts.clone(), false, start + FRAME),
        "a host that stops answering shows it at once"
    );
    assert!(
        load.poll_at(hosts[1..].to_vec(), false, start + FRAME * 2),
        "so does a host no longer listed"
    );
}

#[test]
fn a_window_asking_for_the_gpu_is_not_overruled_by_one_that_does_not() {
    let (mut asking, mut stale) = (SystemLoad::default(), SystemLoad::default());
    asking.poll(std::iter::empty(), true);
    stale.poll(std::iter::empty(), false);
    stale.poll(std::iter::empty(), false);
    assert!(gpu_wanted(), "one window asking is enough");
    let id = asking.id;
    drop(asking);
    assert!(
        !GPU.lock().unwrap().contains_key(&id),
        "a closed window asks for nothing"
    );
}

/// A host read every second redraws every second; the others' samples
/// join those redraws.
#[test]
fn a_host_sampled_every_second_redraws_every_second() {
    let (mut load, hosts, feeds) = hosts(2);
    let start = Instant::now();
    let every = |seconds| {
        Ok(Taken {
            interval: Some(Duration::from_secs(seconds)),
            ..Taken::default()
        })
    };
    assert!(feeds[0].publish(every(1)));
    assert!(feeds[1].publish(every(2)));
    assert!(load.poll_at(hosts.clone(), false, start));
    assert!(feeds[0].publish(every(1)));
    assert!(!load.poll_at(hosts.clone(), false, start + FRAME));
    assert!(load.poll_at(hosts, false, start + Duration::from_secs(1)));
}
