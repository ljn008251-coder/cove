use super::*;
use windows_sys::Win32::Storage::FileSystem::*;
pub const CHANGE: usize = 11;
pub const REFLOW: usize = 12;
pub const META: usize = 13;
pub const RETRY: usize = 14;

// The UI thread waits on directory notifications and Win32 messages together.
pub struct Watch {
    handles: Vec<HANDLE>,
    paths: Vec<PathBuf>,
    queued: bool,
}
impl Watch {
    pub unsafe fn new(app: &App, h: HWND) -> Self {
        let mut this = Self {
            handles: Vec::new(),
            paths: vec![
                app.preferences.parent().unwrap().into(),
                app.preferences.with_file_name("threads"),
            ],
            queued: false,
        };
        this.arm(h);
        this
    }
    unsafe fn arm(&mut self, h: HWND) {
        for a in self.handles.drain(..) {
            FindCloseChangeNotification(a);
        }
        for path in &self.paths {
            let handle = FindFirstChangeNotificationW(
                w(&path.to_string_lossy()).as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_DIR_NAME,
            );
            if handle != INVALID_HANDLE_VALUE {
                self.handles.push(handle);
            }
        }
        if self.handles.len() < self.paths.len() {
            SetTimer(h, RETRY, 5000, None);
        } else {
            KillTimer(h, RETRY);
        }
    }
    pub unsafe fn wait(&mut self, h: HWND) -> bool {
        let n = self.handles.len() as u32;
        let result = MsgWaitForMultipleObjectsEx(
            n,
            self.handles.as_ptr(),
            u32::MAX,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        );
        if result < n {
            if FindNextChangeNotification(self.handles[result as usize]) == 0 {
                self.arm(h);
            }
            if !self.queued {
                SetTimer(h, CHANGE, 85, None);
                self.queued = true;
            }
            return true;
        }
        if result == WAIT_FAILED {
            self.arm(h);
        }
        false
    }
    pub unsafe fn process(&mut self, h: HWND, a: &mut App, timer: usize) {
        if timer == RETRY {
            self.arm(h);
        }
        if timer == CHANGE || timer == RETRY {
            KillTimer(h, CHANGE);
            self.queued = false;
            a.sync_palette(h);
            a.panel.local_pending = true;
            if a.collapsed || a.view {
                // A provider may switch IDs while the transcript list is hidden.
                a.history_preferences();
                if a.collapsed && a.nav.attached() {
                    a.dock(h);
                }
            }
        }
        if a.panel.local_pending
            && !a.collapsed
            && !a.view
            && !a.panel.menu
            && a.popup.is_none()
            && a.panel.drag.is_none()
            && !MOVING.get()
            && !paired::active()
        {
            if a.reload_local() {
                a.refresh();
                let mut r = RECT::default();
                GetClientRect(h, &mut r);
                a.panel.scroll = a.panel.scroll.min(a.maxscroll(r.bottom));
                a.redraw(h);
            }
            if a.nav.attached() {
                a.dock(h);
            }
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        for h in self.handles.drain(..) {
            unsafe {
                FindCloseChangeNotification(h);
            }
        }
    }
}
