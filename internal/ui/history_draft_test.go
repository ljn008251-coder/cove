package coveui

import (
	"path/filepath"
	"testing"

	"github.com/egoist/mygo/ui"
)

func TestHistoryDraftEditableUntilExplicitSend(t *testing.T) {
	a := NewApp()
	a.DisableLiveTerminal()
	a.PrepareLiveWorkspace()
	originalDir, targetDir := t.TempDir(), t.TempDir()
	a.registerRealRepo(historyDirectory(originalDir))
	original := a.activeTab()
	original.NewPrompt = "未发送的原草稿"
	original.NewSessionMode = NewSessionMainRepo
	tester := ui.NewTester(a.View, 1320, 840)
	tester.SetLocale("zh-Hans")
	draft := "接续《中文项目》\n【用户】改进界面\n【助手】已完成第一步\n--- Request ---\n"
	info := historyDirectory(targetDir)
	a.runOnUI(func() { a.openHistoryDraft(info, draft) })
	tester.Frame()
	tester.Frame()
	tab := a.activeTab()
	if tab == original || tab.ThreadID != "" || len(a.Threads) != 0 || tab.NewPrompt != draft ||
		tab.NewSessionMode != NewSessionMainRepo || a.Repos[tab.NewRepoIdx].Path != targetDir {
		t.Fatalf("expected a new unsent draft in the original directory: %+v", tab)
	}
	if original.NewPrompt != "未发送的原草稿" || a.Repos[original.NewRepoIdx].Path != originalDir {
		t.Fatal("unrelated tab changed")
	}
	tester.Type("继续第二步")
	if tab.NewPrompt != draft+"继续第二步" || len(a.Threads) != 0 {
		t.Fatalf("caret or draft was lost: %q", tab.NewPrompt)
	}
	tester.Key(0, ui.KeyEnter)
	if len(a.Threads) != 1 || a.Threads[0].WorktreePath != targetDir || a.Threads[0].Messages[0].Text != draft+"继续第二步" {
		t.Fatal("manual send did not start exactly one independent session in the right folder")
	}
}

func TestHistoryDraftResolvesWorkspaces(t *testing.T) {
	a := NewApp()
	a.DisableLiveTerminal()
	a.PrepareLiveWorkspace()
	root, worktree := t.TempDir(), t.TempDir()
	a.Repos = []Repo{{ID: "original", Path: root, Worktrees: []RepoWorktree{{Path: worktree, Branch: "feature"}}}}
	a.openHistoryDraft(historyDirectory(filepath.ToSlash(root)), "main")
	if tab := a.activeTab(); tab.NewSessionMode != NewSessionMainRepo || len(a.Repos) != 1 {
		t.Fatal("case or slash differences duplicated an existing folder")
	}
	a.openHistoryDraft(historyDirectory(worktree), "worktree")
	if tab := a.activeTab(); tab.NewSessionMode != NewSessionExistingWorktree || tab.TargetWorktreePath != worktree || tab.TargetBranch != "feature" || tab.TargetRepoID != "original" {
		t.Fatalf("wrong worktree: %+v", tab)
	}
	for _, dir := range []string{"", "默认安装目录", filepath.Join(root, "missing")} {
		a.openHistoryDraft(historyDirectory(dir), "editable")
		if tab := a.activeTab(); tab.NewSessionMode != NewSessionQuick || tab.TargetWorktreePath != "" || tab.NewPrompt != "editable" || len(a.Repos) != 1 || a.pendingToast == "" {
			t.Fatalf("missing folder must not fall through to current project: %+v", tab)
		}
	}
}
