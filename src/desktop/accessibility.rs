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

use std::{cmp::Ordering, time::Duration};

use serde::{Deserialize, Serialize};

use super::{NormPoint, Rect};

/// Upper bound on elements read from one window. Large browser pages can
/// expose tens of thousands of nodes; the controls a user names are almost
/// always within the first few thousand in tree order.
pub const ELEMENT_LIMIT: usize = 6000;

/// A query that takes longer than this falls back to the next strategy.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Something a user presses or types into, as opposed to text or layout.
    pub fn interactive(self) -> bool {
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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

/// Same label with a typo or a filler word dropped. Deliberately narrow, word
/// by word: overall similarity would pair "Turn on" with "Turn off".
fn close(name: &str, query: &str) -> bool {
    const FILLER: &[&str] = &[
        "a", "the", "to", "con", "di", "il", "la", "lo", "le", "un", "una",
    ];
    fn words(text: &str) -> Vec<&str> {
        let all = text.split(' ');
        let kept: Vec<&str> = all.clone().filter(|w| !FILLER.contains(w)).collect();
        // "Apri con" is not "Apri".
        if kept.len() >= 2 { kept } else { all.collect() }
    }
    let (name, query) = (words(name), words(query));
    name.len() == query.len() && name.iter().zip(&query).all(|(a, b)| a == b || typo(a, b))
}

/// One letter added, dropped, changed or swapped in a long enough word.
/// Numbers and the first two letters must be right: "Page 2" is not "Page 1".
fn typo(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().min(b.len()) < 5 || a[..2] != b[..2] || a.iter().chain(&b).any(|c| c.is_numeric()) {
        return false;
    }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[same..], &b[same..]);
    match a.len().cmp(&b.len()) {
        Ordering::Less => x == &y[1..],
        Ordering::Greater => y == &x[1..],
        Ordering::Equal if x.is_empty() => false,
        Ordering::Equal => {
            x[1..] == y[1..] || (x.len() > 1 && x[0] == y[1] && x[1] == y[0] && x[2..] == y[2..])
        }
    }
}

fn holds_center(outer: Rect, inner: Rect) -> bool {
    let (x, y) = inner.center();
    outer.contains(x, y)
}

/// The distinct controls that match `query` equally well, clipped to `within`.
/// None, one, or several the caller has to choose between.
pub fn best_matches(query: &str, elements: &[Element], within: Rect) -> Vec<Element> {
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

    let mut best = 0;
    let mut found: Vec<Element> = Vec::new();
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
        // Only when nothing matches as written.
        if score == 0 && !name.is_empty() && (close(&name, &query) || close(&name, &stripped)) {
            score = 20;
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
        if score == 0 || score < best {
            continue;
        }
        if score > best {
            best = score;
            found.clear();
        }
        found.push(Element {
            bounds,
            ..element.clone()
        });
    }
    // A control and the same-named one inside it are one target: keep the inner.
    let area = |e: &Element| u64::from(e.bounds.width) * u64::from(e.bounds.height);
    found.sort_by_key(area);
    let mut distinct: Vec<Element> = Vec::new();
    for element in found {
        if !distinct.iter().any(|inner| {
            holds_center(element.bounds, inner.bounds) || holds_center(inner.bounds, element.bounds)
        }) {
            distinct.push(element);
        }
    }
    // Tree order, which is the order the numbered list uses.
    distinct.sort_by_key(|e| (e.bounds.y, e.bounds.x));
    distinct
}

/// The bounds of the single best match. `None` when there is none or several.
pub fn best_match(query: &str, elements: &[Element], within: Rect) -> Option<Rect> {
    match best_matches(query, elements, within).as_slice() {
        [only] => Some(only.bounds),
        _ => None,
    }
}

/// One line of the numbered list: `#3 button “Save” (0.42,0.31)`.
pub fn describe(number: Option<usize>, element: &Element, screen: Rect) -> String {
    let (x, y) = element.bounds.center();
    let at = NormPoint::from_pixel(screen, x, y)
        .map(|p| format!(" ({:.2},{:.2})", p.x, p.y))
        .unwrap_or_default();
    let number = number.map(|n| format!("#{n} ")).unwrap_or_default();
    let role = format!("{:?}", element.role).to_lowercase();
    format!("{number}{role} “{}”{at}", element.name)
}

/// Locate `query` in the foreground window. Blocking; call from a blocking
/// thread. `None` when nothing or more than one thing matches, or the
/// platform has no backend.
pub fn find(query: &str, within: Rect) -> Option<Rect> {
    best_match(query, &matching(query), within)
}

/// Elements `query` may name: those called exactly that, else all of them.
/// Blocking.
fn matching(query: &str) -> Vec<Element> {
    #[cfg(target_os = "windows")]
    if let Ok(exact) = uia::collect_named(None, query)
        && exact.iter().any(|e| e.enabled && e.role.interactive())
    {
        return exact;
    }
    #[cfg(not(target_os = "windows"))]
    let _ = query;
    collect_foreground().unwrap_or_default()
}

/// Run a blocking lookup, giving up after [`LOOKUP_TIMEOUT`].
async fn lookup<T: Default + Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    if !available() {
        return T::default();
    }
    match tokio::time::timeout(LOOKUP_TIMEOUT, tokio::task::spawn_blocking(job)).await {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            tracing::warn!("accessibility lookup failed: {error}");
            T::default()
        }
        Err(_) => {
            tracing::debug!("accessibility lookup timed out");
            T::default()
        }
    }
}

/// Like [`find`] but on a blocking thread.
pub async fn locate(query: String, within: Rect) -> Option<Rect> {
    lookup(move || find(&query, within)).await
}

/// Every named element of the foreground window.
pub async fn foreground() -> Vec<Element> {
    lookup(|| collect_foreground().unwrap_or_default()).await
}

/// Like [`matching`] but on a blocking thread.
pub async fn candidates(query: String) -> Vec<Element> {
    lookup(move || matching(&query)).await
}

/// The element under a screen pixel, or the focused one for `None`.
pub async fn element(at: Option<(i32, i32)>) -> Option<Element> {
    lookup(move || {
        #[cfg(target_os = "windows")]
        return uia::at(at).ok().flatten();
        #[cfg(not(target_os = "windows"))]
        {
            let _ = at;
            None
        }
    })
    .await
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
    use std::sync::{OnceLock, mpsc};

    use windows::{
        Win32::{
            Foundation::{HWND, POINT, RECT},
            System::{
                Com::{
                    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                },
                Variant::VARIANT,
            },
            UI::{
                Accessibility::{
                    CUIAutomation, IUIAutomation, IUIAutomationElement,
                    PropertyConditionFlags_IgnoreCase, TreeScope_Subtree,
                    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId,
                    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
                    UIA_ControlTypePropertyId, UIA_DataItemControlTypeId, UIA_EditControlTypeId,
                    UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_IsEnabledPropertyId,
                    UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId, UIA_ListItemControlTypeId,
                    UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_RadioButtonControlTypeId,
                    UIA_SliderControlTypeId, UIA_SpinnerControlTypeId,
                    UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
                    UIA_TreeItemControlTypeId, UIA_WindowControlTypeId,
                },
                WindowsAndMessaging::GetForegroundWindow,
            },
        },
        core::BSTR,
    };

    use super::{ELEMENT_LIMIT, Element, LOOKUP_TIMEOUT, Role};
    use crate::desktop::Rect;

    type Job = Box<dyn FnOnce(&IUIAutomation) + Send>;

    /// One long-lived thread owns COM, the automation object and the DPI mode,
    /// so a lookup costs a message instead of a COM start-up.
    // ponytail: lookups queue behind an application that hangs, until UI
    // Automation's own timeout. More workers if that ever shows up.
    fn worker() -> &'static mpsc::Sender<Job> {
        static WORKER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
        WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            let spawned = std::thread::Builder::new()
                .name("handsoff-uia".into())
                .spawn(move || {
                    // Without this, a scaled display reports shrunken rectangles
                    // and the click lands somewhere else.
                    let pixels = crate::desktop::win32::gdi::PhysicalPixels::enter();
                    // SAFETY: the only COM initialisation of a thread we own. The
                    // thread lives as long as the process, so it is never undone
                    // while an interface is still in use.
                    let automation: windows::core::Result<IUIAutomation> = unsafe {
                        CoInitializeEx(None, COINIT_MULTITHREADED)
                            .ok()
                            .and_then(|()| {
                                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                            })
                    };
                    match (pixels, automation) {
                        (Ok(_pixels), Ok(automation)) => {
                            for job in rx {
                                job(&automation);
                            }
                        }
                        (pixels, automation) => tracing::warn!(
                            "UI Automation is unavailable: {:?} {:?}",
                            pixels.err(),
                            automation.err()
                        ),
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!("UI Automation thread: {error}");
            }
            tx
        })
    }

    fn on_worker<T: Send + 'static>(
        job: impl FnOnce(&IUIAutomation) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = mpsc::sync_channel(1);
        worker()
            .send(Box::new(move |automation| {
                let _ = tx.send(job(automation));
            }))
            .map_err(|_| "UI Automation is unavailable".to_owned())?;
        rx.recv_timeout(LOOKUP_TIMEOUT)
            .map_err(|_| "UI Automation did not answer in time".to_owned())?
    }

    fn error(what: &str) -> impl Fn(windows::core::Error) -> String {
        move |e| format!("{what}: {e}")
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

    fn rect(r: RECT) -> Option<Rect> {
        (r.right > r.left && r.bottom > r.top).then(|| Rect {
            x: r.left,
            y: r.top,
            width: (r.right - r.left) as u32,
            height: (r.bottom - r.top) as u32,
        })
    }

    /// Read named, on-screen elements under `window` (the foreground window
    /// when `None`) with one cached tree walk.
    pub fn collect(window: Option<HWND>, limit: usize) -> Result<Vec<Element>, String> {
        let window = window.map(|w| w.0 as isize);
        on_worker(move |automation| walk(automation, window, None, limit))
    }

    /// Only the elements of the foreground window called exactly `name`,
    /// ignoring case. Much cheaper than reading the whole tree.
    pub fn collect_named(window: Option<HWND>, name: &str) -> Result<Vec<Element>, String> {
        let window = window.map(|w| w.0 as isize);
        let name = name.to_owned();
        on_worker(move |automation| walk(automation, window, Some(&name), ELEMENT_LIMIT))
    }

    /// The element under a screen pixel, or the focused one for `None`.
    pub fn at(point: Option<(i32, i32)>) -> Result<Option<Element>, String> {
        on_worker(move |automation| reach(automation, point))
    }

    fn walk(
        automation: &IUIAutomation,
        window: Option<isize>,
        name: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Element>, String> {
        // SAFETY: COM calls on the thread that initialised COM, on interfaces
        // that live until the end of this block. A window handle is only a
        // number: UI Automation rejects a stale one with an error.
        unsafe {
            let window = match window {
                Some(window) => HWND(window as _),
                None => GetForegroundWindow(),
            };
            if window.is_invalid() {
                return Ok(Vec::new());
            }
            let root = automation
                .ElementFromHandle(window)
                .map_err(error("ElementFromHandle"))?;
            let cache = automation
                .CreateCacheRequest()
                .map_err(error("CreateCacheRequest"))?;
            for property in [
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
            ] {
                cache.AddProperty(property).map_err(error("AddProperty"))?;
            }
            let mut condition = automation
                .ControlViewCondition()
                .map_err(error("ControlViewCondition"))?;
            if let Some(name) = name {
                let named = automation
                    .CreatePropertyConditionEx(
                        UIA_NamePropertyId,
                        &VARIANT::from(BSTR::from(name)),
                        PropertyConditionFlags_IgnoreCase,
                    )
                    .map_err(error("CreatePropertyConditionEx"))?;
                condition = automation
                    .CreateAndCondition(&condition, &named)
                    .map_err(error("CreateAndCondition"))?;
            }
            let found = root
                .FindAllBuildCache(TreeScope_Subtree, &condition, &cache)
                .map_err(error("FindAllBuildCache"))?;
            let count = usize::try_from(found.Length().map_err(error("Length"))?)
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
                let Some(bounds) = element.CachedBoundingRectangle().ok().and_then(rect) else {
                    continue;
                };
                elements.push(Element {
                    name,
                    role: element
                        .CachedControlType()
                        .map_or(Role::Other, |t| role(t.0)),
                    bounds,
                    enabled: element
                        .CachedIsEnabled()
                        .map(|v| v.as_bool())
                        .unwrap_or(true),
                });
            }
            Ok(elements)
        }
    }

    fn reach(
        automation: &IUIAutomation,
        point: Option<(i32, i32)>,
    ) -> Result<Option<Element>, String> {
        let named = |element: &IUIAutomationElement| {
            // SAFETY: a property read on a live interface, on the COM thread.
            let name = unsafe { element.CurrentName() };
            name.map(|n| n.to_string())
                .ok()
                .filter(|n| !n.trim().is_empty())
        };
        // SAFETY: as in `walk`. The point is passed by value.
        unsafe {
            let mut element = match point {
                Some((x, y)) => automation.ElementFromPoint(POINT { x, y }),
                None => automation.GetFocusedElement(),
            }
            .map_err(error("element"))?;
            let walker = automation
                .ControlViewWalker()
                .map_err(error("ControlViewWalker"))?;
            // An icon or a blank part of a button has no name: its parent does.
            for _ in 0..2 {
                if named(&element).is_some() {
                    break;
                }
                match walker.GetParentElement(&element) {
                    Ok(parent) => element = parent,
                    Err(_) => break,
                }
            }
            if element.CurrentIsPassword().is_ok_and(|v| v.as_bool()) {
                return Ok(None);
            }
            let Some(name) = named(&element) else {
                return Ok(None);
            };
            let Some(bounds) = element.CurrentBoundingRectangle().ok().and_then(rect) else {
                return Ok(None);
            };
            Ok(Some(Element {
                name,
                role: element
                    .CurrentControlType()
                    .map_or(Role::Other, |t| role(t.0)),
                bounds,
                enabled: element
                    .CurrentIsEnabled()
                    .map(|v| v.as_bool())
                    .unwrap_or(true),
            }))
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
    fn controls_that_match_equally_well_are_all_returned() {
        let elements = [
            element("Cerca", Role::Field, rect(0, 0, 300, 30)),
            element("Cerca", Role::Button, rect(400, 0, 40, 30)),
        ];
        assert_eq!(best_matches("Cerca", &elements, SCREEN).len(), 2);
        assert_eq!(best_match("Cerca", &elements, SCREEN), None);
        assert_eq!(
            best_matches("Cerca button", &elements, SCREEN),
            [elements[1].clone()]
        );
        // A control and the same-named control inside it are one target.
        let nested = [
            element("Search", Role::Field, rect(0, 0, 800, 40)),
            element("Search", Role::Field, rect(10, 5, 300, 30)),
        ];
        assert_eq!(best_matches("Search", &nested, SCREEN), [nested[1].clone()]);
    }

    #[test]
    fn small_typos_and_dropped_filler_words_still_match() {
        for (label, query) in [
            ("Impostazioni", "Impostazoni"),
            ("Impostazioni", "Impostazionii"),
            ("Preferences", "Prefrences"),
            ("Salva nome", "Salva con nome"),
            ("Apri il file", "Apri file"),
        ] {
            let elements = [element(label, Role::Button, rect(0, 0, 90, 20))];
            assert_eq!(
                best_match(query, &elements, SCREEN),
                Some(rect(0, 0, 90, 20)),
                "{query} -> {label}"
            );
        }
    }

    #[test]
    fn a_similar_name_that_means_something_else_does_not_match() {
        for (label, query) in [
            ("Uninstall", "Install"),
            ("Turn off", "Turn on"),
            ("Page 2", "Page 1"),
            ("Report 2025", "Report 2026"),
            ("Safe", "Save"),
            ("Except", "Accept"),
            ("Disable", "Enable"),
            ("Apri", "Apri con"),
        ] {
            let elements = [element(label, Role::Button, rect(0, 0, 90, 20))];
            assert_eq!(
                best_match(query, &elements, SCREEN),
                None,
                "{query} -> {label}"
            );
        }
        // A real match always beats a near one.
        let both = [
            element("Contatti", Role::Button, rect(0, 0, 90, 20)),
            element("Contatto", Role::Button, rect(0, 50, 90, 20)),
        ];
        assert_eq!(
            best_match("Contatto", &both, SCREEN),
            Some(rect(0, 50, 90, 20))
        );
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

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::{collection::vec, prelude::*};

    fn any_rect() -> impl Strategy<Value = Rect> {
        // Window positions from broken providers reach the extremes.
        let origin = prop_oneof![-5000i32..5000, any::<i32>()];
        let size = prop_oneof![0u32..5000, any::<u32>()];
        (origin.clone(), origin, size.clone(), size).prop_map(|(x, y, width, height)| Rect {
            x,
            y,
            width,
            height,
        })
    }

    fn any_element() -> impl Strategy<Value = Element> {
        let role = prop_oneof![
            Just(Role::Button),
            Just(Role::Field),
            Just(Role::Text),
            Just(Role::Window)
        ];
        // A few shared words, so ties and partial matches actually happen.
        let name = prop_oneof![
            "(save|file|all|x){0,4}( (save|file|all)){0,3}",
            "\\PC{0,20}"
        ];
        (name, role, any_rect(), any::<bool>()).prop_map(|(name, role, bounds, enabled)| Element {
            name,
            role,
            bounds,
            enabled,
        })
    }

    proptest! {
        #[test]
        fn normalizing_is_stable_and_single_spaced(text in "\\PC{0,60}") {
            let once = normalize(&text);
            prop_assert_eq!(&normalize(&once), &once);
            prop_assert!(!once.starts_with(' ') && !once.ends_with(' ') && !once.contains("  "));
        }

        #[test]
        fn a_name_scores_full_against_itself_and_nothing_scores_outside_the_scale(
            name in "\\PC{0,40}",
            query in "\\PC{0,40}",
        ) {
            let (name, query) = (normalize(&name), normalize(&query));
            prop_assert_eq!(name_score(&name, &name), if name.is_empty() { 0 } else { 100 });
            prop_assert!([0, 40, 60, 75, 85, 100].contains(&name_score(&name, &query)));
        }

        #[test]
        fn typos_read_the_same_both_ways(a in "[a-z0-9]{0,9}", b in "[a-z0-9]{0,9}") {
            prop_assert_eq!(typo(&a, &b), typo(&b, &a));
            prop_assert_eq!(close(&a, &b), close(&b, &a));
        }

        #[test]
        fn matching_never_panics_and_answers_inside_the_screen(
            query in prop_oneof!["(save|file|all|sva|button| ){0,5}", "\\PC{0,30}"],
            elements in vec(any_element(), 0..12),
            within in any_rect(),
        ) {
            let found = best_matches(&query, &elements, within);
            for element in &found {
                prop_assert_eq!(intersect(element.bounds, within), Some(element.bounds));
                prop_assert!(elements.iter().any(|e| e.name == element.name));
                describe(Some(1), element, within);
            }
            prop_assert_eq!(best_match(&query, &elements, within).is_some(), found.len() == 1);
        }
    }
}
