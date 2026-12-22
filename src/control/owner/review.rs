use crate::overlay::{HudTarget, ReviewPrompt};

use super::*;

pub(super) struct Pending {
    pub prompt: ReviewPrompt,
    pub update: Update,
    /// What it would press, when that is why it was held.
    held: Option<String>,
    tool_id: Option<String>,
    withdrawn: bool,
}

impl Pending {
    pub(super) fn withdraw(&mut self, id: Option<&str>) {
        // A model may withdraw its own proposal. The prompt belongs to the user.
        if let Some(tool) = &self.tool_id
            && id.is_none_or(|id| id == tool)
        {
            self.withdrawn = true;
        }
    }
}

impl Owner {
    pub(super) fn propose(
        &mut self,
        update: Update,
        held: Option<String>,
        summary: String,
        mut reply: Destination,
        review_id: u64,
        deadline: Instant,
    ) {
        self.status.state = Reviewing;
        self.status.review_id = Some(review_id);
        // Only the supplied destination is review evidence. A query needs
        // grounding, which must wait until the user approves the action.
        let destination = match &update {
            Update::Ready(
                Action::Click {
                    target: Target::Point(point),
                    ..
                }
                | Action::Drag {
                    to: Target::Point(point),
                    ..
                },
            ) => Some(*point),
            _ => None,
        };
        self.pending = Some(Pending {
            prompt: ReviewPrompt {
                review_id,
                deadline,
                summary,
            },
            update,
            held,
            tool_id: reply.command_id.take(),
            withdrawn: false,
        });
        let mut scene = self.scene();
        let mut context = self.hud_context();
        let mut work = self.work();
        self.job = Some(Box::pin(async move {
            let result = async {
                work.wait(work.desktop.release_all_inputs()).await?;
                scene.bounds = work.before().await?.bounds;
                context.review_target = destination.and_then(|point| {
                    Some(HudTarget {
                        point: point.to_pixel(scene.bounds).ok()?,
                        bounds: None,
                    })
                });
                work.wait(work.overlay.present_hud(scene, context)).await
            }
            .await;
            (work, Completion::Proposed(reply, result))
        }));
    }

    pub(super) async fn cancel_review(&mut self, id: u64) -> Result<(), ControlError> {
        if self.status.review_id != Some(id) {
            return Err(ControlError::InvalidRequest("No matching review".into()));
        }
        self.stand_down().await
    }

    async fn refuse_withdrawn(&mut self, reply: Destination) {
        let _ = self.stand_down().await;
        self.respond(
            reply,
            Ok(ResultMsg::Failed(
                "Tool call cancelled before confirmation".into(),
            )),
        );
    }

    pub(super) async fn confirm_review(&mut self, id: u64, reply: Destination) {
        if self.status.review_id != Some(id) || self.job.is_some() {
            self.respond(
                reply,
                Err(ControlError::InvalidRequest("No matching review".into())),
            );
            return;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.withdrawn)
        {
            self.refuse_withdrawn(reply).await;
            return;
        }
        let mut work = self.work();
        let mut scene = self.scene();
        scene.pill = PillState::Running;
        let context = self.hud_context();
        let recheck = if self.hands_free() {
            gate::recheck_spoken
        } else {
            gate::recheck
        };
        self.job = Some(Box::pin(async move {
            let result = async {
                let before = work.last.clone().expect("review has a baseline");
                let after = work.capture(work.capture_request.clone()).await?;
                let gate = recheck(&before, &after);
                if gate == Gate::Allow {
                    work.wait(work.overlay.present_hud(scene, context)).await?;
                }
                Ok(gate)
            }
            .await;
            (work, Completion::Rechecked(reply, result))
        }));
    }

    pub(super) async fn rechecked(
        &mut self,
        mut reply: Destination,
        result: Result<Gate, ControlError>,
    ) {
        let pending = self
            .pending
            .take()
            .expect("recheck belongs to active review");
        // A withdrawal can also arrive during the asynchronous screen capture.
        if pending.withdrawn {
            self.refuse_withdrawn(reply).await;
            return;
        }
        reply.command_id = pending.tool_id;
        self.status.review_id = None;
        let result = match result {
            Ok(Gate::Allow) if Instant::now() < pending.prompt.deadline => {
                // The picture may have moved on. What would be pressed may not.
                let update = if self.hands_free() {
                    let aimed = self.aim(pending.update).await.ok();
                    aimed.and_then(|(update, held)| (held == pending.held).then_some(update))
                } else {
                    Some(pending.update)
                };
                if let Some(update) = update {
                    self.status.state = Running;
                    self.execute(update, reply);
                    return;
                }
                Ok(ResultMsg::Failed(
                    crate::ui_copy::ERR_DRIFT_CANCELLED.into(),
                ))
            }
            Ok(Gate::Block(reason)) => Ok(ResultMsg::Failed(reason)),
            Ok(_) => Ok(ResultMsg::Failed("Review expired".into())),
            Err(err) => Err(err),
        };
        if let (true, None, Ok(ResultMsg::Failed(reason))) =
            (self.hands_free(), &reply.caller, &result)
        {
            // Said out loud, the answer has no caller to give the reason to.
            self.report_error(reason);
        }
        let _ = self.stand_down().await;
        self.respond(reply, result);
    }
}
