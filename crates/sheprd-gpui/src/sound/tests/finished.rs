//! A finished agent sounds softer than one that needs the user.
use super::*;
use crate::config::FinishedSound;

/// The volume a notification of `kind` plays at, or None when it is silent.
fn volume(finished: FinishedSound, kind: Kind, sound: Sound) -> Option<u8> {
    let (service, volumes) = Service::recording_volume();
    service.configure(SoundConfig {
        finished,
        volume: 50,
        ..Default::default()
    });
    let notify = |kind, sound| {
        service.request(PlaybackRequest::Notification {
            boot: None,
            event: SemanticNotification {
                sound: Some(sound),
                ..event(kind)
            },
        })
    };
    assert!(notify(kind, sound));
    // Always audible, so what played before it is known without waiting.
    service.preview();
    let first = volumes.recv_timeout(Duration::from_secs(10)).unwrap();
    volumes
        .recv_timeout(Duration::from_millis(500))
        .is_ok()
        .then_some(first)
}

#[test]
fn only_finished_agents_follow_the_finished_setting() {
    use FinishedSound::{Full, Off, Soft};
    for (finished, expected) in [(Soft, Some(20)), (Full, Some(50)), (Off, None)] {
        assert_eq!(volume(finished, Kind::Finished, Sound::Done), expected);
    }
    assert_eq!(volume(Off, Kind::NeedsAttention, Sound::Request), Some(50));
    assert_eq!(volume(Off, Kind::Custom, Sound::Done), Some(50));
}

#[test]
fn a_soft_sound_stays_audible_and_silence_stays_silent() {
    let at = |volume| {
        SoundConfig {
            volume,
            ..Default::default()
        }
        .notification_volume(Sound::Done)
    };
    assert_eq!([at(0), at(1), at(100)], [0, 1, 40]);
}
