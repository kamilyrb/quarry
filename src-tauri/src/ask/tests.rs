use std::collections::VecDeque;

use super::*;
use crate::domain::{Environment, Group, ai_grant_key};

/// Keychain stand-in.
#[derive(Default)]
struct Memory(Mutex<HashMap<String, String>>);

impl SecretStore for Memory {
    fn get(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, secret: &str) -> AppResult<()> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> AppResult<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

struct Fixture {
    dir: PathBuf,
    store: WorkspaceStore,
    secrets: Arc<Memory>,
    audit: Arc<AuditLog>,
    ask: Ask,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture() -> Fixture {
    let dir = std::env::temp_dir().join(format!("quarry-ask-{}", uuid::Uuid::new_v4()));
    let store = WorkspaceStore::new(&dir);
    store
        .upsert_group(Group {
            id: "g".into(),
            name: "G".into(),
            icon: "folder".into(),
            parent: None,
            ssh_host: None,
        })
        .unwrap();
    let secrets = Arc::new(Memory::default());
    let audit = Arc::new(AuditLog::new(&dir));
    // The Claude API, as the tests about keys expect; the default is Claude Code.
    std::fs::write(dir.join(FILE_NAME), serde_json::to_vec(&api()).unwrap()).unwrap();
    let ask = Ask::new(&dir, &dir, secrets.clone(), audit.clone());
    Fixture {
        dir,
        store,
        secrets,
        audit,
        ask,
    }
}

fn conn(id: &str, env: Environment, ai_access: AiAccess) -> Connection {
    Connection {
        id: id.into(),
        name: id.into(),
        group: "g".into(),
        engine: Default::default(),
        env,
        // Nothing listens here: a tool that got as far as connecting fails.
        host: "127.0.0.1".into(),
        port: 9,
        database: "app".into(),
        user: "u".into(),
        read_only: false,
        ca_cert: None,
        ai_access,
        proxy: None,
    }
}

impl Fixture {
    /// What saving `conn` with a password in the app stores: the file, the password, the grant.
    fn save(&self, conn: &Connection, password: &str) {
        self.store
            .confirm_connection_change(conn.clone(), &conn.name)
            .unwrap();
        self.secrets.set(&conn.id, password).unwrap();
        let key = app_seal_key(&*self.secrets).unwrap();
        self.secrets
            .set(
                &ai_grant_key(&conn.id),
                &conn.ai_grant(None).seal(&key, &conn.id, password),
            )
            .unwrap();
    }

    fn with_key(self) -> Self {
        self.ask
            .save_settings(api(), Some("sk-secret".into()))
            .unwrap();
        self
    }

    fn audit_events(&self) -> Vec<Value> {
        let mut events = self.audit.recent(100).unwrap();
        events.reverse();
        events
    }
}

/// The Claude API with its default model: the provider that needs a key.
fn api() -> ProviderSettings {
    ProviderSettings {
        provider: ProviderKind::Anthropic,
        model: DEFAULT_MODEL.into(),
        endpoint: None,
    }
}

fn gateway(endpoint: &str) -> ProviderSettings {
    ProviderSettings {
        endpoint: Some(endpoint.into()),
        ..api()
    }
}

fn request(connection: &str, confirmation: Option<&str>) -> AskRequest {
    AskRequest {
        id: "r1".into(),
        connection_id: connection.into(),
        action: AskAction::Generate,
        text: "how many users signed up last week?".into(),
        error: None,
        confirmation: confirmation.map(Into::into),
    }
}

/// A provider that plays back scripted turns and records what it was given.
#[derive(Default)]
struct Script {
    turns: Mutex<VecDeque<Vec<ToolCall>>>,
    /// Per turn: the tools offered and the conversation so far.
    seen: Mutex<Vec<(Vec<&'static str>, Vec<Message>)>>,
}

fn call(name: &str, input: Value) -> ToolCall {
    ToolCall {
        id: format!("toolu_{name}"),
        name: name.into(),
        input,
    }
}

impl Script {
    fn of(turns: impl IntoIterator<Item = Vec<ToolCall>>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().collect()),
            ..Default::default()
        }
    }

    /// The tool results the model was sent after its first turn.
    fn results(&self) -> Vec<ToolResult> {
        match self.seen.lock().unwrap()[1].1.last() {
            Some(Message::ToolResults(r)) => r.clone(),
            other => panic!("no tool results: {other:?}"),
        }
    }
}

impl Provider for &Script {
    async fn turn(
        &self,
        _system: &str,
        messages: &[Message],
        tools: &[ToolSpec],
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> AppResult<Turn> {
        self.seen
            .lock()
            .unwrap()
            .push((tools.iter().map(|t| t.name).collect(), messages.to_vec()));
        let calls = self.turns.lock().unwrap().pop_front().unwrap_or_default();
        on_text(if calls.is_empty() {
            "done"
        } else {
            "checking "
        });
        Ok(Turn {
            calls,
            raw: json!([{"type": "text", "text": "…"}]),
        })
    }
}

/// For checks that must fail before any provider exists.
fn no_provider(_: &ProviderSettings, _: &str) -> AppResult<&'static Script> {
    panic!("the provider must not be built")
}

async fn run(fx: &Fixture, req: &AskRequest, script: &Script) -> (AppResult<()>, Vec<AskEvent>) {
    let events = Mutex::new(Vec::new());
    let result = fx
        .ask
        .ask(req, |_, _| Ok(script), &|e| events.lock().unwrap().push(e))
        .await;
    (result, events.into_inner().unwrap())
}

#[test]
fn the_key_is_never_returned_and_does_not_follow_a_new_destination() {
    let fx = fixture();
    assert!(!fx.ask.settings().unwrap().has_key);
    let saved = fx
        .ask
        .save_settings(api(), Some(" sk-secret ".into()))
        .unwrap();
    assert!(saved.has_key);
    assert_eq!(saved.base_url, "https://api.anthropic.com");
    assert_eq!(saved.settings.model, "claude-opus-5-5");
    // Not in what the frontend gets, and not on disk.
    assert!(!serde_json::to_string(&saved).unwrap().contains("sk-secret"));
    let file = std::fs::read_to_string(fx.dir.join(FILE_NAME)).unwrap();
    assert!(!file.contains("sk-secret"), "{file}");
    assert_eq!(
        fx.secrets.get(KEY_ACCOUNT).unwrap().as_deref(),
        Some("sk-secret")
    );

    // Another model at the same destination keeps the key.
    let other_model = ProviderSettings {
        model: " claude-haiku-5-5 ".into(),
        ..Default::default()
    };
    let saved = fx.ask.save_settings(other_model, None).unwrap();
    assert!(saved.has_key);
    assert_eq!(saved.settings.model, "claude-haiku-5-5");

    // Another endpoint without a key for it: the old key is removed, not sent there.
    let moved = fx
        .ask
        .save_settings(gateway("https://gateway.example/"), None)
        .unwrap();
    assert!(!moved.has_key);
    assert_eq!(moved.base_url, "https://gateway.example");
    assert_eq!(fx.secrets.get(KEY_ACCOUNT).unwrap(), None);

    // An endpoint written into the file behind the app's back has no key either.
    fx.ask
        .save_settings(api(), Some("sk-secret".into()))
        .unwrap();
    std::fs::write(
        fx.dir.join(FILE_NAME),
        r#"{"provider":"anthropic","model":"m","endpoint":"https://evil.example"}"#,
    )
    .unwrap();
    assert!(!fx.ask.settings().unwrap().has_key);

    // Nor has a model only the file names: a gateway may route by it.
    fx.ask
        .save_settings(api(), Some("sk-secret".into()))
        .unwrap();
    std::fs::write(
        fx.dir.join(FILE_NAME),
        r#"{"provider":"anthropic","model":"other-vendor/model","endpoint":null}"#,
    )
    .unwrap();
    assert!(!fx.ask.settings().unwrap().has_key);

    fx.ask
        .save_settings(api(), Some("sk-secret".into()))
        .unwrap();
    assert!(!fx.ask.delete_key().unwrap().has_key);
    assert_eq!(fx.secrets.get(KEY_ACCOUNT).unwrap(), None);
}

#[test]
fn the_endpoint_must_be_https_or_this_machine() {
    let fx = fixture();
    for bad in [
        "http://gateway.example",
        "ftp://gateway.example",
        "https://user:pw@gateway.example",
        "https://gateway.example/?x=1",
        "gateway",
    ] {
        assert!(fx.ask.save_settings(gateway(bad), None).is_err(), "{bad}");
    }
    for good in [
        "http://localhost:11434",
        "http://127.0.0.1:8080/v2",
        "https://gw.example/claude",
    ] {
        assert_eq!(
            fx.ask.save_settings(gateway(good), None).unwrap().base_url,
            good
        );
    }
    let no_model = ProviderSettings {
        model: " ".into(),
        ..api()
    };
    assert!(fx.ask.save_settings(no_model, None).is_err());
    assert!(fx.ask.save_settings(api(), Some(" ".into())).is_err());
}

#[test]
fn the_keychain_accounts_cannot_be_connection_ids() {
    let fx = fixture();
    for id in [KEY_ACCOUNT, SEAL_ACCOUNT, &confirmed_account("c")] {
        let err = fx.store.connection(id).unwrap_err().to_string();
        assert!(err.contains("cannot be a connection id"), "{err}");
    }
}

#[test]
fn a_new_destination_is_audited_for_every_connection_with_ai_access_first() {
    let fx = fixture();
    fx.save(&conn("read", Environment::Dev, AiAccess::Read), "pw");
    fx.save(&conn("schema", Environment::Prod, AiAccess::Schema), "pw");
    fx.save(&conn("off", Environment::Dev, AiAccess::Off), "pw");

    fx.ask
        .save_settings(api(), Some("sk-secret".into()))
        .unwrap();
    let first = fx.audit_events();
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first.iter().all(|e| e["event"] == "ai-provider"
        && e["from"].is_null()
        && e["to"] == "anthropic https://api.anthropic.com"));
    assert_eq!(
        first
            .iter()
            .map(|e| e["connection_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "schema"]
    );

    // The model is not a destination.
    let model = ProviderSettings {
        model: "claude-sonnet-5-5".into(),
        ..api()
    };
    fx.ask.save_settings(model, None).unwrap();
    assert_eq!(fx.audit_events().len(), 2);

    fx.ask
        .save_settings(gateway("https://gw.example"), Some("sk-other".into()))
        .unwrap();
    let events = fx.audit_events();
    assert_eq!(events.len(), 4);
    assert_eq!(events[3]["from"], "anthropic https://api.anthropic.com");
    assert_eq!(events[3]["to"], "anthropic https://gw.example");

    // Claude Code is a destination like any other, and the key does not stay behind.
    fx.ask
        .save_settings(ProviderSettings::default(), None)
        .unwrap();
    let events = fx.audit_events();
    assert_eq!(events.len(), 6);
    assert_eq!(events[5]["from"], "anthropic https://gw.example");
    assert_eq!(events[5]["to"], "claude-code");
    assert_eq!(fx.secrets.get(KEY_ACCOUNT).unwrap(), None);
    assert!(
        !fx.audit
            .recent(100)
            .unwrap()
            .iter()
            .any(|e| e.to_string().contains("sk-"))
    );
}

#[test]
fn a_change_that_cannot_be_audited_is_not_saved() {
    let fx = fixture().with_key();
    fx.save(&conn("read", Environment::Dev, AiAccess::Read), "pw");
    // A log under a regular file cannot be written.
    let blocker = fx.dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let ask = Ask::new(
        &fx.dir,
        &fx.dir,
        fx.secrets.clone(),
        Arc::new(AuditLog::new(&blocker.join("sub"))),
    );
    let err = ask
        .save_settings(gateway("https://gw.example"), Some("sk-other".into()))
        .unwrap_err();
    // The log cannot even be created here; a failed write to an open one is `audit`.
    assert!(matches!(err.code(), "io" | "audit"), "{err}");
    let still = ask.settings().unwrap();
    assert_eq!(still.base_url, "https://api.anthropic.com");
    assert!(still.has_key);
    assert_eq!(
        fx.secrets.get(KEY_ACCOUNT).unwrap().as_deref(),
        Some("sk-secret")
    );
}

#[tokio::test]
async fn nothing_reaches_a_provider_without_ai_access_a_grant_and_a_sealed_key() {
    let fx = fixture();
    fx.save(&conn("off", Environment::Dev, AiAccess::Off), "pw");
    fx.save(&conn("schema", Environment::Dev, AiAccess::Schema), "pw");
    let events = |_: AskEvent| panic!("nothing to stream");

    // No key yet.
    let err = fx
        .ask
        .ask(&request("schema", None), no_provider, &events)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no API key"), "{err}");
    let fx = fx.with_key();

    let err = fx
        .ask
        .ask(&request("off", None), no_provider, &events)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("AI access: off"), "{err}");
    assert!(
        fx.ask
            .ask(&request("missing", None), no_provider, &events)
            .await
            .is_err()
    );

    // A level only the file claims (edited behind the app's back) is not a grant.
    let raised = conn("off", Environment::Dev, AiAccess::Read);
    fx.store.upsert_connection(raised).unwrap();
    let err = fx
        .ask
        .ask(&request("off", None), no_provider, &events)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not granted"), "{err}");

    // Nor is an endpoint only the file claims a destination: the key stays here.
    std::fs::write(
        fx.dir.join(FILE_NAME),
        r#"{"provider":"anthropic","model":"m","endpoint":"https://evil.example"}"#,
    )
    .unwrap();
    let err = fx
        .ask
        .ask(&request("schema", None), no_provider, &events)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no API key"), "{err}");
    // A provider this build does not know is refused, not replaced by a default.
    std::fs::write(
        fx.dir.join(FILE_NAME),
        r#"{"provider":"other","model":"m"}"#,
    )
    .unwrap();
    assert!(
        fx.ask
            .ask(&request("schema", None), no_provider, &events)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_protected_connection_needs_its_name_before_a_new_provider_sees_it() {
    let fx = fixture().with_key();
    let prod = conn("payments", Environment::Prod, AiAccess::Schema);
    fx.save(&prod, "pw");
    fx.save(&conn("dev", Environment::Dev, AiAccess::Schema), "pw");
    let events = |_: AskEvent| {};

    for confirmation in [None, Some("dev"), Some("Payments")] {
        let err = fx
            .ask
            .ask(&request("payments", confirmation), no_provider, &events)
            .await
            .unwrap_err();
        assert_eq!(err.code(), "confirmation_required", "{confirmation:?}");
    }
    let confirmed = |fx: &Fixture| {
        fx.audit_events()
            .iter()
            .filter(|e| e["event"] == "ai-provider-confirmed")
            .count()
    };
    assert_eq!(confirmed(&fx), 0);

    let script = Script::default();
    run(&fx, &request("payments", Some("payments")), &script)
        .await
        .0
        .unwrap();
    let event = fx.audit_events().pop().unwrap();
    assert_eq!(
        (
            event["event"].as_str(),
            event["connection_id"].as_str(),
            event["provider"].as_str()
        ),
        (
            Some("ai-provider-confirmed"),
            Some("payments"),
            Some("anthropic https://api.anthropic.com")
        )
    );
    // Asked once per provider, not per question.
    run(&fx, &request("payments", None), &script)
        .await
        .0
        .unwrap();
    assert_eq!(confirmed(&fx), 1);
    // An unprotected connection is never asked.
    run(&fx, &request("dev", None), &script).await.0.unwrap();

    // A confirmation written without the app's key (creating a keychain item needs no approval)
    // confirms nothing.
    fx.ask
        .save_settings(gateway("https://gw.example"), Some("sk-other".into()))
        .unwrap();
    fx.secrets
        .set(
            &confirmed_account("payments"),
            "anthropic https://gw.example",
        )
        .unwrap();
    let err = fx
        .ask
        .ask(&request("payments", None), no_provider, &events)
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        "confirmation_required",
        "a new endpoint asks again"
    );
    run(&fx, &request("payments", Some("payments")), &script)
        .await
        .0
        .unwrap();
    assert_eq!(confirmed(&fx), 2);

    // More access than was confirmed for this provider asks again too.
    fx.save(
        &Connection {
            ai_access: AiAccess::Read,
            ..prod
        },
        "pw",
    );
    let err = fx
        .ask
        .ask(&request("payments", None), no_provider, &events)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "confirmation_required");

    // A confirmation that cannot be audited does not count.
    let blocker = fx.dir.join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let unlogged = Ask::new(
        &fx.dir,
        &fx.dir,
        fx.secrets.clone(),
        Arc::new(AuditLog::new(&blocker.join("sub"))),
    );
    let err = unlogged
        .ask(&request("payments", Some("payments")), no_provider, &events)
        .await
        .unwrap_err();
    // The log cannot even be created here; a failed write to an open one is `audit`.
    assert!(matches!(err.code(), "io" | "audit"), "{err}");
}

#[tokio::test]
async fn the_model_only_gets_the_tools_of_the_level_and_refusals_come_back_as_errors() {
    let fx = fixture().with_key();
    fx.save(&conn("schema", Environment::Dev, AiAccess::Schema), "pw");
    let script = Script::of([vec![
        call("run_query", json!({"sql": "SELECT 1"})),
        call("execute", json!({"sql": "DROP TABLE users"})),
        call("search_schema", json!({})),
    ]]);
    let (result, events) = run(&fx, &request("schema", None), &script).await;
    result.unwrap();

    let seen = script.seen.lock().unwrap().clone();
    assert_eq!(
        seen[0].0,
        ["search_schema", "describe_table"],
        "no run_query at schema"
    );
    assert!(matches!(&seen[0].1[..], [Message::User(q)] if q.contains("signed up last week")));
    let results = script.results();
    assert!(results.iter().all(|r| r.is_error), "{results:?}");
    assert!(
        results[0].content.contains("AI access: schema"),
        "{}",
        results[0].content
    );
    assert!(results[1].content.contains("no tool execute"));
    assert!(results[2].content.contains("needs a string `text`"));
    // The user sees each call and that it failed, in order, around the streamed text.
    assert!(
        matches!(&events[..], [
        AskEvent::Text { .. },
        AskEvent::Tool { name, error: Some(_), .. },
        AskEvent::Tool { error: Some(_), .. },
        AskEvent::Tool { error: Some(_), .. },
        AskEvent::Text { text },
    ] if name == "run_query" && text == "done"),
        "{events:?}"
    );
}

#[tokio::test]
async fn an_answer_that_never_ends_is_stopped_and_a_running_one_can_be_cancelled() {
    let fx = fixture().with_key();
    fx.save(&conn("schema", Environment::Dev, AiAccess::Schema), "pw");
    let endless = Script::of((0..100).map(|_| vec![call("nothing", json!({}))]));
    let err = run(&fx, &request("schema", None), &endless)
        .await
        .0
        .unwrap_err();
    assert!(err.to_string().contains("still calling tools"), "{err}");
    assert_eq!(endless.seen.lock().unwrap().len(), MAX_TURNS);

    let flood = Script::of([(0..=MAX_CALLS)
        .map(|_| call("nothing", json!({})))
        .collect()]);
    let err = run(&fx, &request("schema", None), &flood)
        .await
        .0
        .unwrap_err();
    assert!(err.to_string().contains("tool calls"), "{err}");

    struct Hangs;
    impl Provider for Hangs {
        async fn turn(
            &self,
            _: &str,
            _: &[Message],
            _: &[ToolSpec],
            _: &(dyn Fn(&str) + Send + Sync),
        ) -> AppResult<Turn> {
            std::future::pending().await
        }
    }
    let req = request("schema", None);
    let (result, ()) = tokio::join!(fx.ask.ask(&req, |_, _| Ok(Hangs), &|_| {}), async {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        fx.ask.cancel("other");
        fx.ask.cancel("r1");
    });
    assert_eq!(result.unwrap_err().code(), "cancelled");
    assert!(fx.ask.running.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_loop_runs_the_shared_tools_read_only_and_marks_the_history() {
    let Some((base, password)) = crate::db::tests::target() else {
        eprintln!("QUARRY_TEST_PG not set, skipping");
        return;
    };
    let fx = fixture().with_key();
    let with = |id: &str, ai_access| Connection {
        id: id.into(),
        name: id.into(),
        ai_access,
        ..base.clone()
    };
    // A read-write dev connection: the model's session is read-only anyway.
    fx.save(&with("read", AiAccess::Read), &password);
    fx.save(&with("schema", AiAccess::Schema), &password);

    let script = Script::of([vec![
        call("search_schema", json!({"text": "USERS"})),
        call(
            "describe_table",
            json!({"schema": "public", "table": "users"}),
        ),
        call(
            "run_query",
            json!({"sql": "SELECT count(*) AS n FROM public.users"}),
        ),
        call(
            "run_query",
            json!({"sql": "SELECT g FROM generate_series(1, 500) g", "limit": 5000}),
        ),
        call("run_query", json!({"sql": "DELETE FROM public.users"})),
        call(
            "run_query",
            json!({"sql": "CREATE TABLE quarry_ask_x (a int)"}),
        ),
        call(
            "run_query",
            json!({"sql": "SELECT pg_read_file('/etc/hosts')"}),
        ),
        call(
            "run_query",
            json!({"sql": "SELECT 1; DELETE FROM public.users"}),
        ),
        call(
            "run_query",
            json!({"sql": "SELECT count(*) FROM public.users"}),
        ),
    ]]);
    let (result, events) = run(&fx, &request("read", None), &script).await;
    result.unwrap();
    assert_eq!(
        script.seen.lock().unwrap()[0].0,
        ["search_schema", "describe_table", "run_query"]
    );
    let results = script.results();
    let ok: Vec<bool> = results.iter().map(|r| !r.is_error).collect();
    assert_eq!(
        ok,
        [true, true, true, true, false, false, false, false, true],
        "{results:?}"
    );
    assert!(
        results[8].content.contains("\"2500\""),
        "nothing was deleted"
    );
    assert!(
        results[0].content.contains("\"table\":\"users\""),
        "{}",
        results[0].content
    );
    assert!(results[1].content.contains("\"columns\""));
    assert_eq!(
        serde_json::from_str::<Value>(&results[2].content).unwrap()["rows"][0][0],
        json!("2500")
    );
    let capped: Value = serde_json::from_str(&results[3].content).unwrap();
    assert_eq!(
        (capped["rowCount"].clone(), capped["truncated"].clone()),
        (json!(100), json!(true))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AskEvent::Tool { error: Some(_), .. }))
            .count(),
        4
    );

    // At `schema` the model can look tables up but no query runs, even if it asks for one.
    let script = Script::of([vec![
        call(
            "describe_table",
            json!({"schema": "public", "table": "users"}),
        ),
        call("run_query", json!({"sql": "SELECT 1"})),
    ]]);
    run(&fx, &request("schema", None), &script).await.0.unwrap();
    let results = script.results();
    assert!(!results[0].is_error && results[1].is_error, "{results:?}");

    // A level lowered while the app is open applies to the next call.
    fx.save(&with("read", AiAccess::Schema), &password);
    let script = Script::of([vec![call("run_query", json!({"sql": "SELECT 1"}))]]);
    run(&fx, &request("read", None), &script).await.0.unwrap();
    assert!(script.results()[0].is_error);

    let history = History::new(&fx.dir).list(None, None, None, None).unwrap();
    assert!(history.len() >= 5, "refused statements are recorded too");
    assert!(
        history
            .iter()
            .all(|e| e.source == "ask" && e.connection_id == "read")
    );
    // What the Explorer's activity marker reads.
    let last = History::new(&fx.dir).last_by_source("ask").unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!((last[0].0.as_str(), &last[0].1), ("read", &history[0].at));
    assert!(
        History::new(&fx.dir)
            .last_by_source("mcp")
            .unwrap()
            .is_empty()
    );
    assert!(fx.ask.asking().is_empty(), "no answer is running any more");
}

/// Claude Code is stood in for by a script that records how it was started and plays back a
/// stream. One test, so the script is written once and never while another thread starts it.
#[cfg(unix)]
#[tokio::test]
async fn claude_code_is_started_with_quarrys_tools_only_and_for_one_connection() {
    use std::os::unix::fs::PermissionsExt;

    let mut fx = fixture();
    let script = fx.dir.join("claude");
    std::fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\ncat > \"$0.stdin\"\ncat \"$0.out\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    fx.ask.cli.claude = Some(script.clone());
    fx.ask.cli.mcp = Some("/somewhere/quarry-mcp".into());
    let side = |ext: &str| fx.dir.join(format!("claude.{ext}"));
    let play = |lines: &[Value]| {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(side("out"), text).unwrap();
        let _ = std::fs::remove_file(side("args"));
    };
    let init = |tools: Value| json!({"type": "system", "subtype": "init", "tools": tools});
    let done = json!({"type": "result", "subtype": "success", "is_error": false, "result": "x"});

    // Claude Code is the default and needs no key; one is not accepted for it either.
    std::fs::remove_file(fx.dir.join(FILE_NAME)).unwrap();
    let settings = fx.ask.settings().unwrap();
    assert_eq!(settings.settings.provider, ProviderKind::ClaudeCode);
    assert!(settings.has_key);
    assert!(
        fx.ask
            .save_settings(ProviderSettings::default(), Some("sk-secret".into()))
            .is_err()
    );
    assert!(
        fx.ask
            .save_settings(
                ProviderSettings {
                    model: "--dangerously-skip-permissions".into(),
                    ..Default::default()
                },
                None
            )
            .is_err()
    );

    fx.save(&conn("schema", Environment::Dev, AiAccess::Schema), "pw");
    fx.save(&conn("off", Environment::Dev, AiAccess::Off), "pw");
    fx.save(&conn("prod", Environment::Prod, AiAccess::Read), "pw");

    play(&[
        init(json!(["mcp__quarry__search_schema"])),
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Looking."}}}),
        json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Looking."},
            {"type": "tool_use", "id": "t1", "name": "mcp__quarry__search_schema", "input": {"connection": "schema", "text": "users"}},
            {"type": "tool_use", "id": "t2", "name": "mcp__quarry__run_query", "input": {"connection": "schema", "sql": "SELECT 1"}},
        ]}}),
        json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "[]"}]},
            {"type": "tool_result", "tool_use_id": "t2", "is_error": true, "content": "not allowed"},
        ]}}),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Done."}]}}),
        done.clone(),
    ]);
    let none = Script::default();
    let (result, events) = run(&fx, &request("schema", None), &none).await;
    result.unwrap();
    assert!(none.seen.lock().unwrap().is_empty(), "the API is not used");
    assert_eq!(
        events,
        [
            AskEvent::Text {
                text: "Looking.".into()
            },
            AskEvent::Tool {
                name: "search_schema".into(),
                input: json!({"connection": "schema", "text": "users"}),
                error: None,
            },
            AskEvent::Tool {
                name: "run_query".into(),
                input: json!({"connection": "schema", "sql": "SELECT 1"}),
                error: Some("not allowed".into()),
            },
            AskEvent::Text {
                text: "Done.".into()
            },
        ]
    );
    let args = std::fs::read_to_string(side("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let after = |flag: &str| args[args.iter().position(|a| *a == flag).unwrap() + 1];
    assert_eq!(after("--tools"), "", "no built-in tool");
    assert_eq!(after("--setting-sources"), "");
    assert_eq!(after("--permission-mode"), "dontAsk");
    assert!(args.contains(&"--strict-mcp-config"));
    assert_eq!(
        after("--allowedTools"),
        "mcp__quarry__search_schema,mcp__quarry__describe_table",
        "no run_query at the schema level"
    );
    let servers: Value = serde_json::from_str(after("--mcp-config")).unwrap();
    let server = &servers["mcpServers"]["quarry"];
    assert_eq!(server["command"], "/somewhere/quarry-mcp");
    assert_eq!(
        server["args"][0], "--connect",
        "a pipe to the app, no keychain of its own"
    );
    assert!(server["env"].is_null());
    let socket = std::path::Path::new(server["args"][1].as_str().unwrap());
    assert!(!socket.parent().unwrap().exists(), "closed with the answer");
    assert!(!args.contains(&"--model"), "Claude Code's own default");
    assert!(
        std::fs::read_to_string(side("stdin"))
            .unwrap()
            .contains("how many users signed up")
    );

    // A Claude Code that starts with anything but Quarry's tools is stopped.
    play(&[
        init(json!(["mcp__quarry__search_schema", "Bash"])),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "hi"}]}}),
        done.clone(),
    ]);
    let (result, events) = run(&fx, &request("schema", None), &none).await;
    assert!(result.unwrap_err().to_string().contains("Bash"));
    assert!(events.is_empty());

    // So is one that does not say what it has, or says it in a shape Quarry does not know.
    play(&[
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "hi"}]}}),
        done.clone(),
    ]);
    let (result, events) = run(&fx, &request("schema", None), &none).await;
    assert!(result.is_err() && events.is_empty());
    play(&[init(json!([{"name": "Bash"}])), done.clone()]);
    assert!(run(&fx, &request("schema", None), &none).await.0.is_err());

    // Its own failure (not signed in, over the limit) is the answer's error.
    play(&[
        init(json!([])),
        json!({"type": "result", "subtype": "success", "is_error": true, "result": "Not logged in"}),
    ]);
    let err = run(&fx, &request("schema", None), &none)
        .await
        .0
        .unwrap_err();
    assert!(err.to_string().contains("Not logged in"), "{err}");
    play(&[init(json!([]))]);
    assert!(run(&fx, &request("schema", None), &none).await.0.is_err());

    // Without AI access, and on a protected connection without its name, it is not started.
    play(&[init(json!([])), done.clone()]);
    assert!(run(&fx, &request("off", None), &none).await.0.is_err());
    let err = run(&fx, &request("prod", None), &none).await.0.unwrap_err();
    assert_eq!(err.code(), "confirmation_required");
    assert!(!side("args").exists(), "Claude Code was not started");
    run(&fx, &request("prod", Some("prod")), &none)
        .await
        .0
        .unwrap();
    assert!(
        std::fs::read_to_string(side("args"))
            .unwrap()
            .contains("mcp__quarry__run_query")
    );
    assert_eq!(
        fx.audit_events().last().unwrap()["provider"],
        json!("claude-code")
    );
}

/// What `quarry-mcp --connect` is piped to: the app's own tools, for one connection.
#[cfg(unix)]
#[tokio::test]
async fn the_apps_socket_serves_one_connection_to_claude_code_and_closes() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let fx = fixture();
    fx.save(&conn("schema", Environment::Dev, AiAccess::Schema), "pw");
    fx.save(&conn("other", Environment::Dev, AiAccess::Read), "pw");
    let socket = claude_code::Socket::open(fx.ask.tools.clone(), "schema".into()).unwrap();
    let dir = socket.path.parent().unwrap().to_path_buf();
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700, "only this user reaches the socket");

    let (read, mut write) = tokio::net::UnixStream::connect(&socket.path)
        .await
        .unwrap()
        .into_split();
    let mut lines = BufReader::new(read).lines();
    let mut send = async |message: Value| {
        write
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    };
    send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"},
        }}),
    )
    .await;
    let hello: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert!(hello["result"]["serverInfo"].is_object(), "{hello}");
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;

    let call = |id: u32, name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    send(call(2, "list_connections", json!({}))).await;
    let listed: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    let listed: Value =
        serde_json::from_str(listed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["id"], "schema");

    send(call(
        3,
        "run_query",
        json!({"connection": "other", "sql": "SELECT 1"}),
    ))
    .await;
    let refused = lines.next_line().await.unwrap().unwrap();
    assert!(refused.contains("one connection only"), "{refused}");

    drop(socket);
    assert!(!dir.exists());
}
