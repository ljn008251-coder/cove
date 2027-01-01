use serde_json::json;
use workspace_history_example::{
    Format,
    draft::draft,
    native_ids, render,
    search::{Message, Metadata, search},
};

#[test]
fn export_and_draft_preserve_identity() {
    let item = json!({"id":"sample-1","provider":"codex","session_id":"native-a","previous_sessions":[{"provider":"codex","session_id":"native-a"},{"provider":"dsh","session_id":"native-b"}],"title":"Export","worktree_path":"example/workspace"});
    let doc = json!({"thread_id":"sample-1","messages":[{"text":"goal","is_user":true},{"text":"omit me","auto_handoff":true},{"text":"progress"},{"text":"latest request","is_user":true}]});
    assert_eq!(
        native_ids(&item),
        [("Codex", "native-a"), ("DSH", "native-b")]
    );
    let md = render(&item, doc.clone(), Format::Markdown, None).unwrap();
    assert!(md.contains("native-b") && md.contains("latest request"));
    let out = render(&item, doc.clone(), Format::Json, None).unwrap();
    let out: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["metadata"]["cove_id"], "sample-1");
    let result = draft(&item, &doc).unwrap();
    let text = result["draft"].as_str().unwrap();
    assert!(text.contains("goal") && text.contains("latest request") && !text.contains("omit me"));
    assert!(text.ends_with("【本次要求】\n"));
    assert_eq!(result["dir"], "example/workspace");
    assert_eq!(result["sourceID"], "sample-1");
    assert!(result.get("session_id").is_none());
    let wrong = json!({"thread_id":"sample-2","messages":[]});
    assert!(draft(&item, &wrong).is_err());
    assert!(render(&item, wrong, Format::Json, None).is_err());
}

#[test]
fn unicode_offsets_and_long_drafts() {
    let item = json!({"id":"sample-2","title":"Export"});
    let mut messages = vec![json!({"is_user":true,"text":"goal"})];
    for _ in 0..30 {
        messages.push(json!({"text":"界".repeat(2000)}));
    }
    messages.push(json!({"is_user":true,"text":"İ 🌱 样例"}));
    let doc = json!({"thread_id":"sample-2","messages":messages});
    let result = draft(&item, &doc).unwrap();
    let text = result["draft"].as_str().unwrap();
    assert!(
        text.contains("goal")
            && text.contains("样例")
            && text.contains("省略")
            && text.chars().count() < 17000
    );
    let meta = Metadata {
        body: messages.iter_mut().map(Message::take).collect(),
        ..Default::default()
    };
    assert!(search(&item, "", &meta, "  ").is_none());
    let hit = search(&item, "", &meta, "export 样例").unwrap();
    assert_eq!(hit.anchor, Some((31, "İ 🌱 ".len())));
    assert_eq!(hit.needle, "样例");
}
