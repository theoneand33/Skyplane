use crate::support::{Chunks, PICTURE_BASE64, context, shown, texts};
use cg_core::capabilities::Readiness;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind, TurnContext};
use cg_core::ports::{ModelProvider, ProviderError};
use cg_providers::cli::acp::{self, Acp, Profile};
use cg_providers::cli::claude::Claude;
use cg_providers::cli::codex::Codex;
use cg_providers::cli::{CliProvider, Program, Subscription};
use cg_providers::prompt::{Controls, INSTRUCTIONS};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// A folder with one fake command that follows a scenario.
struct Mock(TempDir);

impl Mock {
    fn new(scenario: Value) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let command = folder.path().join("agent").with_extension(std::env::consts::EXE_EXTENSION);
        #[cfg(unix)]
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_mock-cli"), command).unwrap();
        #[cfg(windows)]
        std::fs::copy(env!("CARGO_BIN_EXE_mock-cli"), command).unwrap();
        let mock = Self(folder);
        mock.change(scenario);
        mock
    }

    /// Applies to processes that start from now on.
    fn change(&self, scenario: Value) {
        std::fs::write(self.0.path().join("scenario.json"), scenario.to_string()).unwrap();
    }

    fn program(&self) -> Program {
        Program(self.0.path().join("agent"))
    }

    fn claude(&self) -> CliProvider<Claude> {
        CliProvider::new(Claude::new(self.program(), None))
    }

    fn codex(&self) -> CliProvider<Codex> {
        CliProvider::new(Codex::new(self.program(), None))
    }

    fn acp(&self, profile: Profile) -> CliProvider<Acp> {
        CliProvider::new(Acp::new(Profile { program: self.program(), ..profile }, None))
    }

    fn log(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.0.path().join("log.jsonl")).unwrap_or_default();
        // The last line may still be on its way.
        let complete = text.rsplit_once('\n').map_or("", |(complete, _)| complete);
        complete.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    fn starts(&self) -> Vec<Value> {
        self.log().into_iter().filter(|entry| entry.get("args").is_some()).collect()
    }

    /// The parameters of every request with this method.
    fn requests(&self, method: &str) -> Vec<Value> {
        self.log().into_iter().filter(|entry| entry["method"] == method).map(|mut entry| entry["params"].take()).collect()
    }

    async fn logged(&self, what: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !what(self) {
            assert!(Instant::now() < deadline, "it never happened. {} messages were logged", self.log().len());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

async fn ask(provider: &dyn ModelProvider) -> Result<String, ProviderError> {
    let decision = provider.decide(&context(), &|_| {}, &CancellationToken::new()).await?;
    Ok(decision.spoken_reply)
}

/// Cancels a question once the fake command has received it.
async fn ask_and_cancel(provider: &dyn ModelProvider, mock: &Mock, received: impl Fn(&Mock) -> bool) {
    let cancel = CancellationToken::new();
    let context = context();
    let stop = async {
        mock.logged(received).await;
        cancel.cancel();
        Instant::now()
    };
    let (result, stopped_at) = tokio::join!(provider.decide(&context, &|_| {}, &cancel), stop);
    assert!(matches!(result, Err(ProviderError::Cancelled)), "{result:?}");
    assert!(stopped_at.elapsed() < Duration::from_millis(500), "the cancelled question went on");
}

/// The processes that were started through this path. Windows does not let a program change that runs.
#[cfg(windows)]
fn running(mock: &Mock) -> Vec<u32> {
    let program = mock.program().0.with_extension("exe");
    std::fs::OpenOptions::new().write(true).open(program).err().map(|_| 0).into_iter().collect()
}

/// What `ps` tells about processes.
#[cfg(unix)]
fn ps(arguments: &[&str]) -> String {
    let output = std::process::Command::new("ps").args(arguments).output().expect("ps is there");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[cfg(unix)]
fn is_running(pid: u32) -> bool {
    let state = ps(&["-o", "stat=", "-p", &pid.to_string()]);
    // A process that ended but was not collected yet is a zombie.
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

/// The processes that were started through this path.
#[cfg(unix)]
fn running(mock: &Mock) -> Vec<u32> {
    let path = mock.program().0.into_os_string().into_string().unwrap();
    let list = ps(&["-axww", "-o", "pid=,args="]);
    let started =
        list.lines().filter_map(|line| line.trim().split_once(' ').filter(|(_, command)| command.trim().starts_with(&path)));
    started.filter_map(|(pid, _)| pid.parse().ok()).filter(|pid| is_running(*pid)).collect()
}

#[tokio::test]
async fn one_process_answers_many_questions() {
    let mock = Mock::new(json!({}));
    let profiles: [Box<dyn ModelProvider>; 3] =
        [Box::new(mock.claude()), Box::new(mock.codex()), Box::new(mock.acp(Profile::of(acp::CURSOR).unwrap()))];
    for (count, provider) in profiles.iter().enumerate() {
        for turn in 1..=3 {
            assert_eq!(ask(provider.as_ref()).await.unwrap(), format!("Turn {turn}"));
        }
        assert_eq!(mock.starts().len(), count + 1);
    }
}

#[tokio::test]
async fn parts_and_usage_arrive_from_every_agent() {
    let mock = Mock::new(json!({}));
    let agents: [(Box<dyn ModelProvider>, [u64; 3]); 3] = [
        (Box::new(mock.claude()), [300, 250, 30]),
        (Box::new(mock.codex()), [500, 400, 40]),
        (Box::new(mock.acp(Profile::of(acp::OPEN_CODE).unwrap())), [410, 180, 24]),
    ];
    for (provider, tokens) in agents {
        let chunks = Chunks::default();
        let decision = provider.decide(&context(), &|chunk| chunks.add(chunk), &CancellationToken::new()).await.unwrap();
        assert_eq!(chunks.list(), ["click 0", "Clicking"], "an agent's thoughts are not part of it");
        assert_eq!(decision.actions.len(), 1);
        let usage = decision.usage.unwrap();
        assert_eq!([usage.input_tokens, usage.cached_input_tokens, usage.output_tokens], tokens);
    }
}

#[tokio::test]
async fn agents_get_no_tools_and_an_empty_folder() {
    let mock = Mock::new(json!({}));
    ask(&mock.claude()).await.unwrap();
    ask(&mock.codex()).await.unwrap();
    let starts = mock.starts();
    let claude = texts(&starts[0]["args"]);
    let after = |args: &[&str], flag: &str| args.iter().position(|arg| *arg == flag).map(|at| args[at + 1].to_owned());
    assert_eq!(after(&claude, "--tools").as_deref(), Some(""));
    assert_eq!(after(&claude, "--system-prompt").as_deref(), Some(INSTRUCTIONS.as_str()));
    assert_eq!(after(&claude, "--model").as_deref(), Some("sonnet"));
    assert!(claude.contains(&"--strict-mcp-config"));
    assert_eq!(starts[0]["readsNotes"], false, "the user's own CLAUDE.md stays out");

    let thread = &mock.requests("thread/start")[0];
    assert_eq!((&thread["sandbox"], &thread["approvalPolicy"]), (&json!("read-only"), &json!("never")));
    assert_eq!(thread["config"]["features.shell_tool"], false);
    assert_eq!(thread["config"]["mcp_servers"], json!({"files": {"enabled": false}}), "the user's own servers stay off");
    for start in starts {
        let folder = PathBuf::from(start["cwd"].as_str().unwrap());
        assert!(folder.file_name().unwrap().to_str().unwrap().starts_with("skyplane-desktop-"));
        assert!(!folder.exists(), "it goes away with the process");
    }
}

#[tokio::test]
async fn every_agent_gets_the_screenshot() {
    let mock = Mock::new(json!({}));
    ask(&mock.claude()).await.unwrap();
    let content = &mock.log()[1]["message"]["content"];
    assert_eq!(content[1]["source"]["data"], PICTURE_BASE64);

    ask(&mock.codex()).await.unwrap();
    let input = &mock.requests("turn/start")[0]["input"];
    assert_eq!(input[1]["type"], "localImage");
    assert!(!PathBuf::from(input[1]["path"].as_str().unwrap()).exists(), "the picture is not kept");

    ask(&mock.acp(Profile::of(acp::DEVIN).unwrap())).await.unwrap();
    assert_eq!(mock.requests("session/prompt")[0]["prompt"][1]["data"], PICTURE_BASE64);

    mock.change(json!({"blind": true}));
    ask(&mock.acp(Profile::of(acp::DEVIN).unwrap())).await.unwrap();
    assert_eq!(mock.requests("session/prompt")[1]["prompt"].as_array().unwrap().len(), 1, "it said it takes no pictures");
}

#[tokio::test]
async fn an_acp_agent_is_set_up_to_plan_with_the_chosen_model() {
    let mock = Mock::new(json!({}));
    let provider = mock.acp(Profile::of(acp::OPEN_CODE).unwrap());
    ask(&provider).await.unwrap();
    ask(&provider).await.unwrap();
    let set = mock.requests("session/set_config_option");
    let set: Vec<_> =
        set.iter().map(|params| (params["configId"].as_str().unwrap(), params["value"].as_str().unwrap())).collect();
    assert_eq!(set, [("mode", "plan"), ("model", "opencode/nemotron-3.5-super-vl-free")]);
    let prompts = mock.requests("session/prompt");
    let has_rules = |prompt: &Value| prompt["prompt"][0]["text"].as_str().unwrap().contains(INSTRUCTIONS.as_str());
    assert!(has_rules(&prompts[0]) && !has_rules(&prompts[1]), "the rules are given once");
    let answers = mock.log();
    let refused = |id: &str| answers.iter().find(|entry| entry["id"] == id).unwrap();
    assert_eq!(refused("p")["result"]["outcome"]["outcome"], "cancelled");
    assert_eq!(refused("f")["error"]["code"], -32601);

    let other = Mock::new(json!({"no_options": true}));
    ask(&other.acp(Profile::of(acp::ANTIGRAVITY).unwrap())).await.expect("an agent without settings still works");
    assert_eq!(other.requests("session/set_model")[0]["modelId"], "gemini-4-neon-low");
    assert!(other.requests("authenticate").is_empty());
    ask(&other.acp(Profile::of(acp::CURSOR).unwrap())).await.unwrap();
    assert_eq!(other.requests("authenticate")[0]["methodId"], "cursor_login");
}

#[tokio::test]
async fn long_conversations_start_anew() {
    let mock = Mock::new(json!({}));
    let (claude, acp) = (mock.claude(), mock.acp(Profile::of(acp::DEVIN).unwrap()));
    for _ in 0..14 {
        ask(&claude).await.unwrap();
        ask(&acp).await.unwrap();
    }
    mock.logged(|mock| mock.starts().len() == 3).await;
    ask(&claude).await.unwrap();
    ask(&acp).await.unwrap();
    let starts = mock.starts();
    let count = |command: &str| starts.iter().filter(|start| start["args"][0] == command).count();
    assert_eq!((count("-p"), count("acp")), (2, 1), "Claude Code can only do that with a new process");
    let prompts = mock.requests("session/prompt");
    let with_rules =
        prompts.iter().filter(|prompt| prompt["prompt"][0]["text"].as_str().unwrap().contains(INSTRUCTIONS.as_str()));
    assert_eq!((mock.requests("session/new").len(), with_rules.count()), (2, 2));
}

#[tokio::test]
async fn a_cancelled_question_leaves_nothing_for_the_next_one() {
    let mock = Mock::new(json!({"hangs_at": 1}));
    let codex = mock.codex();
    let cancel = CancellationToken::new();
    let result = codex.decide(&context(), &|_| cancel.cancel(), &cancel).await;
    assert!(matches!(result, Err(ProviderError::Cancelled)), "{result:?}");
    assert_eq!(ask(&codex).await.unwrap(), "Turn 2");
    assert_eq!((mock.starts().len(), &mock.requests("turn/interrupt")[0]["turnId"]), (1, &json!("turn-1")));

    let mock = Mock::new(json!({"hangs_at": 1}));
    let acp = mock.acp(Profile::of(acp::DEVIN).unwrap());
    ask_and_cancel(&acp, &mock, |mock| !mock.requests("session/prompt").is_empty()).await;
    assert_eq!(ask(&acp).await.unwrap(), "Turn 2");
    assert_eq!((mock.starts().len(), mock.requests("session/cancel").len()), (1, 1));

    let mock = Mock::new(json!({"hangs_at": 1}));
    let claude = mock.claude();
    ask_and_cancel(&claude, &mock, |mock| mock.log().len() == 2).await;
    assert_eq!(ask(&claude).await.unwrap(), "Turn 2");
    assert_eq!(mock.starts().len(), 1);
}

#[tokio::test]
async fn stopped_questions_make_a_conversation_longer_too() {
    let mock = Mock::new(json!({"hangs_at": 1}));
    let claude = mock.claude();
    ask_and_cancel(&claude, &mock, |mock| mock.log().len() == 2).await;
    for _ in 1..14 {
        ask(&claude).await.unwrap();
    }
    mock.logged(|mock| mock.starts().len() == 2).await;
}

#[tokio::test]
async fn a_claude_that_does_not_stop_is_replaced() {
    let mock = Mock::new(json!({"hangs_at": 1, "ignores_interrupts": true}));
    let claude = mock.claude();
    let cancel = CancellationToken::new();
    let context = context();
    let stop = async {
        mock.logged(|mock| mock.log().len() == 2).await;
        cancel.cancel();
    };
    let (result, ()) = tokio::join!(claude.decide(&context, &|_| {}, &cancel), stop);
    assert!(matches!(result, Err(ProviderError::Cancelled)), "{result:?}");
    mock.logged(|mock| running(mock).is_empty()).await;
    mock.change(json!({}));
    assert_eq!(ask(&claude).await.unwrap(), "Turn 1");
}

#[tokio::test]
async fn shutting_down_ends_the_process() {
    let mock = Mock::new(json!({}));
    let provider = mock.codex();
    provider.warm_up().await;
    assert_eq!(running(&mock).len(), 1);
    ask(&provider).await.unwrap();
    assert_eq!(mock.starts().len(), 1, "the warm process is used");
    provider.shutdown().await;
    mock.logged(|mock| running(mock).is_empty()).await;
}

#[tokio::test]
async fn a_process_that_died_between_questions_is_replaced() {
    let mock = Mock::new(json!({"dies_at": 2}));
    let claude = mock.claude();
    ask(&claude).await.unwrap();
    assert_eq!(ask(&claude).await.unwrap(), "Turn 1", "answered by a new process");
    assert_eq!(mock.starts().len(), 2);
}

#[tokio::test]
async fn a_new_process_that_fails_is_not_tried_again() {
    let mock = Mock::new(json!({"dies_at": 1}));
    assert_eq!(ask(&mock.claude()).await.unwrap_err().to_string(), "The command stopped unexpectedly");
    assert_eq!(mock.starts().len(), 1);

    let mock = Mock::new(json!({"reports_error": true}));
    let error = ask(&mock.claude()).await.unwrap_err().to_string();
    assert_eq!(error, "Not signed in, token [redacted]");
    assert_eq!(ask(&mock.codex()).await.unwrap_err().to_string(), "The usage limit was reached");
}

#[tokio::test]
async fn codex_may_only_answer() {
    let mock = Mock::new(json!({"uses_tool": "commandExecution"}));
    let error = ask(&mock.codex()).await.unwrap_err().to_string();
    assert!(error.contains("commandExecution"), "{error}");

    let mock = Mock::new(json!({"asks_approval": true, "reconnects": true}));
    let codex = mock.codex();
    assert_eq!(ask(&codex).await.unwrap(), "Turn 1", "a lost connection that Codex repairs is no error");
    mock.logged(|mock| mock.log().iter().any(|entry| entry["id"] == "a" && entry["result"]["decision"] == "decline")).await;
}

#[tokio::test]
async fn an_empty_codex_answer_only_counts_as_success_after_a_step() {
    let mock = Mock::new(json!({"says": "{\"done\": true}"}));
    let codex = mock.codex();
    assert!(ask(&codex).await.unwrap_err().to_string().contains("empty decision"));
    let done = ActionOutcome::success(&DesktopAction::new(DesktopActionKind::Click), "Clicked");
    let later = TurnContext { step_index: 1, previous_outcomes: vec![done], ..context() };
    assert!(codex.decide(&later, &|_| {}, &CancellationToken::new()).await.unwrap().done);
}

#[tokio::test]
async fn health_says_what_to_do() {
    let not_installed = CliProvider::new(Claude::new(Program("/nowhere/claude".into()), None));
    assert_eq!(not_installed.health_check().await.reason, "The claude command is not installed.");
    assert_eq!(shown(ask(&not_installed).await), "The claude command is not installed.");

    let mock = Mock::new(json!({"prints": "{\"loggedIn\": true, \"subscriptionType\": \"max\"}"}));
    let health = mock.claude().health_check().await;
    assert_eq!((health.is_ready(), health.reason.as_str()), (true, "Signed in (max)"));

    for (prints, exits, signed_in) in [("Logged in using ChatGPT", 0, true), ("Not logged in", 0, false), ("Logged in", 1, false)]
    {
        mock.change(json!({"prints": prints, "exits": exits}));
        assert_eq!(mock.codex().health_check().await.is_ready(), signed_in, "{prints}, {exits}");
    }
    mock.change(json!({"prints": "Error: unable to fetch user details"}));
    let health = mock.acp(Profile::of(acp::CURSOR).unwrap()).health_check().await;
    assert_eq!((health.is_ready(), health.reason.as_str()), (false, "Cursor needs sign-in. Run cursor-agent login."));
}

#[tokio::test]
async fn a_check_that_fails_does_not_mean_signed_out() {
    let mock = Mock::new(json!({"prints": "Error: the port is in use", "exits": 1}));
    for health in [
        mock.claude().health_check().await,
        mock.codex().health_check().await,
        mock.acp(Profile::of(acp::OPEN_CODE).unwrap()).health_check().await,
    ] {
        assert_eq!((health.readiness, health.reason.as_str()), (Readiness::Unclear, "Error: the port is in use"));
    }
    mock.change(json!({"prints": "{\"loggedIn\": false}", "exits": 1}));
    assert_eq!(mock.claude().health_check().await.readiness, Readiness::NeedsUser);
    mock.change(json!({"prints": "Not logged in", "exits": 1}));
    assert_eq!(mock.codex().health_check().await.readiness, Readiness::NeedsUser);
    mock.change(json!({}));
    assert_eq!(mock.acp(Profile::of(acp::OPEN_CODE).unwrap()).health_check().await.readiness, Readiness::NeedsUser);
}

#[tokio::test]
async fn opencode_offers_the_models_the_user_has() {
    let mock = Mock::new(json!({
        "prints": "INFO loading a/b\nopencode/free\nopencode/free-vl\nzen/text\nanthropic/claude-x\nzen/text\n"
    }));
    let health = mock.acp(Profile::of(acp::OPEN_CODE).unwrap()).health_check().await;
    assert_eq!(health.capabilities.available_models, ["anthropic/claude-x", "zen/text", "opencode/free-vl", "opencode/free"]);
    assert_eq!(health.capabilities.default_model, "anthropic/claude-x", "the usual default is not among them");
    mock.change(json!({}));
    assert!(!mock.acp(Profile::of(acp::OPEN_CODE).unwrap()).health_check().await.is_ready());
}

fn agent(command: &str) -> Subscription {
    Subscription {
        id: "acp-agent",
        name: "Agent",
        command: command.to_owned().leak(),
        sign_in: &["auth", "login"],
        needs_terminal: false,
    }
}

#[tokio::test]
async fn the_browser_of_a_sign_in_stays_open() {
    let mock = Mock::new(json!({"opens_browser": true}));
    agent(mock.program().0.to_str().unwrap()).sign_in().await.unwrap();
    std::fs::write(mock.0.path().join("close"), "").unwrap();
    mock.logged(|mock| mock.log().contains(&json!({"browser": "closed"}))).await;
}

#[tokio::test]
async fn signing_in_is_left_to_the_command() {
    let mock = Mock::new(json!({"exits": 0}));
    let known = agent(mock.program().0.to_str().unwrap());
    known.sign_in().await.unwrap();
    assert_eq!(texts(&mock.starts()[0]["args"]), ["auth", "login"]);
    mock.change(json!({"exits": 1}));
    assert_eq!(shown(known.sign_in().await), "Account not verified. Try reconnecting.");
    assert_eq!(shown(agent("/nowhere/agent").sign_in().await), "Install the /nowhere/agent command to connect Agent.");
}

/// For each question that the fake Claude Code got, whether it had the whole list of controls.
fn whole_lists(mock: &Mock) -> Vec<bool> {
    let messages = mock.log().into_iter().filter(|entry| entry["type"] == "user");
    messages.map(|entry| !entry.to_string().contains("those of the message before")).collect()
}

#[tokio::test]
async fn a_conversation_gets_the_whole_list_of_controls_once() {
    let mock = Mock::new(json!({}));
    let claude = CliProvider::telling(Claude::new(mock.program(), None), Controls::Ids);
    for _ in 0..15 {
        ask(&claude).await.unwrap();
    }
    let whole: Vec<_> = (0..15).map(|question| question == 0 || question == 14).collect();
    assert_eq!((whole_lists(&mock), mock.starts().len()), (whole, 2), "the last one is in a new conversation");
}

#[tokio::test]
async fn the_whole_list_of_controls_comes_again_after_a_stopped_question() {
    let mock = Mock::new(json!({"hangs_at": 3}));
    let claude = CliProvider::telling(Claude::new(mock.program(), None), Controls::Ids);
    ask(&claude).await.unwrap();
    ask(&claude).await.unwrap();
    // A process that is slow to stop is replaced, and the new one must not hang too.
    mock.change(json!({}));
    ask_and_cancel(&claude, &mock, |mock| whole_lists(mock).len() == 3).await;
    ask(&claude).await.unwrap();
    assert_eq!(whole_lists(&mock), [true, false, false, true], "the stopped question may not have arrived");
}

#[tokio::test]
async fn what_changed_is_told_by_default_and_the_whole_list_if_that_is_turned_off() {
    async fn repeats(environment: &'static [(&str, &str)]) -> Vec<bool> {
        let mock = Mock::new(json!({}));
        let command = format!("{} acp", mock.program().0.display());
        let registry = crate::registry::registry(&[], environment, crate::api::reply(200, "")).with_custom_agent("", &command);
        let agent = registry.provider(acp::CUSTOM, None).await.unwrap();
        ask(&*agent).await.unwrap();
        ask(&*agent).await.unwrap();
        let prompts = mock.requests("session/prompt");
        prompts.iter().map(|prompt| !prompt.to_string().contains("those of the message before")).collect()
    }
    assert_eq!(repeats(&[]).await, [true, false]);
    assert_eq!(repeats(&[("SKYPLANE_DESKTOP_TREE_CHANGES", "1")]).await, [true, false]);
    assert_eq!(repeats(&[("SKYPLANE_DESKTOP_TREE_CHANGES", "0")]).await, [true, true]);
}
