//! Recognizes exact local commands and hands their updates to the control gate.
use url::Url;

use super::{Action, ControlError, NormPoint, ResultMsg, Target, Update, native, work};
use crate::desktop::{Primitive, Receipt, WindowInfo};
use tokio::time::Instant;

/// Only called by the owner after normal submission and any required review.
/// These targets are already known. Neither grounding nor model verification is needed.
pub(super) async fn execute(
    work: &mut work::Work,
    update: Update,
) -> Result<ResultMsg, ControlError> {
    let receipt = match update {
        Update::Ready(Action::Scroll {
            target: Target::Point(target),
            delta,
        }) => {
            let before = work.before().await?;
            work.apply(before.observation_id, Primitive::Scroll { target, delta })
                .await?
        }
        Update::Ready(Action::Key { chord }) => {
            let before = work.capture(work.capture_request.clone()).await?;
            if !is_browser(before.active_window.as_ref()) {
                return Ok(ResultMsg::Failed(
                    "Focused window is no longer a browser".into(),
                ));
            }
            work.apply(before.observation_id, Primitive::Key { chord })
                .await?
        }
        Update::SemanticAction { intent, target, .. }
            if intent == "open_url" || intent == "launch_app" =>
        {
            let before = work.before().await?;
            let started_at = Instant::now();
            if work.desktop.dry_run() {
                // No model waits for the answer: the printed line is enough.
                let _ = native::rehearse(&intent, &target);
            } else {
                work.wait(native::launch(&intent, &target)).await?;
            }
            Receipt {
                observation_id: before.observation_id,
                started_at,
                completed_at: Instant::now(),
            }
        }
        _ => {
            return Err(ControlError::InvalidRequest(
                "Unsupported local command".into(),
            ));
        }
    };
    Ok(work::executed(receipt, None))
}

pub(super) fn parse(text: &str) -> Option<Update> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 80 {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if [" and ", " then ", "然后", "接着", "并且", ";", "，", ","]
        .iter()
        .any(|connector| lower.contains(connector))
    {
        return None;
    }
    if opens_browser(&lower) {
        return Some(Update::SemanticAction {
            intent: "launch_app".into(),
            target: "browser".into(),
            expected_effect: String::new(),
        });
    }
    for verb in ["open ", "apri "] {
        if lower.starts_with(verb) {
            return open_url(text[verb.len()..].trim());
        }
    }

    let phrase = text
        .to_lowercase()
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let phrase = english(phrase.trim_end_matches(['.', '!', '。', '！']));
    let action = match phrase {
        "clear" | "clear screen" | "clear annotations" | "clear overlay" | "清除标注"
        | "清空标注" => Action::Clear,
        _ => Action::Scroll {
            target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
            delta: scroll_delta(phrase)?,
        },
    };
    Some(Update::Ready(action))
}

pub(super) fn parse_browser(text: &str, active_window: Option<&WindowInfo>) -> Option<Update> {
    if text.trim().chars().count() > 80 || !is_browser(active_window) {
        return None;
    }
    let phrase = text
        .to_lowercase()
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mac = cfg!(target_os = "macos");
    let modifier = if mac { "Cmd" } else { "Ctrl" };
    let keys: &[&str] = match english(phrase.trim_end_matches(['.', '!', '。', '！'])) {
        "next tab" | "下一个标签页" => &["Ctrl", "Tab"],
        "previous tab" | "prev tab" | "上一个标签页" => &["Ctrl", "Shift", "Tab"],
        "select all" | "全选" => &[modifier, "a"],
        "reload" | "refresh" | "刷新" | "刷新页面" | "重新加载" => &[modifier, "r"],
        "back" | "go back" | "后退" | "返回上一页" => {
            if mac {
                &["Cmd", "["]
            } else {
                &["Alt", "Left"]
            }
        }
        "forward" | "go forward" | "前进" => {
            if mac {
                &["Cmd", "]"]
            } else {
                &["Alt", "Right"]
            }
        }
        "find" | "查找" | "页内查找" => &[modifier, "f"],
        "full screen" | "exit full screen" => {
            if mac {
                &["Ctrl", "Cmd", "f"]
            } else {
                &["F11"]
            }
        }
        _ => return None,
    };
    let chord = keys.iter().map(|key| (*key).to_owned()).collect();
    Some(Update::Ready(Action::Key { chord }))
}

fn opens_browser(lower: &str) -> bool {
    let words: Vec<_> = lower
        .trim_end_matches(['.', '!'])
        .split_ascii_whitespace()
        .collect();
    let [verb, rest @ ..] = words.as_slice() else {
        return false;
    };
    let rest = match rest {
        ["a" | "the" | "my" | "il" | "un" | "mio", rest @ ..] => rest,
        rest => rest,
    };
    matches!(
        *verb,
        "open" | "launch" | "start" | "apri" | "aprimi" | "avvia"
    ) && native::any_browser(&rest.join(" "))
}

fn open_url(target: &str) -> Option<Update> {
    if target.starts_with('-') || target.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let url = Url::parse(target).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then(|| Update::SemanticAction {
        intent: "open_url".into(),
        target: target.into(),
        expected_effect: "Open URL".into(),
    })
}

/// Italian wording for the same commands.
fn english(phrase: &str) -> &str {
    match phrase {
        "pulisci lo schermo" | "cancella le annotazioni" => "clear screen",
        "pagina su" => "page up",
        "pagina giù" | "pagina giu" => "page down",
        "scorri su" | "scorri in alto" => "scroll up",
        "scorri giù" | "scorri giu" | "scorri in basso" => "scroll down",
        "scheda successiva" => "next tab",
        "scheda precedente" => "previous tab",
        "seleziona tutto" => "select all",
        "ricarica" | "ricarica la pagina" | "aggiorna la pagina" => "reload",
        "indietro" | "torna indietro" => "back",
        "avanti" | "vai avanti" => "forward",
        "cerca nella pagina" => "find",
        "fullscreen"
        | "go full screen"
        | "schermo intero"
        | "a schermo intero"
        | "metti a schermo intero"
        | "mettilo a schermo intero"
        | "metti schermo intero"
        | "a tutto schermo"
        | "metti a tutto schermo" => "full screen",
        "esci da schermo intero" | "esci dallo schermo intero" | "togli lo schermo intero" => {
            "exit full screen"
        }
        other => other,
    }
}

fn scroll_delta(phrase: &str) -> Option<i32> {
    // The desktop backends use positive for up (X11 button 4) and negative
    // for down (X11 button 5).
    match phrase {
        "scroll up" | "向上滚" => Some(3),
        "scroll down" | "向下滚" => Some(-3),
        "page up" => Some(8),
        "page down" => Some(-8),
        _ => {
            let rest = phrase
                .strip_prefix("scroll ")
                .or_else(|| phrase.strip_prefix("scorri "))?;
            let (direction, count) = rest.split_once(' ')?;
            let sign = match direction {
                "up" | "su" => 1,
                "down" | "giù" | "giu" => -1,
                _ => return None,
            };
            if !count.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let steps = count.bytes().fold(0, |steps, digit| {
                (steps * 10 + i32::from(digit - b'0')).min(20)
            });
            (steps > 0).then_some(sign * steps)
        }
    }
}

fn is_browser(window: Option<&WindowInfo>) -> bool {
    const NAMES: &[&str] = &[
        "firefox", "chrome", "chromium", "brave", "safari", "vivaldi", "opera",
    ];
    const TITLE_EXACT: &[&str] = &[
        "firefox",
        "mozilla firefox",
        "google chrome",
        "chromium",
        "brave",
        "safari",
        "vivaldi",
        "opera",
        "microsoft edge",
    ];
    const TITLE_BROWSERS: &[&str] = &[
        "google chrome",
        "chrome",
        "chromium",
        "mozilla firefox",
        "firefox",
        "brave",
        "microsoft edge",
        "edge",
        "vivaldi",
        "opera",
        "safari",
    ];
    let Some(window) = window else { return false };
    let boundary = |c: char| !c.is_alphanumeric();
    let app = window
        .app
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    // Windows reports window classes here. Electron shares Chromium's classes.
    let generic = app.starts_with("chrome_widgetwin_")
        || matches!(
            app.as_str(),
            "chrome_renderwidgethosthwnd" | "mozillawindowclass"
        );
    if !app.is_empty() && !generic {
        // Hyphenated app IDs such as google-chrome and microsoft-edge split into tokens.
        return app
            .split(boundary)
            .any(|token| NAMES.contains(&token) || matches!(token, "msedge" | "edge" | "arc"));
    }
    let title = window.title.trim().to_ascii_lowercase();
    TITLE_EXACT.contains(&title.as_str())
        || TITLE_BROWSERS.iter().any(|browser| {
            title.ends_with(&format!(" - {browser}"))
                || title.ends_with(&format!(" — {browser}"))
                || title.ends_with(&format!(" | {browser}"))
                || title.ends_with(&format!(" ({browser})"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_clear_and_scroll_phrases_follow_the_desktop_scroll_sign() {
        for text in [
            "clear",
            "  CLEAR\t SCREEN!  ",
            "clear annotations.",
            "clear overlay",
            "清除标注。",
            "清空标注！",
        ] {
            assert_eq!(parse(text), Some(Update::Ready(Action::Clear)), "{text}");
        }
        for (text, delta) in [
            ("scroll up", 3),
            ("向上滚", 3),
            ("scroll up 5", 5),
            ("scroll up 100000000000000000000", 20),
            ("page up", 8),
            ("scroll down", -3),
            ("向下滚", -3),
            ("scroll down 25", -20),
            ("page down", -8),
        ] {
            assert_eq!(
                parse(text),
                Some(Update::Ready(Action::Scroll {
                    target: Target::Point(NormPoint { x: 0.5, y: 0.5 }),
                    delta,
                })),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_composite_and_unrecognized_commands() {
        for text in [
            "",
            "   ",
            "clear screen AND scroll up",
            "clear THEN next tab",
            "清除标注然后向上滚",
            "清除标注接着向上滚",
            "清除标注并且向上滚",
            "clear;scroll down",
            "clear,scroll down",
            "清除标注，向上滚",
            "scroll down 0",
            "scroll up -5",
            "scroll down 3 pages",
            "click here",
            "type hello",
            "again",
            "open terminal",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        let long = format!("open https://example.com/{}", "界".repeat(60));
        assert_eq!(parse(&long), None);
    }

    #[test]
    fn tab_switching_requires_a_browser_name_or_token() {
        let window = |app: &str, title: &str| WindowInfo {
            id: String::new(),
            title: title.into(),
            app: Some(app.into()),
            bounds: None,
        };
        let firefox = window("FireFox", "Inbox");
        let chrome = window("org.chromium.Chromium", "Draft");
        let safari = window("", "Inbox (Safari)");
        let editor = window("Editor", "Knowledge");
        let next = Some(Update::Ready(Action::Key {
            chord: vec!["Ctrl".into(), "Tab".into()],
        }));
        let previous = Some(Update::Ready(Action::Key {
            chord: vec!["Ctrl".into(), "Shift".into(), "Tab".into()],
        }));
        for app in [
            "Chrome_WidgetWin_1",
            "chrome_widgetwin_0",
            "Chrome_WidgetWin_2",
            "Chrome_RenderWidgetHostHWND",
        ] {
            assert_eq!(
                parse_browser(
                    "next tab",
                    Some(&window(app, "main.rs — Visual Studio Code"))
                ),
                None
            );
            for title in ["Inbox — Google Chrome", "Inbox — Microsoft Edge"] {
                assert_eq!(parse_browser("next tab", Some(&window(app, title))), next);
            }
        }
        assert_eq!(
            parse_browser(
                "next tab",
                Some(&window("MozillaWindowClass", "Docs — Mozilla Firefox"))
            ),
            next
        );
        assert_eq!(
            parse_browser("next tab", Some(&window("MozillaWindowClass", "Notes"))),
            None
        );
        assert_eq!(parse_browser("next tab", Some(&firefox)), next);
        assert_eq!(parse_browser("下一个标签页", Some(&chrome)), next);
        for text in ["previous tab", "prev tab", "上一个标签页"] {
            assert_eq!(parse_browser(text, Some(&safari)), previous);
        }
        assert_eq!(parse_browser("next tab", Some(&editor)), None);
        assert_eq!(parse_browser("next tab", None), None);
        assert_eq!(parse("next tab"), None);
        for w in [
            window("Editor", "Google Chrome"),
            window("", "Edge Case Handling — VS Code"),
            window("", "Arc"),
            window("", "Microsoft Edgeware"),
            window("", "firefox-notes.md"),
        ] {
            assert_eq!(parse_browser("next tab", Some(&w)), None);
        }
        assert_eq!(
            parse_browser("NEXT TAB!", Some(&window("", "Inbox — Microsoft Edge"))),
            next
        );
    }

    #[test]
    fn italian_phrases_do_what_the_english_ones_do() {
        for (italian, english) in [
            ("scorri su", "scroll up"),
            ("Scorri in alto.", "scroll up"),
            ("scorri giù", "scroll down"),
            ("scorri giu 5", "scroll down 5"),
            ("scorri in basso", "scroll down"),
            ("pagina su", "page up"),
            ("pagina giù", "page down"),
            ("pulisci lo schermo", "clear screen"),
            ("cancella le annotazioni", "clear annotations"),
            ("apri https://example.com/a", "open https://example.com/a"),
        ] {
            assert!(parse(english).is_some(), "{english}");
            assert_eq!(parse(italian), parse(english), "{italian}");
        }
        let firefox = WindowInfo {
            id: String::new(),
            title: "Inbox".into(),
            app: Some("Firefox".into()),
            bounds: None,
        };
        for (italian, english) in [
            ("scheda successiva", "next tab"),
            ("scheda precedente", "previous tab"),
            ("seleziona tutto", "select all"),
            ("ricarica", "reload"),
            ("aggiorna la pagina", "reload"),
            ("indietro", "back"),
            ("avanti", "forward"),
            ("cerca nella pagina", "find"),
            ("Metti a schermo intero.", "full screen"),
            ("esci dallo schermo intero", "exit full screen"),
        ] {
            assert!(
                parse_browser(english, Some(&firefox)).is_some(),
                "{english}"
            );
            assert_eq!(
                parse_browser(italian, Some(&firefox)),
                parse_browser(english, Some(&firefox)),
                "{italian}"
            );
        }
        // More than the command is a request for the model, not a shortcut.
        assert_eq!(parse("scorri giù fino al fondo"), None);
        assert_eq!(
            parse_browser("seleziona tutto e cancella", Some(&firefox)),
            None
        );
    }

    #[test]
    fn a_plain_request_for_the_browser_needs_no_model() {
        for text in [
            "Apri il browser.",
            "apri un browser",
            "Aprimi il browser!",
            "avvia il browser web",
            "open the browser",
            "Open browser",
        ] {
            assert!(
                matches!(parse(text), Some(Update::SemanticAction { intent, target, .. })
                    if intent == "launch_app" && target == "browser"),
                "{text}"
            );
        }
        for text in [
            "browser",
            "apri tor browser",
            "apri il browser e cerca gatti",
            "chiudi il browser",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn opens_only_a_single_http_url_and_preserves_its_spelling() {
        for target in ["https://example.com/Mixed?q=2", "http://localhost:8080"] {
            assert_eq!(
                parse(&format!("  OpEn  {target}  ")),
                Some(Update::SemanticAction {
                    intent: "open_url".into(),
                    target: target.into(),
                    expected_effect: "Open URL".into(),
                })
            );
        }
        for text in [
            "open ",
            "open example.com",
            "open https://",
            "open -https://example.com",
            "open ftp://example.com/",
            "open file:///tmp/example",
            "open https://example.com/ next please",
            "open https://exam\tple.com",
            "open https://example.com/\0abc",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn browser_shortcuts_are_exact_and_require_browser_focus() {
        let mut window = WindowInfo {
            id: String::new(),
            title: "Inbox".into(),
            app: Some("Firefox".into()),
            bounds: None,
        };
        for text in [
            "select all and press delete",
            "find foo",
            "全选然后删除",
            "刷新并提交",
        ] {
            assert_eq!(parse_browser(text, Some(&window)), None, "{text}");
        }
        assert_eq!(
            parse_browser("  SELECT   ALL！ ", Some(&window)),
            parse_browser("全选", Some(&window))
        );
        window.app = Some("Editor".into());
        for text in ["select all", "刷新", "back", "forward", "查找"] {
            assert_eq!(parse_browser(text, Some(&window)), None);
            assert_eq!(parse_browser(text, None), None);
        }
    }
}
