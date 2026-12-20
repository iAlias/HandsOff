//! The name matcher on trees recorded from real applications (Windows 11,
//! Italian), with private names replaced. Pure, so it runs on every OS.
use handsoff::desktop::{
    Rect,
    accessibility::{Element, Role, best_matches},
};

fn tree(json: &str) -> Vec<Element> {
    serde_json::from_str(json).unwrap()
}

fn trees() -> [(&'static str, Vec<Element>); 4] {
    [
        ("explorer", tree(include_str!("fixtures/uia/explorer.json"))),
        ("edge", tree(include_str!("fixtures/uia/edge.json"))),
        (
            "calculator",
            tree(include_str!("fixtures/uia/calculator.json")),
        ),
        ("word", tree(include_str!("fixtures/uia/word.json"))),
    ]
}

/// Large enough for every recorded window, wherever it was on screen.
const SCREEN: Rect = Rect {
    x: -4000,
    y: -4000,
    width: 12000,
    height: 12000,
};

fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[test]
fn every_control_is_found_by_its_own_name() {
    for (app, tree) in trees() {
        for element in tree.iter().filter(|e| e.role.interactive() && e.enabled) {
            let found = best_matches(&element.name, &tree, SCREEN);
            assert!(
                found
                    .iter()
                    .any(|f| letters(&f.name) == letters(&element.name)),
                "{app}: {:?} found {found:?}",
                element.name
            );
        }
    }
}

#[test]
fn everyday_requests_reach_the_intended_control() {
    let [(_, explorer), (_, edge), (_, calculator), (_, word)] = trees();
    for (tree, query, name, role) in [
        (&calculator, "sette", "Sette", Role::Button),
        (&calculator, "Più", "Più", Role::Button),
        (&calculator, "radice", "Radice quadrata", Role::Button),
        // Not "Cancella immissione" nor "Cancella tutta la memoria".
        (&calculator, "Cancella", "Cancella", Role::Button),
        (&edge, "Salva", "Salva", Role::Button),
        (&edge, "Salva nome", "Salva con nome", Role::Button),
        (&edge, "Impostazoni", "Impostazioni", Role::Link),
        (&edge, "Cerca button", "Cerca", Role::Button),
        (&edge, "Cerca field", "Cerca", Role::Field),
        (&edge, "Elimina", "Elimina account", Role::Button),
        (&explorer, "Elimina", "Elimina", Role::Button),
        (&explorer, "Nuovi", "Nuovi", Role::Item),
        (&explorer, "Relazione.docx", "Relazione.docx", Role::Item),
        (&word, "Grassetto", "Grassetto", Role::Button),
        (&word, "Inserisci", "Inserisci", Role::Tab),
    ] {
        let found = best_matches(query, tree, SCREEN);
        let [only] = found.as_slice() else {
            panic!("{query}: {found:?}");
        };
        assert_eq!((only.name.as_str(), only.role), (name, role), "{query}");
    }
}

#[test]
fn a_search_box_next_to_a_search_button_is_not_guessed() {
    let [_, (_, edge), ..] = trees();
    let roles: Vec<Role> = best_matches("Cerca", &edge, SCREEN)
        .iter()
        .map(|e| e.role)
        .collect();
    assert_eq!(roles, [Role::Field, Role::Button]);
}

#[test]
fn recorded_trees_carry_no_personal_addresses() {
    for (app, tree) in trees() {
        for element in tree {
            assert!(
                !element.name.contains('@') || element.name.contains("@example.com"),
                "{app}: an address is in the fixture"
            );
        }
    }
}
