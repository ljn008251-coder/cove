//! Cove draws its quota popup inside MyGoSurface. Use its accessibility
//! bounds to let the real popup receive both painting and mouse events.
use super::*;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::HWND as Window,
    System::{Com::*, Variant::VARIANT},
    UI::Accessibility as uia,
};
use windows_core::{implement, Ref, Result as WinResult};

pub(super) const CHANGED: u32 = WM_APP + 15;
type Bounds = [i32; 4];
type Shared = Arc<Mutex<Option<Bounds>>>;

#[derive(Default)]
pub(super) struct Quota {
    bounds: Shared,
    applied: Cell<Option<(Bounds, i32, i32)>>,
    worker: Option<thread::Thread>,
}

impl Quota {
    pub unsafe fn attach(&mut self, owner: HWND, panel: HWND) {
        let surface = FindWindowExW(owner, nil(), w("MyGoSurface").as_ptr(), nil());
        if surface.is_null() {
            return;
        }
        let (surface, panel) = (surface as usize, panel as usize);
        let bounds = self.bounds.clone();
        let worker = thread::spawn(move || {
            // UI Automation must not make cross-process calls on the UI thread.
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
                let _ = observe(surface as HWND, panel as HWND, bounds);
                CoUninitialize();
            }
        });
        self.worker = Some(worker.thread().clone());
    }

    pub fn wake(&self) {
        if let Some(worker) = &self.worker {
            worker.unpark();
        }
    }

    pub fn open(&self) -> bool {
        self.bounds.lock().unwrap().is_some()
    }

    pub unsafe fn apply(&self, owner: HWND, panel: HWND) {
        let mut area = RECT::default();
        let mut origin = POINT::default();
        if GetWindowRect(panel, &mut area) == 0 || ClientToScreen(owner, &mut origin) == 0 {
            return;
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let bounds = self.bounds.lock().unwrap().map(|[l, t, r, b]| {
            let (x, y) = (origin.x - area.left, origin.y - area.top);
            [l + x, t + y, r + x, b + y]
        });
        let layout = bounds.map(|rect| (rect, width, height));
        if self.applied.get() == layout {
            return;
        }
        let shape = if let Some(rect) = bounds {
            let region = cutout(width, height, rect);
            if region.is_null() {
                return;
            }
            region
        } else {
            nil()
        };
        // Windows takes ownership of a successful SetWindowRgn.
        if SetWindowRgn(panel, shape, 1) != 0 {
            self.applied.set(layout);
            RedrawWindow(panel, nil(), nil(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        } else if !shape.is_null() {
            DeleteObject(shape);
        }
    }
}

unsafe fn cutout(width: i32, height: i32, [l, t, r, b]: Bounds) -> HRGN {
    let region = CreateRectRgn(0, 0, width, height);
    let diameter = ((r - l) * 28 + 160) / 320;
    // UIA truncates fractional top/left coordinates. Keep the clip on
    // the popup border rather than exposing the workspace beneath it.
    let popup = CreateRoundRectRgn(l, t + 1, r + 1, b + 2, diameter, diameter);
    let ok =
        !region.is_null() && !popup.is_null() && CombineRgn(region, region, popup, RGN_DIFF) != 0;
    if !popup.is_null() {
        DeleteObject(popup);
    }
    if ok {
        region
    } else {
        if !region.is_null() {
            DeleteObject(region);
        }
        nil()
    }
}

// Native menu placement: 34-wide button, 7 inset, 8 gap, 320-wide
// popup. The bottom of the button is 53 units above the bottom edge.
fn quota_anchor([l, t, r, b]: Bounds, height: i32) -> bool {
    let scale = (r - l) as f32 / 320.;
    let close = |p: i32, logical: f32| (p as f32 - logical * scale).abs() <= 3. * scale + 2.;
    scale > 0. && b > t && close(l, 49.) && (close(height - b, 53.) || close(t, 8.))
}

#[implement(uia::IUIAutomationStructureChangedEventHandler)]
struct OnChange(thread::Thread);
impl uia::IUIAutomationStructureChangedEventHandler_Impl for OnChange_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _: Ref<uia::IUIAutomationElement>,
        _: uia::StructureChangeType,
        _: *const SAFEARRAY,
    ) -> WinResult<()> {
        self.0.unpark();
        Ok(())
    }
}

unsafe fn observe(surface: HWND, panel: HWND, bounds: Shared) -> WinResult<()> {
    let automation: uia::IUIAutomation =
        CoCreateInstance(&uia::CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
    let root = automation.ElementFromHandle(Window(surface))?;
    let condition = automation.CreatePropertyCondition(
        uia::UIA_LocalizedControlTypePropertyId,
        &VARIANT::from("popup"),
    )?;
    let handler: uia::IUIAutomationStructureChangedEventHandler =
        OnChange(thread::current()).into();
    let subscribed = automation
        .AddStructureChangedEventHandler(
            &root,
            uia::TreeScope(uia::TreeScope_Element.0 | uia::TreeScope_Children.0),
            None,
            &handler,
        )
        .is_ok();
    while IsWindow(panel) != 0 && IsWindow(surface) != 0 {
        let mut frame = RECT::default();
        if GetWindowRect(surface, &mut frame) == 0 {
            break;
        }
        let found = (|| -> WinResult<Option<Bounds>> {
            let popups = root.FindAll(uia::TreeScope_Children, &condition)?;
            for index in 0..popups.Length()? {
                let rect = popups.GetElement(index)?.CurrentBoundingRectangle()?;
                let area = [
                    rect.left - frame.left,
                    rect.top - frame.top,
                    rect.right - frame.left,
                    rect.bottom - frame.top,
                ];
                if quota_anchor(area, frame.bottom - frame.top) {
                    return Ok(Some(area));
                }
            }
            Ok(None)
        })();
        if let Ok(next) = found {
            let mut current = bounds.lock().unwrap();
            if *current != next {
                *current = next;
                PostMessageW(panel, CHANGED, 0, 0);
            }
        }
        // Quota readings and the usage page can resize the same element.
        if bounds.lock().unwrap().is_some() || found.is_err() {
            thread::park_timeout(Duration::from_millis(65));
        } else if subscribed {
            thread::park();
        } else {
            thread::park_timeout(Duration::from_millis(300));
        }
    }
    if subscribed {
        let _ = automation.RemoveStructureChangedEventHandler(&root, &handler);
    }
    Ok(())
}

#[test]
fn clips_only_the_quota_popup() {
    for scale in [1., 1.5, 14. / 13. * 1.5, 2.] {
        let px = |v: f32| (v * scale).round() as i32;
        let panel = px(260.);
        let bottom = px(900.);
        assert!(quota_anchor(
            [px(49.), px(402.), px(369.), px(847.)],
            bottom
        ));
        assert!(!quota_anchor(
            [px(49.), px(220.), px(269.), px(400.)],
            bottom
        ));
        for top in [402., 620.] {
            unsafe {
                let region = cutout(
                    panel,
                    bottom - px(40.),
                    [px(1.), px(top - 40.), px(321.), px(807.)],
                );
                assert!(!region.is_null());
                assert_ne!(PtInRegion(region, px(130.), px(top - 40.) - 1), 0);
                assert_eq!(PtInRegion(region, px(130.), px(top - 40.) + 1), 0);
                assert_eq!(PtInRegion(region, px(130.), px(top)), 0);
                assert_ne!(PtInRegion(region, px(130.), px(top - 44.)), 0);
                assert_ne!(PtInRegion(region, px(130.), px(820.)), 0);
                DeleteObject(region);
            }
        }
    }
}
