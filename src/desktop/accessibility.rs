//! Find on-screen controls by their accessible name instead of guessing
//! pixels from a screenshot.
//!
//! On Windows the foreground window's UI Automation tree is read once per
//! query (one cached `FindAll`), and the best match by name and role is
//! returned in desktop pixels. Other platforms return `None`, so callers fall
//! back to vision grounding or explicit points.
//!
//! The matcher is pure and tested on every OS. Password fields are never
//! read: only names, roles, bounds and enabled state are collected.

use std::time::Duration;

use super::Rect;

/// Upper bound on elements read from one window. Large browser pages can
/// expose tens of thousands of nodes; the controls a user names are almost
/// always within the first few thousand in tree order.
pub const ELEMENT_LIMIT: usize = 6000;

/// A query that takes longer than this falls back to the next strategy.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Field,
    Link,
    Tab,
    MenuItem,
    Item,
    CheckBox,
    Radio,
    ComboBox,
    Slider,
    Text,
    Image,
    Window,
    Other,
}

impl Role {
    fn interactive(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Field
                | Self::Link
                | Self::Tab
                | Self::MenuItem
                | Self::Item
                | Self::CheckBox
                | Self::Radio
                | Self::ComboBox
                | Self::Slider
        )
    }

    /// Role named by a trailing word of a query, e.g. "Save button".
    fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "button" | "btn" | "pulsante" | "tasto" => Self::Button,
            "field" | "box" | "input" | "textbox" | "campo" => Self::Field,
            "link" => Self::Link,
            "tab" | "scheda" => Self::Tab,
            "menu" | "menuitem" | "voce" => Self::MenuItem,
            "item" | "row" | "elemento" => Self::Item,
            "checkbox" | "check" => Self::CheckBox,
            "radio" => Self::Radio,
            "dropdown" | "combobox" | "combo" => Self::ComboBox,
            "slider" => Self::Slider,
            "icon" | "image" | "icona" => Self::Image,
            _ => return None,
        })
    }

    fn compatible(self, wanted: Self) -> bool {
        self == wanted
            || matches!(
                (self, wanted),
                (Self::ComboBox, Self::Field)
                    | (Self::Field, Self::ComboBox)
                    | (Self::MenuItem, Self::Item)
                    | (Self::Item, Self::MenuItem)
                    | (Self::Button, Self::Image)
            )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub name: String,
    pub role: Role,
    pub bounds: Rect,
    pub enabled: bool,
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
            space = false;
        } else if !space && c != '&' {
            // '&' marks a Win32 mnemonic ("&Save"), not a word break.
            out.push(' ');
            space = true;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = i64::from(a.x).max(i64::from(b.x));
    let y0 = i64::from(a.y).max(i64::from(b.y));
    let x1 = (i64::from(a.x) + i64::from(a.width)).min(i64::from(b.x) + i64::from(b.width));
    let y1 = (i64::from(a.y) + i64::from(a.height)).min(i64::from(b.y) + i64::from(b.height));
    (x1 > x0 && y1 > y0).then(|| Rect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

/// Name similarity in 0..=100. Zero means no match.
fn name_score(name: &str, query: &str) -> u32 {
    if name.is_empty() || query.is_empty() {
        return 0;
    }
    if name == query {
        return 100;
    }
    let words: Vec<&str> = name.split(' ').collect();
    let wanted: Vec<&str> = query.split(' ').collect();
    if name.starts_with(query) && name.as_bytes().get(query.len()) == Some(&b' ') {
        return 85;
    }
    if words.windows(wanted.len()).any(|w| w == wanted.as_slice()) {
        return 75;
    }
    let hits = wanted.iter().filter(|w| words.contains(w)).count();
    if hits == wanted.len() {
        return 60;
    }
    // Most query words present, for labels with an extra word or two.
    if wanted.len() >= 3 && hits * 4 >= wanted.len() * 3 {
        return 40;
    }
    0
}

/// Pick the element that best matches `query` and lies at least partly
/// inside `within`. Returns its bounds clipped to `within`.
pub fn best_match(query: &str, elements: &[Element], within: Rect) -> Option<Rect> {
    let query = normalize(query);
    let mut words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
    let role = match words.as_slice() {
        [.., last] if words.len() > 1 => Role::from_word(last),
        _ => None,
    };
    if role.is_some() {
        words.pop();
    }
    let stripped = words.join(" ");

    let mut best: Option<(u32, u64, Rect)> = None;
    for element in elements {
        let Some(bounds) = intersect(element.bounds, within) else {
            continue;
        };
        let name = normalize(&element.name);
        // With a role word, also try the whole query: "Inbox tab" may be the
        // literal name of a list item.
        let mut score = name_score(&name, &query);
        if let Some(role) = role {
            let typed = name_score(&name, &stripped);
            if typed > 0 && element.role.compatible(role) {
                score = score.max(typed + 10);
            }
        }
        if score == 0 {
            continue;
        }
        if element.role.interactive() {
            score += 8;
        }
        if !element.enabled {
            score = score.saturating_sub(30);
        }
        if score == 0 {
            continue;
        }
        let area = u64::from(bounds.width) * u64::from(bounds.height);
        let better = match best {
            None => true,
            Some((s, a, _)) => score > s || (score == s && area < a),
        };
        if better {
            best = Some((score, area, bounds));
        }
    }
    best.map(|(_, _, bounds)| bounds)
}

/// Locate `query` in the foreground window. Blocking; call from a blocking
/// thread. `None` when nothing matches or the platform has no backend.
pub fn find(query: &str, within: Rect) -> Option<Rect> {
    let elements = collect_foreground().ok()?;
    best_match(query, &elements, within)
}

/// Like [`find`] but on a blocking thread with [`LOOKUP_TIMEOUT`].
pub async fn locate(query: String, within: Rect) -> Option<Rect> {
    if !available() {
        return None;
    }
    let lookup = tokio::task::spawn_blocking(move || find(&query, within));
    match tokio::time::timeout(LOOKUP_TIMEOUT, lookup).await {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            tracing::warn!("accessibility lookup failed: {error}");
            None
        }
        Err(_) => {
            tracing::debug!("accessibility lookup timed out");
            None
        }
    }
}

/// Whether this platform can look controls up by name.
pub const fn available() -> bool {
    cfg!(target_os = "windows")
}

#[cfg(target_os = "windows")]
pub fn collect_foreground() -> Result<Vec<Element>, String> {
    uia::collect(None, ELEMENT_LIMIT)
}

#[cfg(not(target_os = "windows"))]
pub fn collect_foreground() -> Result<Vec<Element>, String> {
    Err("accessibility lookup is only implemented on Windows".into())
}

#[cfg(target_os = "windows")]
pub mod uia {
    use windows::Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, TreeScope_Subtree, UIA_BoundingRectanglePropertyId,
                UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
                UIA_ControlTypePropertyId, UIA_DataItemControlTypeId, UIA_EditControlTypeId,
                UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId, UIA_ListItemControlTypeId,
                UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_RadioButtonControlTypeId,
                UIA_SliderControlTypeId, UIA_SpinnerControlTypeId, UIA_SplitButtonControlTypeId,
                UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TreeItemControlTypeId,
                UIA_WindowControlTypeId,
            },
            WindowsAndMessaging::GetForegroundWindow,
        },
    };

    use super::{Element, Role};
    use crate::desktop::Rect;

    struct Com(bool);

    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn role(control_type: i32) -> Role {
        match control_type {
            t if t == UIA_ButtonControlTypeId.0 || t == UIA_SplitButtonControlTypeId.0 => {
                Role::Button
            }
            t if t == UIA_EditControlTypeId.0 => Role::Field,
            t if t == UIA_HyperlinkControlTypeId.0 => Role::Link,
            t if t == UIA_TabItemControlTypeId.0 => Role::Tab,
            t if t == UIA_MenuItemControlTypeId.0 => Role::MenuItem,
            t if t == UIA_ListItemControlTypeId.0
                || t == UIA_TreeItemControlTypeId.0
                || t == UIA_DataItemControlTypeId.0 =>
            {
                Role::Item
            }
            t if t == UIA_CheckBoxControlTypeId.0 => Role::CheckBox,
            t if t == UIA_RadioButtonControlTypeId.0 => Role::Radio,
            t if t == UIA_ComboBoxControlTypeId.0 => Role::ComboBox,
            t if t == UIA_SliderControlTypeId.0 || t == UIA_SpinnerControlTypeId.0 => Role::Slider,
            t if t == UIA_TextControlTypeId.0 => Role::Text,
            t if t == UIA_ImageControlTypeId.0 => Role::Image,
            t if t == UIA_WindowControlTypeId.0 => Role::Window,
            _ => Role::Other,
        }
    }

    /// Read named, on-screen elements under `window` (the foreground window
    /// when `None`) with one cached tree walk.
    pub fn collect(window: Option<HWND>, limit: usize) -> Result<Vec<Element>, String> {
        let error = |what: &str, e: windows::core::Error| format!("{what}: {e}");
        // Without this, a scaled display reports shrunken rectangles and the
        // click lands somewhere else.
        let _pixels = crate::desktop::win32::gdi::PhysicalPixels::enter()
            .map_err(|e| format!("DPI awareness: {e}"))?;
        unsafe {
            // S_FALSE (already initialized) still needs a matching uninit;
            // RPC_E_CHANGED_MODE means another apartment owns this thread.
            let _com = Com(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let window = match window {
                Some(window) => window,
                None => GetForegroundWindow(),
            };
            if window.is_invalid() {
                return Ok(Vec::new());
            }
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| error("CoCreateInstance(CUIAutomation)", e))?;
            let root = automation
                .ElementFromHandle(window)
                .map_err(|e| error("ElementFromHandle", e))?;
            let cache = automation
                .CreateCacheRequest()
                .map_err(|e| error("CreateCacheRequest", e))?;
            for property in [
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
            ] {
                cache
                    .AddProperty(property)
                    .map_err(|e| error("AddProperty", e))?;
            }
            let condition = automation
                .ControlViewCondition()
                .map_err(|e| error("ControlViewCondition", e))?;
            let found = root
                .FindAllBuildCache(TreeScope_Subtree, &condition, &cache)
                .map_err(|e| error("FindAllBuildCache", e))?;
            let count = usize::try_from(found.Length().map_err(|e| error("Length", e))?)
                .unwrap_or(0)
                .min(limit);
            let mut elements = Vec::with_capacity(count);
            for index in 0..count {
                let Ok(element) = found.GetElement(index as i32) else {
                    continue;
                };
                if element.CachedIsOffscreen().is_ok_and(|v| v.as_bool())
                    || element.CachedIsPassword().is_ok_and(|v| v.as_bool())
                {
                    continue;
                }
                let Ok(name) = element.CachedName() else {
                    continue;
                };
                let name = name.to_string();
                if name.trim().is_empty() {
                    continue;
                }
                let Ok(r) = element.CachedBoundingRectangle() else {
                    continue;
                };
                if r.right <= r.left || r.bottom <= r.top {
                    continue;
                }
                elements.push(Element {
                    name,
                    role: element
                        .CachedControlType()
                        .map_or(Role::Other, |t| role(t.0)),
                    bounds: Rect {
                        x: r.left,
                        y: r.top,
                        width: (r.right - r.left) as u32,
                        height: (r.bottom - r.top) as u32,
                    },
                    enabled: element
                        .CachedIsEnabled()
                        .map(|v| v.as_bool())
                        .unwrap_or(true),
                });
            }
            Ok(elements)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn element(name: &str, role: Role, bounds: Rect) -> Element {
        Element {
            name: name.into(),
            role,
            bounds,
            enabled: true,
        }
    }

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    #[test]
    fn normalize_strips_mnemonics_case_and_punctuation() {
        assert_eq!(normalize("&Save As..."), "save as");
        assert_eq!(normalize("  Nuova   cartella! "), "nuova cartella");
        assert_eq!(normalize("Città"), "città");
    }

    #[test]
    fn exact_name_beats_partial_and_interactive_beats_text() {
        let elements = [
            element("Save as", Role::Button, rect(10, 10, 80, 20)),
            element("Save", Role::Text, rect(200, 10, 40, 20)),
            element("Save", Role::Button, rect(300, 10, 40, 20)),
        ];
        assert_eq!(
            best_match("save", &elements, SCREEN),
            Some(rect(300, 10, 40, 20))
        );
    }

    #[test]
    fn trailing_role_word_filters_by_role() {
        let elements = [
            element("Issues", Role::Text, rect(0, 0, 50, 20)),
            element("Issues", Role::Tab, rect(100, 0, 50, 20)),
        ];
        assert_eq!(
            best_match("Issues tab", &elements, SCREEN),
            Some(rect(100, 0, 50, 20))
        );
        // A literal name containing the role word still matches.
        let literal = [element("Open link", Role::Button, rect(5, 5, 60, 20))];
        assert_eq!(
            best_match("open link", &literal, SCREEN),
            Some(rect(5, 5, 60, 20))
        );
    }

    #[test]
    fn ties_prefer_the_smaller_control() {
        let elements = [
            element("Search", Role::Field, rect(0, 0, 800, 40)),
            element("Search", Role::Field, rect(10, 5, 300, 30)),
        ];
        assert_eq!(
            best_match("Search", &elements, SCREEN),
            Some(rect(10, 5, 300, 30))
        );
    }

    #[test]
    fn disabled_and_offscreen_controls_lose() {
        let disabled = Element {
            enabled: false,
            ..element("Send", Role::Button, rect(0, 0, 50, 20))
        };
        let enabled = element("Send", Role::Button, rect(0, 900, 50, 20));
        assert_eq!(
            best_match("send", &[disabled, enabled], SCREEN),
            Some(rect(0, 900, 50, 20))
        );
        let outside = [element("Send", Role::Button, rect(3000, 0, 50, 20))];
        assert_eq!(best_match("send", &outside, SCREEN), None);
    }

    #[test]
    fn bounds_are_clipped_to_the_observation() {
        let elements = [element("Menu", Role::Button, rect(-20, -5, 60, 30))];
        assert_eq!(
            best_match("menu", &elements, SCREEN),
            Some(rect(0, 0, 40, 25))
        );
    }

    #[test]
    fn unrelated_names_do_not_match() {
        let elements = [
            element("File", Role::MenuItem, rect(0, 0, 40, 20)),
            element("Edit", Role::MenuItem, rect(50, 0, 40, 20)),
        ];
        assert_eq!(best_match("Settings", &elements, SCREEN), None);
        assert_eq!(best_match("", &elements, SCREEN), None);
        // A single shared word is not enough for a multi-word query.
        assert_eq!(best_match("file explorer window", &elements, SCREEN), None);
    }

    #[test]
    fn word_boundaries_are_respected() {
        let elements = [element("Saved items", Role::Item, rect(0, 0, 90, 20))];
        assert_eq!(best_match("save", &elements, SCREEN), None);
        let phrase = [element(
            "Open recent files",
            Role::MenuItem,
            rect(0, 0, 90, 20),
        )];
        assert_eq!(
            best_match("recent files", &phrase, SCREEN),
            Some(rect(0, 0, 90, 20))
        );
    }
}
