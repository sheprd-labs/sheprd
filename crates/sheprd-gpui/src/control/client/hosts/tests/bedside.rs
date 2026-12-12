use super::*;

fn load(bedside: bool) -> Reply {
    Reply::System {
        load: Some(Box::new(LoadInfo {
            host: "box".into(),
            cpu_percent: Some(25.),
            memory_used: None,
            memory_total: None,
            cores: None,
            load: None,
            uptime_seconds: None,
            disk_available: None,
            disk_total: None,
            gpu_count: None,
            gpu_percent: None,
            gpu_memory_used: None,
            gpu_memory_total: None,
            bedside,
            interval_seconds: None,
        })),
        note: None,
    }
}

#[test]
fn system_text_names_bedside_when_it_supplied_the_sample() {
    assert_eq!(
        text::system(&load(true)),
        "box\n  CPU     25%\n  Source  bedside"
    );
    assert_eq!(text::system(&load(false)), "box\n  CPU     25%");
}

#[test]
fn bedside_is_left_out_of_json_unless_it_supplied_the_sample() {
    let without = serde_json::to_string(&load(false)).unwrap();
    assert!(!without.contains("bedside"), "{without}");
    let with = serde_json::to_string(&load(true)).unwrap();
    assert!(with.contains("\"bedside\":true"), "{with}");
    // A build before bedside sends no field, which reads as false.
    let parsed: Reply = serde_json::from_str(&without).unwrap();
    assert_eq!(parsed, load(false));
}

/// How often the host is sampled shows after its source, in whole seconds
/// when it is a whole number.
#[test]
fn system_text_says_how_often_the_host_is_sampled() {
    let every = |seconds| {
        let mut reply = load(true);
        if let Reply::System {
            load: Some(info), ..
        } = &mut reply
        {
            info.interval_seconds = Some(seconds);
        }
        text::system(&reply)
    };
    assert_eq!(
        every(1.),
        "box\n  CPU     25%\n  Source  bedside\n  Every   1 s"
    );
    assert!(every(1.5).ends_with("Every   1.5 s"));
    assert!(every(2.25).ends_with("Every   2.25 s"));
    let json = serde_json::to_string(&load(false)).unwrap();
    assert!(!json.contains("interval_seconds"), "{json}");
}
