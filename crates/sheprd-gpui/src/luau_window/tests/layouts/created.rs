//! A layout made with **+ New** shows in the window that made it, and in no
//! other.
use super::{
    Data, Roots, Workspace, create_layout, custom_layout_host_data, layout_created, layouts_host,
    mounts,
};

/// A layout that shows only `module` beside the terminals.
fn slot_layout(slug: &str, module: &str) -> Data {
    Data::map([
        ("id", format!("custom:{slug}").into()),
        ("slug", slug.into()),
        ("name", slug.into()),
        ("custom", true.into()),
        (
            "left",
            Data::map([("mod", module.into()), ("width", 320_f64.into())]),
        ),
    ])
}

fn publish_layouts(workspace: &mut Workspace, layouts: Vec<Data>, last: &str) {
    let created = layouts.len() as f64;
    workspace.set_host(
        "sheprd_layouts",
        Data::map([
            ("layouts", Data::List(layouts)),
            ("created_seq", created.into()),
            ("last_created", last.into()),
        ]),
    );
    workspace.flush();
}

fn shows(workspace: &Workspace, module: &str) -> bool {
    let mut found = Vec::new();
    let view = workspace.shell().view();
    mounts(
        view.unwrap_or_else(|| panic!("missing shell view")),
        &mut found,
    );
    found.contains(&module)
}

#[test]
fn a_window_keeps_the_layout_it_made_when_another_makes_one() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("moonframe/app");
    let mut workspace = Workspace::open(Roots::new([root]), true);
    workspace.set_host("sheprd", layouts_host(true, false));
    let (mine, other) = (
        slot_layout("mine", "pipeline"),
        slot_layout("other", "war_room"),
    );
    create_layout(&mut workspace, "Mine");
    publish_layouts(&mut workspace, vec![mine.clone()], "custom:mine");
    layout_created(&mut workspace, "custom:mine");
    assert!(shows(&workspace, "pipeline"));

    publish_layouts(&mut workspace, vec![mine, other], "custom:other");
    assert!(shows(&workspace, "pipeline"));
    assert!(!shows(&workspace, "war_room"));
}

#[test]
fn a_layout_that_could_not_be_made_leaves_the_window_as_it_was() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("moonframe/app");
    let mut workspace = Workspace::open(Roots::new([root]), true);
    workspace.set_host("sheprd", layouts_host(true, false));
    let (kept, other) = (
        slot_layout("kept", "pipeline"),
        slot_layout("other", "war_room"),
    );
    publish_layouts(&mut workspace, vec![kept.clone()], "custom:kept");
    workspace.send(
        "shell",
        "shell",
        Data::map([("set_window_layout", "custom:kept".into())]),
    );
    // The provider answers nothing; another window's then succeeds.
    create_layout(&mut workspace, "Mine");
    assert!(shows(&workspace, "pipeline"));
    publish_layouts(&mut workspace, vec![kept, other], "custom:other");
    assert!(shows(&workspace, "pipeline"));
}

#[test]
fn a_layout_another_window_made_is_listed_but_not_shown() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("moonframe/app");
    let mut workspace = Workspace::open(Roots::new([root]), true);
    workspace.set_host("sheprd", layouts_host(true, false));
    workspace.set_host(
        "sheprd_layouts",
        custom_layout_host_data(1.0, Some("custom:deep-review")),
    );
    workspace.flush();
    let mut found = Vec::new();
    let view = workspace.shell().view();
    mounts(
        view.unwrap_or_else(|| panic!("missing shell view")),
        &mut found,
    );
    assert!(!found.contains(&"pipeline"), "{found:?}");
}
