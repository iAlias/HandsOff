//! Work out what an input would actually reach, so the gate judges that and not
//! only what the caller chose to call it.
use crate::desktop::{
    NormPoint, Rect,
    accessibility::{self, Element, Role},
};

use super::*;

/// Enough for a window's commands without flooding the model's context.
const LIST_LIMIT: usize = 200;
const CHOICE_LIMIT: usize = 8;

impl Owner {
    /// The update to run, with "#3" turned into a point, and what it would
    /// press when that needs confirmation. `Err` says why it cannot be aimed.
    // ponytail: judged against the live tree at submit time. A target that only
    // a vision model can find is judged by its label and the window's text.
    pub(super) async fn aim(
        &mut self,
        mut update: Update,
    ) -> Result<(Update, Option<String>), String> {
        let held = match &mut update {
            Update::Ready(Action::Click { target, .. }) => self.reach(target, true).await?,
            Update::Ready(Action::Drag { from, to }) => {
                self.reach(from, false).await?;
                self.reach(to, true).await?
            }
            Update::Ready(Action::Move { target } | Action::Scroll { target, .. }) => {
                self.reach(target, false).await?
            }
            Update::Ready(Action::Key { chord }) => match gate::activates(chord) {
                Some(enter) => match self.desktop.control(None).await {
                    Some(focused) => self.judge(&focused.name, focused.role, enter).await,
                    None => None,
                },
                None => None,
            },
            Update::SemanticAction { intent, target, .. }
                if intent.eq_ignore_ascii_case("click") =>
            {
                let query = if target.trim().is_empty() {
                    intent
                } else {
                    target
                };
                let mut goal = Target::Query(query.clone());
                self.reach(&mut goal, true).await?
            }
            _ => None,
        };
        Ok((update, held))
    }

    async fn reach(
        &mut self,
        target: &mut Target,
        pressing: bool,
    ) -> Result<Option<String>, String> {
        let (name, role) = match target {
            Target::Point(point) => {
                let point = *point;
                if !pressing {
                    return Ok(None);
                }
                let Some(pixel) = self.screen().await.and_then(|s| point.to_pixel(s).ok()) else {
                    return Ok(None);
                };
                match self.desktop.control(Some(pixel)).await {
                    Some(element) => (element.name, element.role),
                    None => return Ok(None),
                }
            }
            Target::Query(query) => {
                let number = query.trim().strip_prefix('#').and_then(|n| n.parse().ok());
                if let Some(number) = number {
                    let (element, point) = self.numbered(number).await?;
                    *target = Target::Point(point);
                    (element.name, element.role)
                } else {
                    let query = query.clone();
                    let elements = self.desktop.find(&query).await;
                    let mut found = Vec::new();
                    if !elements.is_empty()
                        && let Some(screen) = self.screen().await
                    {
                        found = accessibility::best_matches(&query, &elements, screen);
                    }
                    if found.len() > 1 {
                        return Err(self.which(&query, &found).await);
                    }
                    match found.pop() {
                        Some(element) => (element.name, element.role),
                        // Not in the tree: its label is all there is.
                        None => (query, Role::Button),
                    }
                }
            }
        };
        if !pressing {
            return Ok(None);
        }
        Ok(self.judge(&name, role, false).await)
    }

    async fn judge(&mut self, name: &str, role: Role, enter: bool) -> Option<String> {
        let mut window = String::new();
        if gate::affirmative(name) {
            for element in self.desktop.controls().await {
                if matches!(element.role, Role::Window | Role::Text) {
                    window.push_str(&element.name);
                    window.push('\n');
                }
            }
        }
        gate::held(name, role, enter, &window)
    }

    /// Bounds of the screenshot that points refer to, taking one if none was.
    async fn screen(&mut self) -> Option<Rect> {
        if self.last.is_none() {
            let mut work = self.work();
            work.before().await.ok()?;
            self.last = work.last;
            self.status.observation_id = self.last.as_ref().map(|o| o.observation_id);
        }
        self.last.as_ref().map(|o| o.bounds)
    }

    /// Number what a user could press, in tree order. "#n" refers to this list.
    pub(super) async fn list(&mut self) -> Vec<Element> {
        let Some(screen) = self.screen().await else {
            return Vec::new();
        };
        self.listed = self
            .desktop
            .controls()
            .await
            .into_iter()
            .filter(|e| {
                let (x, y) = e.bounds.center();
                e.enabled && e.role.interactive() && screen.contains(x, y)
            })
            .take(LIST_LIMIT)
            .collect();
        self.listed.clone()
    }

    async fn numbered(&mut self, number: usize) -> Result<(Element, NormPoint), String> {
        let gone = format!("Control #{number} is gone or has moved. Observe the screen again");
        let Some(element) = number
            .checked_sub(1)
            .and_then(|index| self.listed.get(index))
            .cloned()
        else {
            return Err(gone);
        };
        if !self.desktop.controls().await.contains(&element) {
            return Err(gone);
        }
        let (x, y) = element.bounds.center();
        match self
            .screen()
            .await
            .and_then(|screen| NormPoint::from_pixel(screen, x, y).ok())
        {
            Some(point) => Ok((element, point)),
            None => Err(gone),
        }
    }

    /// Name the candidates, so the caller can pick one instead of us guessing.
    async fn which(&mut self, query: &str, found: &[Element]) -> String {
        let listed = self.list().await;
        let screen = self.screen().await.unwrap_or_else(|| found[0].bounds);
        let choices: Vec<String> = found
            .iter()
            .take(CHOICE_LIMIT)
            .map(|element| {
                let (x, y) = element.bounds.center();
                let number = listed.iter().position(|l| {
                    l.name == element.name && l.role == element.role && l.bounds.contains(x, y)
                });
                accessibility::describe(number.map(|i| i + 1), element, screen)
            })
            .collect();
        format!(
            "{} controls match “{query}”: {}. Use a number, name the kind (“{query} button”), or give a point",
            found.len(),
            choices.join(", ")
        )
    }
}
