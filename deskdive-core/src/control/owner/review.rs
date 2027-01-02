use crate::overlay::{HudTarget, ReviewPrompt};

use super::*;

pub(super) struct Pending {
    pub prompt: ReviewPrompt,
    pub update: Update,
    pub origin_observation: Option<u64>,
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
        let pw_focused = self.is_password_focused();
        let summary = gate::summary_redacted(&update, pw_focused);
        let timeout_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u64;
        crate::session_log::record(
            "review_requested",
            serde_json::json!({
                "review_id": review_id,
                "summary": summary,
                "timeout_ms": timeout_ms,
            }),
        );
        self.pending = Some(Pending {
            prompt: ReviewPrompt {
                review_id,
                deadline,
                summary,
            },
            update,
            origin_observation: self.status.observation_id,
            tool_id: reply.command_id.take(),
            withdrawn: false,
        });
        let mut scene = self.scene();
        let mut context = self.hud_context();
        let mut work = self.work();
        self.job = Some(Box::pin(async move {
            let result = async {
                work.wait(work.desktop.release_all_inputs()).await?;
                let request = work.capture_request.clone();
                scene.bounds = work.capture(request).await?.bounds;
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
        crate::session_log::record(
            "review_resolved",
            serde_json::json!({
                "review_id": id,
                "outcome": "denied",
            }),
        );
        self.interrupt(Paused).await
    }

    async fn refuse_withdrawn(&mut self, review_id: u64, reply: Destination) {
        crate::session_log::record(
            "review_resolved",
            serde_json::json!({
                "review_id": review_id,
                "outcome": "denied",
            }),
        );
        let _ = self.interrupt(Paused).await;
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
            self.refuse_withdrawn(id, reply).await;
            return;
        }
        let mut work = self.work();
        let mut scene = self.scene();
        scene.pill = PillState::Running;
        let context = self.hud_context();
        self.job = Some(Box::pin(async move {
            let result = async {
                let before = work.last.clone().expect("review has a baseline");
                let after = work.capture(work.capture_request.clone()).await?;
                let gate = gate::recheck(&before, &after);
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
        let review_id = pending.prompt.review_id;
        // A withdrawal can also arrive during the asynchronous screen capture.
        if pending.withdrawn {
            self.refuse_withdrawn(review_id, reply).await;
            return;
        }
        reply.command_id = pending.tool_id;
        self.status.review_id = None;
        let result = match result {
            Ok(Gate::Allow) if Instant::now() < pending.prompt.deadline => {
                crate::session_log::record(
                    "review_resolved",
                    serde_json::json!({
                        "review_id": review_id,
                        "outcome": "approved",
                    }),
                );
                self.status.state = Running;
                self.execute(pending.update, reply);
                return;
            }
            Ok(Gate::Block(reason)) => {
                crate::session_log::record(
                    "review_resolved",
                    serde_json::json!({
                        "review_id": review_id,
                        "outcome": "denied",
                    }),
                );
                Ok(ResultMsg::Failed(reason))
            }
            Ok(_) => {
                crate::session_log::record(
                    "review_resolved",
                    serde_json::json!({
                        "review_id": review_id,
                        "outcome": "expired",
                    }),
                );
                Ok(ResultMsg::Failed("Review expired".into()))
            }
            Err(err) => {
                crate::session_log::record(
                    "review_resolved",
                    serde_json::json!({
                        "review_id": review_id,
                        "outcome": "denied",
                    }),
                );
                Err(err)
            }
        };
        let _ = self.interrupt(Paused).await;
        self.respond(reply, result);
    }
}
