package coveui

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"unicode/utf8"

	"cove/internal/git"
)

type historyDraft struct {
	Draft, SourceID string
	Provider        Provider
}

// Keep the exact original directory, including a subdirectory of a checkout.
// A missing path or a descriptive archive label must never select another repo.
func historyDirectory(dir string) git.RepoInfo {
	dir = cleanWorktreePath(dir)
	if !filepath.IsAbs(dir) {
		return git.RepoInfo{}
	}
	if st, err := os.Stat(dir); err != nil || !st.IsDir() {
		return git.RepoInfo{}
	}
	if _, err := os.Stat(filepath.Join(dir, ".git")); err == nil {
		if info, err := git.InspectRepo(context.Background(), dir); err == nil {
			info.Root = dir
			return info
		}
	}
	return git.RepoInfo{Root: dir, Name: filepath.Base(dir)}
}

func (a *App) openHistoryDraft(info git.RepoInfo, draft string) {
	a.openHistoryRequest(info, historyDraft{Draft: draft})
}

func (a *App) openHistoryRequest(info git.RepoInfo, req historyDraft) {
	if a.remoteWorkspace() != nil || a.ShowOnboarding || a.ShowSettings {
		a.toast(a.t("toast.historyLocalOnly"))
		return
	}
	if req.Provider != "" && !a.canSelectAgent(req.Provider) {
		a.toast(a.agentUnavailableLabel(req.Provider))
		return
	}
	tab := a.openBlankTabInMode(a.focusedPane(), NewSessionQuick)
	if p := req.Provider; p != "" {
		tab.NewProvider = p
		tab.NewModelID = a.defaultModelIDFor(p)
		tab.NewEffort = a.defaultEffortFor(p)
		tab.NewMode = a.defaultModeFor(p)
		tab.NewServiceTier = ""
	}
	draft := req.Draft
	// An earlier continuation can itself appear inside the imported history.
	if i := strings.LastIndex(draft, historyRequest); i > 0 {
		draft = strings.ReplaceAll(draft[:i], historyRequest, a.t("archive.quoted")) + draft[i:]
	}
	tab.NewPrompt = draft
	tab.history = &historySummary{sourceID: req.SourceID}
	tab.NewPromptCaret = utf8.RuneCountInString(draft)
	if info.Root == "" {
		a.toast(a.t("toast.historyMissingDir"))
		return
	}
	for i, repo := range a.Repos {
		if repo.IsDemo {
			continue
		}
		if sameWorktreePath(repo.Path, info.Root) {
			tab.NewRepoIdx, tab.NewSessionMode = i, NewSessionMainRepo
			return
		}
		for _, wt := range a.existingWorktreesForRepo(repo.ID) {
			if sameWorktreePath(wt.WorktreePath, info.Root) {
				tab.NewRepoIdx, tab.NewSessionMode = i, NewSessionExistingWorktree
				tab.TargetRepoID, tab.TargetWorktreePath = repo.ID, wt.WorktreePath
				tab.TargetBranch, tab.TargetBaseBranch = wt.Branch, wt.BaseBranch
				return
			}
		}
	}
	// registerRealRepo prepends. Keep all other unsubmitted drafts bound to
	// their original directories, including ones in other split panes.
	if len(a.Repos) > 0 {
		for _, pane := range a.Panes {
			for _, other := range pane.Tabs {
				if other != tab && other.ThreadID == "" && other.HostURL == "" {
					other.NewRepoIdx++
				}
			}
		}
	}
	repo := a.registerRealRepo(info)
	tab.NewSessionMode = NewSessionMainRepo
	tab.NewRepoIdx = a.repoIndexByID(repo.ID)
	a.savePreferences()
}
