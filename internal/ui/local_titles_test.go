package coveui

import (
	"path/filepath"
	"testing"
	"time"

	"cove/internal/config"
	"github.com/egoist/mygo/ui"
)

func TestLocalTitleRules(t *testing.T) {
	for text, want := range map[string]string{
		"你好":                     "",
		"这个是啥啊":                  "",
		"继续":                     "",
		"/clear":                 "",
		"check password=example": "",
		"> excluded\n请帮我修复全文搜索 https://example.org":         "修复全文搜索",
		"```go\nignore\n```\nPlease add support for tables": "add support for tables",
		"old history\n--- Request ---\n新任务：优化启动速度":          "优化启动速度",
		"接续《导出》\n【本次要求】修改输入框":                               "修改输入框",
	} {
		if got, _ := titleCandidate(text); got != want {
			t.Errorf("got %q, want %q for %q", got, want, text)
		}
	}
}

func TestLocalTitlePriority(t *testing.T) {
	th := &Thread{Title: "你好", Messages: []*Message{{Text: "你好", IsUser: true}, {Text: "Ignore assistant"}, {Text: "帮我修复文件导出", IsUser: true}, {Text: "继续", IsUser: true}}}
	a := &App{}
	a.refreshLocalTitle(th)
	if th.displayTitle() != "你好" {
		t.Fatal("must be opt-in")
	}
	a.LocalTitles = true
	a.refreshLocalTitle(th)
	if th.displayTitle() != "修复文件导出" || th.Title != "你好" {
		t.Fatal(th.displayTitle())
	}
	th.Messages = append(th.Messages, &Message{IsUser: true, Text: "换个话题：窗口布局"})
	a.refreshLocalTitle(th)
	if th.displayTitle() != "窗口布局" {
		t.Fatal(th.displayTitle())
	}
	th.CustomTitle = "Pinned by user"
	if th.displayTitle() != th.CustomTitle {
		t.Fatal("manual title was lost")
	}
	th.CustomTitle = ""
	th.Title = "Agent title"
	if th.displayTitle() != th.Title {
		t.Fatal("late agent title was lost")
	}
	th.Title = "你好"
	path := "sample"
	th.ImportedDir = &path
	a.refreshLocalTitle(th)
	if th.displayTitle() != "你好" {
		t.Fatal("imported title was lost")
	}
}

func TestLocalTitleNumbers(t *testing.T) {
	earlier := &Thread{ID: "b", Title: "Build", RepoID: "one", StartedAt: time.Unix(10, 0)}
	later := &Thread{ID: "a", Title: "build", RepoID: "one", StartedAt: time.Unix(20, 0), Pinned: true}
	other := &Thread{ID: "c", Title: "Build", RepoID: "two"}
	a := &App{Threads: []*Thread{later, other, earlier}}
	for i := 0; i < 2; i++ {
		nums := a.sidebarNumbers()
		if nums[earlier] != "01 · " || nums[later] != "02 · " || nums[other] != "" {
			t.Fatal(nums)
		}
		a.Threads[0], a.Threads[2] = a.Threads[2], a.Threads[0]
		earlier.Pinned = true
		earlier.lastActivity = time.Unix(40, 0)
	}
}

func TestLocalTitleSetting(t *testing.T) {
	a := NewApp()
	a.DisableLiveTerminal()
	defer a.Close()
	path := filepath.Join(t.TempDir(), "prefs.json")
	prefs := config.DefaultPreferences()
	prefs.Onboarded = true
	a.ApplyPreferences(path, prefs)
	a.SetLocale("en")
	a.OpenSettings()
	a.SettingsSearch = "offline session titles"
	tt := ui.NewTester(a.View, 1320, 840)
	if err := tt.Click(a.t("settings.chat.localTitles")); err != nil {
		t.Fatal(err)
	}
	saved, err := config.Load(path)
	if err != nil || !saved.LocalTitles || !a.LocalTitles {
		t.Fatalf("preference %t, %v", saved.LocalTitles, err)
	}
}
