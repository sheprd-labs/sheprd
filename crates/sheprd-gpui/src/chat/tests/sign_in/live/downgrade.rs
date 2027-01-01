//! Real terminal daemon, isolated socket, and the same private configuration
//! before and after a rollback to a helper which predates Moltis.
use super::restart::{install, manage, save, unused};
use super::*;
use sheprd_client::providers::{self, Operation};
use sheprd_core_client::{Core, Endpoint, wire::Run};

struct Daemon<'a> {
    child: Child,
    binary: PathBuf,
    root: &'a Path,
}

impl<'a> Daemon<'a> {
    fn command(binary: &Path, root: &Path) -> std::process::Command {
        let mut cmd = sheprd_client::new_command(binary);
        cmd.current_dir(root)
            .env_clear()
            .env("HOME", root)
            .env("PATH", root.join("bin"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("HC_SESSION", "desktop-profile-test")
            .env("HC_SOCKET", root.join("private.sock"))
            .env("SHEPRD_PROVIDER_PROFILE", "simple");
        cmd
    }

    fn start(root: &'a Path) -> (Self, Core) {
        let binary = PathBuf::from(std::env::var_os("HERDR_CORE_TEST_BINARY").unwrap());
        assert!(binary.is_absolute() && binary.is_file());
        let child = Self::command(&binary, root)
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut daemon = Self {
            child,
            binary,
            root,
        };
        let endpoint = Endpoint {
            socket: root.join("private.sock"),
            session: "desktop-profile-test".into(),
        };
        let start = Instant::now();
        loop {
            if let Ok(core) = Core::connect(&endpoint) {
                return (daemon, core);
            }
            assert!(
                daemon.child.try_wait().unwrap().is_none() && start.elapsed() < WAIT,
                "private terminal daemon failed"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn tab(&self, core: &Core, agent: chat::Agent) -> (String, PathBuf) {
        let endpoint = EndpointId::random();
        let spawn = core_pane::spawn(
            (agent, AgentChoice::Fixed),
            &self.root.join("sheprd-acp"),
            &endpoint,
            &Default::default(),
        );
        let terminal = core
            .run(&Run {
                argv: &spawn.argv,
                cwd: self.root.to_str(),
                env: spawn
                    .env
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect(),
                labels: spawn
                    .labels
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect(),
                ..Default::default()
            })
            .unwrap();
        let path = endpoint_path(self.root, &endpoint);
        wait_until(|| path.exists());
        (terminal.address, path)
    }
}

impl Drop for Daemon<'_> {
    fn drop(&mut self) {
        let _ = Self::command(&self.binary, self.root)
            .args(["server", "stop"])
            .output();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn inventory(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext, root: &Path, moltis: bool) {
    let host = view.update(cx, |w, cx| {
        let id = w.endpoints[w.selected_endpoint].id.clone();
        w.config.features.lumen = true;
        w.chats.program = crate::chat::Program::Found(root.join("isolated"));
        w.probe_chat_agents_for(&id, true, cx);
        id
    });
    wait_until(|| {
        cx.run_until_parked();
        view.read_with(cx, |w, _| !w.chats.agents.is_probing(&host))
    });
    view.read_with(cx, |w, _| {
        let agents = w.probed_chat_agents().unwrap();
        assert_eq!(agents.contains(&chat::Agent::Moltis), moltis);
        assert!(agents.contains(&chat::Agent::Opencode));
        assert_eq!(w.chat_agent_missing(chat::Agent::Moltis), !moltis);
        assert!(!w.chat_agent_missing(chat::Agent::Opencode));
    });
}

#[gpui::test]
#[ignore = "needs HERDR_CORE_TEST_BINARY, SHEPRD_TEST_MOLTIS_ACP, SHEPRD_TEST_LEGACY_ACP and /usr/bin/python3"]
fn real_core_tab_rollback_keeps_an_external_agent_usable(cx: &mut TestAppContext) {
    rollback(cx, false);
}

#[gpui::test]
#[ignore = "needs HERDR_CORE_TEST_BINARY, SHEPRD_TEST_MOLTIS_ACP with runtime rollback and /usr/bin/python3"]
fn runtime_rollback_in_daemon_preserves_external_agent(cx: &mut TestAppContext) {
    rollback(cx, true);
}

fn rollback(cx: &mut TestAppContext, runtime: bool) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let root = home.path();
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink("/usr/bin/uname", bin.join("uname")).unwrap();
    // No real agent installation, shell setup or credentials are visible.
    crate::test_executable::write(bin.join("opencode"),r#"#!/usr/bin/python3 -I
import json,sys
for line in sys.stdin:
    r=json.loads(line)
    if "id" not in r: continue
    result={}
    if r["method"]=="initialize": result={"protocolVersion":1,"agentCapabilities":{}}
    if r["method"]=="session/new": result={"sessionId":"fixture"}
    if r["method"]=="session/prompt":
        update={"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"External fixture answered"}}
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fixture","update":update}}),flush=True)
        result={"stopReason":"end_turn"}
    print(json.dumps({"jsonrpc":"2.0","id":r["id"],"result":result}),flush=True)
"#,0o700).unwrap();
    install(root, "SHEPRD_TEST_MOLTIS_ACP");
    let (saved, listener) = save(root, None);
    let (daemon, core) = Daemon::start(root);
    {
        let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
        inventory(&view, cx, root, true);
        let (tab, path) = daemon.tab(&core, chat::Agent::Moltis);
        wait_until(|| {
            overlay::poll_path(&view, path.clone(), cx);
            view.read_with(cx, |w, _| {
                w.chats.pane("w1:p1").is_some_and(|p| {
                    let t = p.session.transcript();
                    t.status == Status::Idle
                        && t.current_choice(OptionCategory::Model)
                            == saved.default_choice.as_deref()
                })
            })
        });
        type_in(&view, "keep this draft", cx);
        core.kill(&tab).unwrap();
        if runtime {
            std::fs::write(root.join("disabled"), []).unwrap();
        } else {
            install(root, "SHEPRD_TEST_LEGACY_ACP");
        }
        assert!(matches!(
            manage(root, Operation::Snapshot),
            Err(providers::Error::Incompatible)
        ));
        inventory(&view, cx, root, false);
        assert_eq!(composer_text(&view, cx), "keep this draft");
        unused(&listener);
    }
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    inventory(&view, cx, root, false);
    let (tab, path) = daemon.tab(&core, chat::Agent::Opencode);
    wait_until(|| {
        overlay::poll_path(&view, path.clone(), cx);
        view.read_with(cx, |w, _| {
            w.chats.pane("w1:p1").is_some_and(|p| {
                let t = p.session.transcript();
                t.status == Status::Idle && t.session.as_ref().is_some_and(|s| s.id == "fixture")
            })
        })
    });
    assert!(cx.debug_bounds("chat-setup-models").is_none());
    type_in(&view, "try the external fixture", cx);
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    wait_until(|| {
        overlay::poll_path(&view, path.clone(), cx);
        view.read_with(cx,|w,_| {
            let t=w.chats.pane("w1:p1").unwrap().session.transcript();
            t.status==Status::Idle && t.entries.iter().any(|e|matches!(&e.kind,EntryKind::Agent{text} if text=="External fixture answered"))
        })
    });
    core.kill(&tab).unwrap();
    if runtime {
        std::fs::remove_file(root.join("disabled")).unwrap();
    } else {
        install(root, "SHEPRD_TEST_MOLTIS_ACP");
    }
    inventory(&view, cx, root, true);
    assert_eq!(
        manage(root, Operation::Snapshot).unwrap().default_choice,
        saved.default_choice
    );
    unused(&listener);
}
