//! Destructive proposals are held before any motor or native action runs.
use url::Url;

use super::*;
use crate::desktop::accessibility::Role;

const REPEAT_ACTION_LIMIT: usize = 4;
const REPEAT_CLICK_TOLERANCE: f64 = 0.008 + 1e-9;

#[derive(Default)]
pub(super) struct RepeatGuard {
    last: Option<Update>,
    streak: usize,
}

impl RepeatGuard {
    pub(super) fn blocks(&mut self, update: &Update) -> bool {
        if self
            .last
            .as_ref()
            .is_some_and(|last| identical(last, update))
        {
            self.streak = self.streak.saturating_add(1);
        } else {
            self.streak = 1;
        }
        self.last = Some(update.clone());
        self.streak >= REPEAT_ACTION_LIMIT
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

fn identical(a: &Update, b: &Update) -> bool {
    match (a, b) {
        (
            Update::Ready(Action::Click {
                target: Target::Point(a),
                button: a_button,
                count: a_count,
            }),
            Update::Ready(Action::Click {
                target: Target::Point(b),
                button: b_button,
                count: b_count,
            }),
        ) => {
            a_button == b_button
                && a_count == b_count
                && (a.x - b.x).abs() <= REPEAT_CLICK_TOLERANCE
                && (a.y - b.y).abs() <= REPEAT_CLICK_TOLERANCE
        }
        _ => a == b,
    }
}

fn shell(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    starts_with_del(&text)
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| {
                matches!(
                    word,
                    "rm" | "rmdir"
                        | "erase"
                        | "shred"
                        | "unlink"
                        | "mkfs"
                        | "dd"
                        | "wipefs"
                        | "truncate"
                        | "chmod"
                        | "chown"
                        | "chgrp"
                        | "setfacl"
                        | "remove-item"
                        | "diskpart"
                        | "icacls"
                        | "revoke"
                        | "grant"
                )
            })
}

/// "del" is also the most common word of Italian. It deletes files only where
/// a command can start: first on the line, or after "&&", "|" or "cmd /c".
fn starts_with_del(text: &str) -> bool {
    text.split(['\n', '\r', '&', '|', ';', '(', '{', '"'])
        .any(|command| {
            let mut before = "/c";
            command.split_whitespace().any(|word| {
                let starts = before.starts_with(['/', '-']);
                before = word;
                let word = word.trim_start_matches('\'');
                starts && word.split(|c: char| !c.is_alphanumeric()).next() == Some("del")
            })
        })
}

/// Opening a page does nothing by itself, unless its address is an order: a
/// step of the path, or an action parameter, that says little more than the
/// verb. Words to search for and the titles of articles are not orders.
fn orders(address: &str) -> bool {
    let brief = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .count()
            <= 2
            && destructive(text)
    };
    let Ok(url) = Url::parse(address) else {
        return destructive(address);
    };
    url.path_segments()
        .is_some_and(|mut steps| steps.any(brief))
        || url.query_pairs().any(|(key, value)| {
            destructive(&key)
                || (matches!(
                    key.to_ascii_lowercase().as_str(),
                    "action"
                        | "act"
                        | "do"
                        | "cmd"
                        | "command"
                        | "op"
                        | "operation"
                        | "mode"
                        | "task"
                        | "method"
                ) && brief(&value))
        })
}

pub(super) fn destructive(label: &str) -> bool {
    label
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "delete"
                    | "remove"
                    | "trash"
                    | "erase"
                    | "send"
                    | "submit"
                    | "purchase"
                    | "buy"
                    | "pay"
                    | "checkout"
                    | "publish"
                    | "grant"
                    | "revoke"
                    | "permissions"
                    | "permission"
                    | "uninstall"
                    | "overwrite"
                    | "deletion"
                    | "removal"
                    | "approve"
                    | "allow"
                    // Italian interfaces.
                    | "elimina"
                    | "eliminare"
                    | "cancella"
                    | "cancellare"
                    | "rimuovi"
                    | "rimuovere"
                    | "cestino"
                    | "cestina"
                    | "svuota"
                    | "invia"
                    | "inviare"
                    | "paga"
                    | "pagare"
                    | "acquista"
                    | "acquistare"
                    | "compra"
                    | "comprare"
                    | "pubblica"
                    | "pubblicare"
                    | "approva"
                    | "consenti"
                    | "autorizza"
                    | "concedi"
                    | "revoca"
                    | "autorizzazioni"
                    | "permessi"
                    | "disinstalla"
                    | "disinstallare"
                    | "sovrascrivi"
                    | "sovrascrivere"
                    | "eliminazione"
                    | "cancellazione"
                    | "rimozione"
            )
        })
}

/// A label longer than this is a list row or a sentence, not a command.
const LABEL_WORDS: usize = 6;

/// A label that only says "go ahead": what it agrees to is in the window.
pub(super) fn affirmative(label: &str) -> bool {
    matches!(
        label
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
            .as_str(),
        "ok" | "yes"
            | "yes to all"
            | "continue"
            | "proceed"
            | "confirm"
            | "accept"
            | "agree"
            | "apply"
            | "next"
            | "done"
            | "sì"
            | "si"
            | "sì a tutti"
            | "va bene"
            | "continua"
            | "procedi"
            | "conferma"
            | "accetta"
            | "accetto"
            | "applica"
            | "avanti"
    )
}

/// A question that names no destructive verb but says there is no way back.
/// Only read around an "OK": as a label these words would press nothing.
fn irreversible(line: &str) -> bool {
    let line = line.to_lowercase().replace('’', "'");
    [
        "irreversibl",
        "irreversibil",
        "permanently",
        "definitivamente",
        "can't be undone",
        "cannot be undone",
        "non può essere annullat",
    ]
    .iter()
    .any(|phrase| line.contains(phrase))
}

/// Whether a chord presses the focused control: `true` for Enter, `false` for Space.
pub(super) fn activates(chord: &[String]) -> Option<bool> {
    let [key] = chord else {
        return None;
    };
    match key.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(true),
        "space" | " " => Some(false),
        _ => None,
    }
}

/// What makes pressing this element need confirmation: its own label, or the
/// question it answers (`window` holds the window's title and text, by line).
pub(super) fn held(name: &str, role: Role, enter: bool, window: &str) -> Option<String> {
    // Clicking into a field only focuses it. Enter in one can send.
    if role == Role::Window || (matches!(role, Role::Field | Role::ComboBox) && !enter) {
        return None;
    }
    if name.split_whitespace().count() <= LABEL_WORDS && destructive(name) {
        return Some(name.to_owned());
    }
    if !affirmative(name) {
        return None;
    }
    let question = window
        .lines()
        .find(|line| destructive(line) || irreversible(line))?;
    let question: String = question.chars().take(80).collect();
    Some(format!("{name} ({question})"))
}

/// Whether an update acts on the desktop (moves or clicks the pointer, presses
/// keys, types, opens or focuses things) as opposed to looking at it, drawing on
/// the HUD or stopping. Matched exhaustively, so a new kind of update has to be
/// placed on one side or the other.
pub(super) fn acts_on_desktop(update: &Update) -> bool {
    match update {
        Update::SemanticAction { .. } => true,
        Update::Ready(action) => match action {
            Action::Move { .. }
            | Action::Click { .. }
            | Action::Drag { .. }
            | Action::Scroll { .. }
            | Action::Key { .. }
            | Action::Text(_) => true,
            Action::Inspect { .. }
            | Action::Wait(_)
            | Action::Stop
            | Action::Circle { .. }
            | Action::Box { .. }
            | Action::Arrow { .. }
            | Action::Label { .. }
            | Action::Clear => false,
        },
        Update::Begin(_) | Update::Delta(_) | Update::Cancelled(_) | Update::SceneDelta { .. } => {
            false
        }
    }
}

pub(super) fn classify(update: &Update, review_id: u64, timeout: Duration) -> Gate {
    let review = match update {
        Update::Ready(Action::Key { chord }) => {
            if chord.is_empty() || chord.iter().any(|k| k.trim().is_empty()) {
                return Gate::Block("Empty key chord".into());
            }
            let chord = chord.join("+").to_ascii_lowercase();
            chord.split(['+', ' ']).any(|key| {
                matches!(key, "delete" | "del" | "backspace")
                    || (matches!(key, "enter" | "return") && chord.contains('+'))
            })
        }
        Update::Ready(Action::Text(text)) => shell(text),
        Update::Ready(
            Action::Click {
                target: Target::Query(label),
                ..
            }
            | Action::Drag {
                to: Target::Query(label),
                ..
            },
        ) => destructive(label),
        Update::SemanticAction {
            intent,
            target,
            expected_effect,
        } => match intent.to_ascii_lowercase().as_str() {
            // What a page or a program is for is not what opening it does.
            "open_url" => orders(target),
            "launch_app" | "clipboard_paste" => shell(target),
            "focus_window" => false,
            _ => {
                destructive(intent)
                    || shell(target)
                    || destructive(target)
                    || destructive(expected_effect)
            }
        },
        _ => false,
    };
    if review {
        Gate::Review {
            review_id,
            deadline: Instant::now() + timeout,
        }
    } else {
        Gate::Allow
    }
}

/// The prompt for something held because of what it would reach.
pub(super) fn held_summary(update: &Update, what: &str) -> String {
    let verb = match update {
        Update::Ready(Action::Key { chord }) => format!("{} on", chord.join("+")),
        Update::Ready(Action::Drag { .. }) => "Drag to".into(),
        _ => "Click".into(),
    };
    format!("{verb} {what}")
}

pub(super) fn summary(update: &Update) -> String {
    let detail = match update {
        Update::Ready(Action::Key { chord }) => chord.join("+"),
        Update::Ready(Action::Text(text)) => format!("Type {text}"),
        Update::Ready(Action::Click {
            target: Target::Query(label),
            ..
        }) => format!("Click {label}"),
        Update::Ready(Action::Drag {
            to: Target::Query(label),
            ..
        }) => format!("Drag to {label}"),
        Update::SemanticAction {
            expected_effect, ..
        } if destructive(expected_effect) => expected_effect.clone(),
        Update::SemanticAction { intent, target, .. } => format!("{intent} {target}"),
        _ => crate::ui_copy::STATUS_REVIEWING.to_owned(),
    };
    detail.split_whitespace().collect::<Vec<_>>().join(" ")
}

// The frozen observation has no element identity. Require the same focus,
// display layout and image, allowing only small per-channel capture noise.
// The human pointer can move independently of the target during confirmation.
pub(super) fn recheck(before: &Observation, after: &Observation) -> Gate {
    const MAX_CHANNEL_DRIFT: u8 = 8;
    if before.bounds != after.bounds
        || before.monitors != after.monitors
        || before.active_window != after.active_window
        || before.frame.dimensions() != after.frame.dimensions()
        || (before.frame != after.frame
            && before
                .frame
                .as_raw()
                .iter()
                .zip(after.frame.as_raw())
                .any(|(a, b)| a.abs_diff(*b) > MAX_CHANNEL_DRIFT))
    {
        Gate::Block(crate::ui_copy::ERR_DRIFT_CANCELLED.into())
    } else {
        Gate::Allow
    }
}

/// A spoken answer takes seconds, and no page with a video or a blinking caret
/// waits that long without changing. The window must be the same one. The
/// caller checks what is under the pointer.
pub(super) fn recheck_spoken(before: &Observation, after: &Observation) -> Gate {
    let window = |o: &Observation| o.active_window.as_ref().map(|w| w.id.clone());
    if before.bounds != after.bounds
        || before.monitors != after.monitors
        || window(before) != window(after)
    {
        Gate::Block(crate::ui_copy::ERR_DRIFT_CANCELLED.into())
    } else {
        Gate::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(x: f64, y: f64, button: MouseButton, count: u8) -> Update {
        Update::Ready(Action::Click {
            target: Target::Point(NormPoint { x, y }),
            button,
            count,
        })
    }

    #[test]
    fn neighboring_point_clicks_keep_the_streak_even_after_a_block() {
        let mut guard = RepeatGuard::default();
        for step in 0..5 {
            let offset = f64::from(step) * 0.004;
            let update = click(0.25 + offset, 0.5 - offset, MouseButton::Left, 1);
            assert_eq!(guard.blocks(&update), step >= 3);
        }

        let mut boundary = RepeatGuard::default();
        for step in 0..4 {
            let x = if step < 3 { 0.25 } else { 0.258 };
            assert_eq!(
                boundary.blocks(&click(x, 0.5, MouseButton::Left, 1)),
                step == 3
            );
        }
    }

    #[test]
    fn italian_destructive_labels_are_held_like_english_ones() {
        for label in [
            "Elimina",
            "Cancella tutto",
            "Rimuovi account",
            "Sposta nel cestino",
            "Svuota",
            "Invia",
            "Paga ora",
            "Acquista",
            "Compra",
            "Pubblica",
            "Approva",
            "Consenti",
        ] {
            assert!(destructive(label), "{label}");
        }
        for label in ["Salva", "Annulla", "Apri", "Impostazioni", "Pagina 2"] {
            assert!(!destructive(label), "{label}");
        }
    }

    fn asks(update: &Update) -> bool {
        matches!(classify(update, 0, Duration::ZERO), Gate::Review { .. })
    }

    fn open(url: &str, effect: &str) -> Update {
        Update::SemanticAction {
            intent: "open_url".into(),
            target: url.into(),
            expected_effect: effect.into(),
        }
    }

    #[test]
    fn words_to_search_for_and_the_titles_of_pages_are_not_commands() {
        for url in [
            "https://www.google.com/search?q=previsioni+del+tempo+Roma",
            "https://www.google.com/search?q=dove%20comprare%20un%20telefono",
            "https://www.google.com/search?q=grant",
            "https://www.youtube.com/results?search_query=come+eliminare+le+macchie",
            "https://www.aranzulla.it/come-cancellare-un-account-google-1234.html",
        ] {
            assert!(!asks(&open(url, "Si apre la pagina")), "{url}");
        }
        // Opening does not do what the page is for.
        let shop = "https://www.trenitalia.com";
        assert!(!asks(&open(
            shop,
            "Si apre il sito per acquistare i biglietti"
        )));
    }

    #[test]
    fn an_address_that_does_something_is_still_held() {
        for url in [
            "https://example.com/delete",
            "https://example.com/account/delete-all/7",
            "https://example.com/index.php?id=4&action=delete",
            "https://example.com/pay",
        ] {
            assert!(asks(&open(url, "Open URL")), "{url}");
        }
    }

    #[test]
    fn the_italian_del_is_a_word_and_the_command_del_is_not() {
        let text = |text: &str| Update::Ready(Action::Text(text.into()));
        for words in [
            "La ricetta del tiramisù",
            "Ci vediamo alle 9 del mattino, il giorno del compleanno",
            "Vorrei un po' del tuo tempo",
        ] {
            assert!(!asks(&text(words)), "{words}");
        }
        for command in [
            "del tesi.docx",
            "cd C:\\Users && del *.txt",
            "cmd /c del tesi.docx",
            "echo ok\ndel tesi.docx",
            "echo ok\rdel tesi.docx",
            "dir;del tesi.docx",
            "del/q tesi.docx",
            "cmd /c \"del tesi.docx\"",
            "powershell -c 'del tesi.docx'",
            "if ($old) {del tesi.docx}",
            "sudo rm -rf dir",
        ] {
            assert!(asks(&text(command)), "{command}");
        }
    }

    #[test]
    fn either_axis_button_or_count_can_break_a_point_click_streak() {
        let original = click(0.25, 0.5, MouseButton::Left, 1);
        for different in [
            click(0.259, 0.5, MouseButton::Left, 1),
            click(0.25, 0.509, MouseButton::Left, 1),
            click(0.25, 0.5, MouseButton::Right, 1),
            click(0.25, 0.5, MouseButton::Left, 2),
        ] {
            let mut guard = RepeatGuard::default();
            for _ in 0..3 {
                assert!(!guard.blocks(&original));
            }
            assert!(!guard.blocks(&different));
            assert!(!guard.blocks(&original));
        }
    }
}
