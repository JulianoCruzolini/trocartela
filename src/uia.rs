//! UI Automation: descobre qual miniatura da barra de tarefas está sob o mouse.
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
};
use windows_sys::Win32::Foundation::RECT;

pub struct Node {
    pub name: String,
    pub class: String,
    pub rect: RECT,
}

pub struct Uia {
    auto: IUIAutomation,
    walker: IUIAutomationTreeWalker,
}

impl Uia {
    pub fn new() -> Option<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let walker = auto.ControlViewWalker().ok()?;
            Some(Self { auto, walker })
        }
    }

    /// Elemento sob o ponto e seus ancestrais (do mais interno para fora).
    pub fn chain_at(&self, x: i32, y: i32, max: usize) -> Vec<Node> {
        let mut out = Vec::new();
        unsafe {
            let Ok(mut el) = self.auto.ElementFromPoint(POINT { x, y }) else { return out };
            for _ in 0..max {
                out.push(node(&el));
                match self.walker.GetParentElement(&el) {
                    Ok(p) => el = p,
                    Err(_) => break,
                }
            }
        }
        out
    }
}

fn node(el: &IUIAutomationElement) -> Node {
    unsafe {
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        let class = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
        let r = el.CurrentBoundingRectangle().unwrap_or_default();
        Node { name, class, rect: RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom } }
    }
}
